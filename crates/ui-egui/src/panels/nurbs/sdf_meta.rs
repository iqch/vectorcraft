//! SDF composition panel: authored sources remain editable through existing tools.
use super::{pstate, set_pstate};
use crate::VectorcraftApp;
use egui::Ui;
use serde_json::json;
use vectorcraft_doc::{LiveShape, NodeId, sdf_meta::source_path};

const STATE: &str = "sdf-meta-panel";
#[derive(Clone, Default)]
struct State {
    uid: u64,
    owner: Option<NodeId>,
    interacting: bool,
    error: String,
}

fn finish(app: &mut VectorcraftApp, state: &mut State, cancel: bool) {
    if !state.interacting {
        return;
    }
    let result = if cancel { app.session.cancel_interaction() } else { app.session.commit_interaction() };
    state.interacting = false;
    if let Err(e) = result {
        state.error = e.to_string();
    }
    app.sync_views();
}

pub(super) fn show(app: &mut VectorcraftApp, ui: &mut Ui) -> bool {
    let Ok(id) = vectorcraft_engine::cmd::sdf_meta::owner(&app.session, &json!({}), "sdf.meta.get") else {
        let enabled = app.session.active().is_some_and(|st| {
            !st.selection.objects.is_empty() && st.selection.objects.iter().all(|id| st.doc.node(*id).is_some_and(|n| source_path(n).is_ok()))
        });
        if ui
            .add_enabled(enabled, egui::Button::new("Создать SDF Meta"))
            .on_hover_text("Мета-композиция выделенных замкнутых контуров; debris у NURBS не участвуют")
            .clicked()
        {
            app.run("sdf.meta.create", json!({})).ok();
            app.sync_views();
        }
        let mut state: State = pstate(ui.ctx(), STATE);
        if app.session.active().is_some_and(|st| st.uid == state.uid) {
            finish(app, &mut state, false);
        }
        set_pstate(ui.ctx(), STATE, state);
        return false;
    };
    let Some(st) = app.session.active() else {
        return false;
    };
    let Some(node) = st.doc.node(id) else {
        return false;
    };
    let Some(mut draft) = node.extras().sdf_meta.as_deref().cloned() else {
        return false;
    };
    let uid = st.uid;
    let title = node.name.clone().unwrap_or_else(|| "SDF Meta".into());
    let mut visible = node.visible;
    let selected = st.selection.objects.clone();
    let names: Vec<_> = draft
        .components
        .iter()
        .map(|c| st.doc.node(c.source).map(|n| n.display_name().to_string()).unwrap_or_else(|| format!("{} — отсутствует", c.source)))
        .collect();
    let tools: Vec<_> = draft
        .components
        .iter()
        .map(|c| {
            if st.doc.node(c.source).and_then(|n| n.live_shape()).is_some_and(|v| matches!(v, LiveShape::Nurbs { .. })) {
                "nurbs"
            } else {
                "directSelection"
            }
        })
        .collect();
    let add: Vec<_> = selected
        .iter()
        .copied()
        .filter(|v| *v != id && !draft.components.iter().any(|c| c.source == *v) && st.doc.node(*v).is_some_and(|n| source_path(n).is_ok()))
        .collect();
    let mut state: State = pstate(ui.ctx(), STATE);
    if state.uid != uid || state.owner != Some(id) {
        if state.uid == uid {
            finish(app, &mut state, false);
        }
        state = State { uid, owner: Some(id), ..Default::default() };
    }
    if state.interacting && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        finish(app, &mut state, true);
        ui.input_mut(|i| i.consume_key(i.modifiers, egui::Key::Escape));
        set_pstate(ui.ctx(), STATE, state);
        return true;
    }
    ui.heading("SDF Meta-композиция");
    ui.label(title);
    let visible_changed = ui.checkbox(&mut visible, "Видимость").changed();
    let mut choose_owner = false;
    if selected != vec![id] {
        choose_owner = ui.button("Выбрать композицию").clicked();
    }
    craft_ui::ComboBox::from_id_salt("sdf-meta-method").selected_text(draft.method.label()).show_ui(ui, |ui| {
        ui.selectable_value(&mut draft.method, vectorcraft_doc::sdf_meta::Method::Pixar, "Pixar / RiBlobby");
    });
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Радиус влияния");
        changed |= ui.add(egui::DragValue::new(&mut draft.radius).speed(0.5).range(0.01..=1e6)).changed();
    });
    ui.horizontal(|ui| {
        ui.label("Порог поля");
        changed |= ui.add(egui::DragValue::new(&mut draft.threshold).speed(0.01).range(0.01..=16.0)).changed();
    });
    // Scrub detail cheaply and rebuild only when its handle is released.
    let detail_id = egui::Id::unique(("sdf-meta-detail", uid, id.0));
    let mut detail = ui.ctx().data_mut(|d| d.get_temp::<u16>(detail_id)).unwrap_or(draft.detail);
    let quality = ui.add(egui::Slider::new(&mut detail, 32..=256).text("Детальность"));
    if quality.changed() {
        ui.ctx().data_mut(|d| d.insert_temp(detail_id, detail));
    }
    if quality.drag_stopped() || quality.clicked() || (quality.changed() && !quality.is_pointer_button_down_on()) {
        ui.ctx().data_mut(|d| d.remove::<u16>(detail_id));
        if draft.detail != detail {
            draft.detail = detail;
            changed = true;
        }
    }
    let stroke_rgb = draft.stroke.stroke_paint().color().unwrap_or(vectorcraft_color::Color::BLACK).to_rgba8(1.0);
    let mut rgb = [stroke_rgb[0], stroke_rgb[1], stroke_rgb[2]];
    let mut width = draft.stroke.stroke_width();
    let mut stroke_changed = false;
    ui.horizontal(|ui| {
        ui.label("Контур");
        stroke_changed |= ui.color_edit_button_srgb(&mut rgb).changed();
        stroke_changed |= ui.add(egui::DragValue::new(&mut width).speed(0.1).range(0.0..=10000.0)).changed();
    });
    ui.separator();
    ui.label("Компоненты · вес со знаком");
    let (mut edit, mut remove) = (None, None);
    let count = draft.components.len();
    for (index, c) in draft.components.iter_mut().enumerate() {
        ui.push_id(c.source.0, |ui| {
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut c.enabled, "").changed();
                ui.label(names.get(index).map(String::as_str).unwrap_or("Контур"));
                changed |= ui.add(egui::DragValue::new(&mut c.weight).speed(0.05).range(-16.0..=16.0)).changed();
            });
            ui.horizontal(|ui| {
                if ui.button("Править").clicked() {
                    edit = Some((c.source, tools[index]));
                }
                if ui.add_enabled(count > 1, egui::Button::new("Убрать")).on_hover_text("Вернуть исходную кривую в документ").clicked()
                {
                    remove = Some(c.source);
                }
                if c.weight < 0.0 {
                    ui.label("Вычитание; цвет не участвует");
                }
            });
        });
    }
    let add_clicked = ui.add_enabled(!add.is_empty(), egui::Button::new("Добавить выделенные контуры")).clicked();
    if let Some(problem) = &draft.problem {
        ui.colored_label(egui::Color32::LIGHT_RED, problem);
    }
    if !state.error.is_empty() {
        ui.colored_label(egui::Color32::LIGHT_RED, &state.error);
    }
    if changed || stroke_changed {
        if !state.interacting {
            match app.session.begin_interaction("Edit SDF Meta Composition") {
                Ok(()) => state.interacting = true,
                Err(e) => state.error = e.to_string(),
            }
        }
        if state.interacting {
            let mut params = json!({"id":id.0,"components":draft.components,"radius":draft.radius,"threshold":draft.threshold,"detail":draft.detail,"method":draft.method});
            if stroke_changed {
                params["strokeColor"] = json!(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
                params["strokeWidth"] = json!(width);
            }
            match app.session.preview("sdf.meta.set", &params) {
                Ok(_) => {
                    state.error.clear();
                    app.sync_views();
                }
                Err(e) => state.error = e.to_string(),
            }
        }
    }
    if state.interacting && !ui.input(|i| i.pointer.any_down()) {
        finish(app, &mut state, false);
    }
    if visible_changed || choose_owner || edit.is_some() || remove.is_some() || add_clicked {
        finish(app, &mut state, false);
        let result = if visible_changed {
            app.run("sdf.meta.set", json!({"id":id.0,"visible":visible}))
        } else if let Some(source) = remove {
            app.run("sdf.meta.components", json!({"id":id.0,"remove":[source.0]}))
        } else if add_clicked {
            app.run("sdf.meta.components", json!({"id":id.0,"add":add.iter().map(|v| v.0).collect::<Vec<_>>()}))
        } else if let Some((source, tool)) = edit {
            let result = app.run("select.set", json!({"ids":[source.0]}));
            if result.is_ok() {
                app.select_tool(tool);
            }
            result
        } else {
            app.run("select.set", json!({"ids":[id.0]}))
        };
        if let Err(e) = result {
            state.error = e;
        } else {
            state.error.clear();
        }
        app.sync_views();
    }
    set_pstate(ui.ctx(), STATE, state);
    true
}
