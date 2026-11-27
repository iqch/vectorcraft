//! Pose properties, floating editor controls and file dialogs.
use crate::{VectorcraftApp, file_asks::{self, Owner}};
use craft::host::{PickRequest, Picked};
use egui::Ui;
use serde_json::{Value, json};
use vectorcraft_doc::{
    NodeId,
    pose::{self, Pose, Schema},
};

fn selected(app: &VectorcraftApp) -> Option<(NodeId, Pose)> {
    let state = app.session.active()?;
    let id = pose::owner(&state.doc, *state.selection.objects.first()?)?;
    Some((id, state.doc.node(id)?.extras().pose.as_deref()?.clone()))
}

pub(crate) fn command(app: &mut VectorcraftApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    if !matches!(id, "pose.edit" | "pose.importFile" | "pose.exportFile" | "pose.exportPNG") {
        return None;
    }
    let result: Result<Value, String> = (|| {
        if id == "pose.edit" {
            selected(app).ok_or("Select a Pose object")?;
            app.select_tool("poseEdit");
            return Ok(json!({}));
        }
        if id == "pose.importFile" {
            let request = PickRequest::open("pose").filter("OpenPose JSON", &["json"]);
            return Ok(file_asks::ask(app, request, Owner::Document, |app, picked| {
                let bytes = match picked {
                    Picked::Contents(files) => match files.into_iter().next() {
                        Some((_, bytes)) => bytes,
                        None => return Ok(Value::Null),
                    },
                    _ => {
                        let Some(path) = picked.first_path() else { return Ok(Value::Null) };
                        app.services.read.as_ref().ok_or("File reading is unavailable")?(&path.to_string_lossy())?
                    }
                };
                if bytes.len() > 8 * 1024 * 1024 {
                    return Err("Pose JSON exceeds 8 MiB".into());
                }
                let value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                let result = app.run("pose.import", json!({"data":value}))?;
                app.select_tool("poseEdit");
                Ok(result)
            }));
        }
        let png = id == "pose.exportPNG";
        let bytes = if png {
            png_bytes(app, p["transparent"].as_bool().unwrap_or(false))?
        } else {
            let value = app.run("pose.export", json!({}))?;
            serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?
        };
        let name = if png { "pose.png" } else { "pose.json" };
        let extension = if png { "png" } else { "json" };
        if let Some(download) = app.services.download.as_mut() {
            download(name, &bytes)?;
            return Ok(json!({"download":name}));
        }
        let request = PickRequest::save("pose").file_name(name).filter("Pose", &[extension]);
        Ok(file_asks::ask(app, request, Owner::Document, move |app, picked| {
            let Some(path) = picked.first_path() else { return Ok(Value::Null) };
            let path = path.to_string_lossy().into_owned();
            app.services.write.as_mut().ok_or("File writing is unavailable")?(&path, &bytes)?;
            Ok(json!({"path":path}))
        }))
    })();
    if let Err(error) = &result {
        app.ui.status = error.clone();
    }
    Some(result)
}

fn png_bytes(app: &VectorcraftApp, transparent: bool) -> Result<Vec<u8>, String> {
    let state = app.session.active().ok_or("No document")?;
    let mut doc = (*state.doc).clone();
    let mut ids = std::collections::BTreeSet::new();
    let mut nodes = vec![];
    for id in &state.selection.objects {
        if let Some(owner) = pose::owner(&state.doc, *id) {
            ids.insert(owner);
        } else if let Some(node) = state.doc.node(*id) {
            node.walk(&mut |node| {
                if node.extras().pose.is_some() {
                    ids.insert(node.id);
                }
            });
        }
    }
    for id in ids {
        if let Some(node) = state.doc.node_arc(id) {
            nodes.push(node.clone());
        }
    }
    if nodes.is_empty() {
        return Err("Select Pose objects".into());
    }
    doc.layers = nodes;
    let rect = doc.artboards.first().map(|a| a.rect).ok_or("No artboard")?;
    let options = vectorcraft_render::encode::RasterExportOptions {
        ppi: 72. * (4096. / rect.width().max(rect.height()).max(1.)).min(1.),
        background: if transparent { None } else { Some([0, 0, 0]) },
        ..Default::default()
    };
    vectorcraft_render::Renderer::new().export_region(&doc, rect, vectorcraft_render::encode::RasterFormat::Png, &options)
}

fn live_id() -> egui::Id {
    egui::Id::unique("pose-panel-live")
}
fn settle(app: &mut VectorcraftApp, ctx: &egui::Context) {
    if let Some(uid) = ctx.data(|d| d.get_temp::<u64>(live_id())) {
        if app.session.active().map(|s| s.uid) != Some(uid) {
            ctx.data_mut(|d| d.remove::<u64>(live_id()));
            return;
        }
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() {
            if app.session.in_interaction() {
                if let Err(error) = app.session.commit_interaction() {
                    app.ui.status = error.to_string();
                }
            }
            ctx.data_mut(|d| d.remove::<u64>(live_id()));
        }
    }
}

pub(crate) fn properties(app: &mut VectorcraftApp, ui: &mut Ui) {
    if selected(app).is_some() {
        crate::extension_widgets::section_header(ui, "Pose");
        controls(app, ui);
        ui.separator();
    }
}
pub(crate) fn floating(app: &mut VectorcraftApp, ctx: &egui::Context) {
    settle(app, ctx);
    if app.session.tool_id() != "poseEdit" || crate::dialogs::host::top_dialog(app).is_some() {
        return;
    }
    egui::Window::new("Pose")
        .id(egui::Id::unique("pose-editor-panel"))
        .default_pos(egui::pos2(90., 120.))
        .default_width(290.)
        .resizable(false)
        .show(ctx, |ui| controls(app, ui));
}

fn controls(app: &mut VectorcraftApp, ui: &mut Ui) {
    let Some((id, mut pose)) = selected(app) else {
        ui.label("Select a Pose object");
        if ui.button("Create Pose").clicked() {
            app.run("pose.create", json!({})).ok();
        }
        return;
    };
    let before = pose.clone();
    let live = ui.ctx().data(|d| d.get_temp::<u64>(live_id())).is_some();
    let allowed = (!app.session.in_interaction() || live) && app.session.active().is_some_and(|s| s.doc.is_editable(id));
    ui.add_enabled_ui(allowed, |ui| {
        ui.horizontal(|ui| {
            ui.label("Schema");
            egui::ComboBox::from_id_salt("pose-schema").selected_text(pose.schema.name()).show_ui(ui, |ui| {
                ui.selectable_value(&mut pose.schema, Schema::Coco18, "COCO-18");
                ui.selectable_value(&mut pose.schema, Schema::Body25, "BODY_25");
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut pose.parts.body, "Body");
            ui.add_enabled_ui(pose.schema == Schema::Body25, |ui| {
                ui.checkbox(&mut pose.parts.feet, "Feet");
            });
            ui.checkbox(&mut pose.parts.face, "Face");
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut pose.parts.left_hand, "Left Hand");
            ui.checkbox(&mut pose.parts.right_hand, "Right Hand");
        });
        ui.add(egui::Slider::new(&mut pose.line_width, 0.1..=20.).text("Bone Width"));
        ui.add(egui::Slider::new(&mut pose.joint_radius, 0.1..=20.).text("Joint Size"));
        ui.add(egui::Slider::new(&mut pose.threshold, 0.0..=1.0).text("Confidence"));
        ui.checkbox(&mut pose.labels, "Editor Labels");
        ui.collapsing("Individual Joints", |ui| {
            let key = ui.scope_id().with(("pose-joint", id.0));
            let mut chosen = ui.ctx().data(|d| d.get_temp::<(usize, usize)>(key)).unwrap_or((0, 0));
            let name = |part: usize, index: usize| {
                if part == 0 {
                    pose::BODY_NAMES.get(index).copied().unwrap_or("Joint").to_owned()
                } else {
                    format!("{} {}", ["Body", "Face", "Left Hand", "Right Hand"].get(part).unwrap_or(&"?"), index)
                }
            };
            egui::ComboBox::from_id_salt("joint-choice").selected_text(name(chosen.0, chosen.1)).show_ui(ui, |ui| {
                for part in 0..4 {
                    if let Some(joints) = pose.joints(part) {
                        for i in 0..joints.len() {
                            ui.selectable_value(&mut chosen, (part, i), name(part, i));
                        }
                    }
                }
            });
            ui.ctx().data_mut(|d| d.insert_temp(key, chosen));
            let mut moved = None;
            if let Some(joint) = pose.joints_mut(chosen.0).and_then(|j| j.get_mut(chosen.1)) {
                if ui.checkbox(&mut joint.enabled, "Joint Visibility").changed() && joint.enabled && joint.confidence == 0. {
                    joint.confidence = 1.;
                }
                ui.horizontal(|ui| {
                    let original = joint.p;
                    ui.add(egui::DragValue::new(&mut joint.p.x).prefix("X "));
                    ui.add(egui::DragValue::new(&mut joint.p.y).prefix("Y "));
                    if joint.p != original {
                        moved = Some((original, joint.p));
                        joint.p = original;
                    }
                });
            }
            if let Some((from, to)) = moved {
                let delta = pose.frame * to - pose.frame * from;
                if let Err(error) = pose.gesture(&[chosen], "translate", delta) {
                    ui.colored_label(egui::Color32::RED, error);
                }
            }
        });
    });
    if pose != before {
        if !app.session.in_interaction() {
            match app.session.begin_interaction("Edit Pose") {
                Ok(()) => {
                    if let Some(uid) = app.session.active().map(|s| s.uid) {
                        ui.ctx().data_mut(|d| d.insert_temp(live_id(), uid));
                    }
                }
                Err(error) => {
                    ui.colored_label(egui::Color32::RED, error.to_string());
                    return;
                }
            }
        }
        match app.session.preview("pose.set", &json!({"id":id.0,"pose":pose})) {
            Ok(_) => {
                app.sync_views();
                ui.ctx().request_repaint();
            }
            Err(error) => {
                ui.colored_label(egui::Color32::RED, error.to_string());
            }
        }
    }
    ui.add_enabled_ui(!app.session.in_interaction(), |ui| {
        ui.horizontal(|ui| {
            if crate::extension_widgets::icon_button(ui, "dc-puppet", "Edit Pose", app.session.tool_id() == "poseEdit", 26.).clicked() {
                app.select_tool("poseEdit");
            }
            if ui.button("Mirror").clicked() {
                app.run("pose.mirror", json!({"id":id.0})).ok();
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (label, command) in
                [("Import JSON", "pose.importFile"), ("Export JSON", "pose.exportFile"), ("PNG: Black Background", "pose.exportPNG")]
            {
                if ui.button(label).clicked() {
                    app.run(command, json!({})).ok();
                }
            }
            if ui.button("PNG: Transparent Background").clicked() {
                app.run("pose.exportPNG", json!({"transparent":true})).ok();
            }
        });
    });
    ui.label("Drag: rotate branch · Ctrl: move · Alt: along bone · Root: move entire pose");
}
