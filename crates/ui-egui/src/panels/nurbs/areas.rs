//! NURBS partition controls and one-shot canvas selection/material sampling.
use super::{pstate, set_pstate};
use crate::VectorcraftApp;
use egui::Ui;
use serde_json::{Value, json};
use vectorcraft_doc::{NodeId, NodeKind, nurbs_areas::Material};
use vectorcraft_geom::{Affine, Point, Shape};

const KEY: &str = "nurbs-areas-editor";
#[path = "area_color.rs"]
mod color_picker;
#[derive(Clone)]
struct State {
    doc: u64,
    owner: Option<NodeId>,
    area: Option<NodeId>,
    mode: u8,
    previous_tool: Option<String>,
    targets: Vec<NodeId>,
    last_selection: Vec<NodeId>,
    image: Option<NodeId>,
    shift: [f64; 2],
    angle: f64,
    scale: f64,
    error: String,
    hover_face: Option<NodeId>,
    hover_source: Option<NodeId>,
    source_hover_until: f64,
    hovered_row: Option<NodeId>,
    hover_until: f64,
    live: bool,
    immersed: bool,
    raster_context: Option<(u64, Vec<u64>, String)>,
    raster_base: Affine,
    raster_last: Affine,
}
impl Default for State {
    fn default() -> Self {
        Self {
            doc: 0,
            owner: None,
            area: None,
            mode: 0,
            previous_tool: None,
            targets: vec![],
            last_selection: vec![],
            image: None,
            shift: [0.0; 2],
            angle: 0.0,
            scale: 1.0,
            error: String::new(),
            hover_face: None,
            hover_source: None,
            source_hover_until: 0.0,
            hovered_row: None,
            hover_until: 0.0,
            live: false,
            immersed: false,
            raster_context: None,
            raster_base: Affine::IDENTITY,
            raster_last: Affine::IDENTITY,
        }
    }
}

fn cancel(app: &mut VectorcraftApp, state: &mut State) {
    if let Some(tool) = state.previous_tool.take()
        && matches!(app.session.tool_id(), "eyedropper" | "selection")
    {
        app.select_tool(&tool);
    }
    state.mode = 0;
}

pub(crate) fn command(app: &mut VectorcraftApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    if id == "nurbs.areas.loadRaster" {
        return Some((|| {
            let mut params = p.clone();
            if !params.is_object() {
                return Err("expected raster parameters".into());
            }
            if params.get("path").is_none() && params.get("dataBase64").is_none() {
                // Pin the target to the original document and object before the async pick.
                let doc = app.session.active().ok_or("No document")?;
                if params.get("id").is_none() {
                    let id = doc.selection.objects.first().ok_or("Select NURBS areas")?;
                    params["id"] = json!(id.0);
                }
                let request = craft::host::PickRequest::open("nurbsAreas")
                    .filter("Raster images", &["png", "jpg", "jpeg", "tif", "tiff", "webp", "bmp", "gif", "psd"]);
                return Ok(crate::file_asks::ask(app, request, crate::file_asks::Owner::Document, move |app, picked| {
                    let Some(input) = crate::file_asks::open_params(&picked) else { return Ok(Value::Null) };
                    params.as_object_mut().ok_or("expected raster parameters")?.extend(input);
                    app.run("nurbs.areas.fill", params)
                }));
            }
            app.run("nurbs.areas.fill", params)
        })());
    }
    if id != "nurbs.areas.pick" {
        return None;
    }
    let Some(ctx) = app.ui_ctx.clone() else {
        return Some(Err("wait for the first UI frame".into()));
    };
    Some(arm(app, &ctx, p))
}

fn arm(app: &mut VectorcraftApp, ctx: &egui::Context, p: &Value) -> Result<Value, String> {
    let mut state: State = pstate(ctx, KEY);
    let mode_name = match p.get("mode") {
        None => "select",
        Some(Value::String(mode)) => mode.as_str(),
        _ => return Err("mode must be a string".into()),
    };
    let mode = match mode_name {
        "select" => 1,
        "copy" => 2,
        "link" => 3,
        "color" => 4,
        "cancel" => 0,
        _ => return Err("mode must be select, copy, link, color or cancel".into()),
    };
    if mode == 0 {
        cancel(app, &mut state);
        set_pstate(ctx, KEY, state);
        return Ok(json!({}));
    }
    let owner = p["id"].as_u64().map(NodeId).or(state.owner).ok_or("select NURBS areas")?;
    let doc = app.session.active().ok_or("no document")?;
    let spec = doc.doc.node(owner).and_then(|n| n.extras().nurbs_areas.as_deref()).ok_or("not NURBS areas")?;
    let area = p["area"].as_u64().map(NodeId).or(state.area);
    if mode > 1 && !area.is_some_and(|id| spec.faces.iter().any(|f| f.id == id)) {
        return Err("select a target area first".into());
    }
    state.doc = doc.uid;
    state.last_selection = doc.selection.objects.clone();
    state.owner = Some(owner);
    state.area = area;
    state.targets = doc.selection.objects.iter().filter(|id| spec.faces.iter().any(|f| f.id == **id)).copied().collect();
    if let Some(areas) = p.get("areas").and_then(Value::as_array) {
        state.targets = areas.iter().filter_map(Value::as_u64).map(NodeId).filter(|id| spec.faces.iter().any(|f| f.id == *id)).collect();
    }
    if state.targets.is_empty() {
        state.targets.extend(area);
    }
    if state.mode == 0 {
        state.previous_tool = Some(app.session.tool_id().to_string());
    }
    state.mode = mode;
    if mode == 1 {
        state.immersed = true;
    }
    app.select_tool(if mode == 1 { "selection" } else { "eyedropper" });
    set_pstate(ctx, KEY, state);
    Ok(json!({"mode":p["mode"],"id":owner.0}))
}

/// Claim a single press while the panel's pick mode is active. Navigation keeps priority.
pub(crate) fn canvas(app: &mut VectorcraftApp, ctx: &egui::Context, pressed: bool, point: Option<Point>, space: bool) -> bool {
    let mut state: State = pstate(ctx, KEY);
    if state.mode == 0 {
        return false;
    }
    if app.session.active().map(|d| d.uid) != Some(state.doc) {
        state = State::default();
        set_pstate(ctx, KEY, state);
        return false;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        cancel(app, &mut state);
        set_pstate(ctx, KEY, state);
        ctx.input_mut(|i| {
            i.consume_key(i.modifiers, egui::Key::Escape);
        });
        return true;
    }
    if !matches!(app.session.tool_id(), "selection" | "eyedropper") {
        state.mode = 0;
        state.previous_tool = None;
        set_pstate(ctx, KEY, state);
        return false;
    }
    if space || !pressed {
        return false;
    }
    let Some(point) = point else {
        return false;
    };
    let result = (|| -> Result<Value, String> {
        let owner = state.owner.ok_or("areas object is missing")?;
        if state.mode == 1 {
            let v = app.run("nurbs.areas.select", json!({"id":owner.0,"x":point.x,"y":point.y}))?;
            state.area = v["area"].as_u64().map(NodeId);
            Ok(v)
        } else if state.mode == 4 {
            let doc = app.session.active().ok_or("no document")?;
            let hit = vectorcraft_doc::hit::hit_test_visible(&doc.doc, point, Default::default()).ok_or("No filled object here")?;
            let node = doc.doc.node(hit.leaf).ok_or("Source object disappeared")?;
            let (paint, to_doc, bounds) = node.proxy_paint(false, None).ok_or("Object has no fill")?;
            let at = if to_doc.determinant().abs() > 1e-12 { to_doc.inverse() * point } else { point };
            let color = vectorcraft_tools::xform::paint_color_at(paint, Some(bounds), at).ok_or("Object has no sampleable fill colour")?;
            let [r, g, b, _] = color.to_rgba8(1.0);
            app.run(
                "nurbs.areas.fill",
                json!({"id":owner.0,"areas":state.targets.iter().map(|id|id.0).collect::<Vec<_>>(),"color":format!("#{r:02x}{g:02x}{b:02x}")}),
            )
        } else {
            let source = app.run("nurbs.areas.at", json!({"x":point.x,"y":point.y}))?;
            app.run(
                "nurbs.areas.sample",
                json!({"id":owner.0,"areas":state.targets.iter().map(|id|id.0).collect::<Vec<_>>(),
                "sourceOwner":source["id"],"sourceArea":source["area"],"mode":if state.mode==3 {"link"} else {"copy"}}),
            )
        }
    })();
    match result {
        Ok(_) => {
            state.error.clear();
            if state.mode == 1 {
                state.previous_tool = None;
            }
            cancel(app, &mut state);
        }
        Err(error) => state.error = error,
    }
    set_pstate(ctx, KEY, state);
    true
}

pub(crate) fn double_click_outside(app: &mut VectorcraftApp, point: Point) -> bool {
    let Some(ctx) = app.ui_ctx.clone() else { return false };
    let mut state: State = pstate(&ctx, KEY);
    let Some(doc) = app.session.active().filter(|d| d.uid == state.doc) else { return false };
    let Some(owner) = state.owner else { return false };
    let Some(spec) = doc.doc.node(owner).and_then(|n| n.extras().nurbs_areas.as_ref()) else { return false };
    let isolated = doc.isolation.is_some_and(|scope| doc.doc.ancestry(scope).is_some_and(|a| a.contains(&owner)));
    if (!state.immersed && !isolated)
        || !matches!(app.session.tool_id(), "selection" | "directSelection" | "groupSelection")
        || spec.faces.iter().any(|f| f.outline.to_bezpath().winding(point) != 0)
    {
        return false;
    }
    let base = spec.base;
    if let Err(e) = app.session.cancel_interaction() {
        state.error = e.to_string();
    }
    edit_base(app, &mut state, owner, base);
    set_pstate(&ctx, KEY, state);
    true
}

fn edit_base(app: &mut VectorcraftApp, state: &mut State, owner: NodeId, base: NodeId) {
    cancel(app, state);
    // Keep the owner as the editing scope, not a generated face or fill subgroup.
    if let Err(e) = app.run("object.isolate", json!({"id":owner.0})) {
        state.error = e;
        return;
    }
    match app.run("select.set", json!({"ids":[base.0]})) {
        Ok(_) => {
            state.immersed = false;
            app.select_tool("nurbs");
            app.session.set_tool_option("pastedMode", &json!(false));
        }
        Err(e) => state.error = e,
    }
}

fn selected_owner(app: &VectorcraftApp) -> Option<NodeId> {
    let doc = app.session.active()?;
    for selected in &doc.selection.objects {
        let mut current = Some(*selected);
        for _ in 0..256 {
            let Some(id) = current else { break };
            if doc.doc.node(id).is_some_and(|n| n.extras().nurbs_areas.is_some()) {
                return Some(id);
            }
            current = doc.doc.parent_of(id);
        }
    }
    None
}

fn run(app: &mut VectorcraftApp, state: &mut State, command: &str, params: Value) {
    match app.run(command, params) {
        Ok(_) => {
            state.error.clear();
            if command == "nurbs.areas.pick"
                && let Some(ctx) = &app.ui_ctx
            {
                let armed: State = pstate(ctx, KEY);
                state.mode = armed.mode;
                state.previous_tool = armed.previous_tool;
                state.targets = armed.targets;
                state.doc = armed.doc;
                state.owner = armed.owner;
                state.area = armed.area;
            }
        }
        Err(e) => state.error = e,
    }
}

fn live(app: &mut VectorcraftApp, state: &mut State, command: &str, params: Value) {
    if !state.live {
        if let Err(e) = app.session.begin_interaction("NURBS Areas Appearance") {
            state.error = e.to_string();
            return;
        }
        state.live = true;
    }
    match app.session.preview(command, &params) {
        Ok(_) => {
            state.error.clear();
            app.sync_views();
            if let Some(ctx) = &app.ui_ctx {
                ctx.request_repaint();
            }
        }
        Err(e) => state.error = e.to_string(),
    }
}

pub(super) fn settle(app: &mut VectorcraftApp, ctx: &egui::Context) -> bool {
    let mut state: State = pstate(ctx, KEY);
    if !state.live {
        return false;
    }
    if app.session.active().map(|d| d.uid) != Some(state.doc) {
        state.live = false;
        set_pstate(ctx, KEY, state);
        return false;
    }
    let cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if cancel || (!ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input()) {
        let result = if cancel { app.session.cancel_interaction() } else { app.session.commit_interaction() };
        state.live = false;
        if let Err(e) = result {
            state.error = e.to_string();
        }
        set_pstate(ctx, KEY, state);
        app.sync_views();
        if cancel {
            ctx.input_mut(|i| i.consume_key(i.modifiers, egui::Key::Escape));
        }
    }
    cancel
}

pub(super) fn show(app: &mut VectorcraftApp, ui: &mut Ui) -> bool {
    let mut state: State = pstate(ui.ctx(), KEY);
    let Some(doc) = app.session.active() else {
        return false;
    };
    if state.doc != doc.uid {
        state = State { doc: doc.uid, ..Default::default() };
    }
    let selected: Vec<_> = doc.selection.objects.clone();
    let owner = selected_owner(app);
    let can_create = selected.first().and_then(|id| doc.doc.node(*id)).is_some_and(vectorcraft_engine::cmd::nurbs_areas::supports_base);
    if owner.is_some_and(|id| selected == [id]) && selected != state.last_selection {
        state.previous_tool = None;
        cancel(app, &mut state);
        state.immersed = false;
        if app.session.tool_id() == "nurbs" {
            app.select_tool("selection");
        }
    }
    state.last_selection = selected.clone();
    if owner.is_none() && state.mode == 0 {
        state.owner = None;
        state.area = None;
        state.immersed = false;
        state.hover_face = None;
        state.hover_source = None;
        set_pstate(ui.ctx(), KEY, state.clone());
    }
    if owner.is_none() && can_create && ui.button("Create NURBS Areas").clicked() {
        match app.run("nurbs.areas.create", json!({})) {
            Ok(value) => {
                state.owner = value["id"].as_u64().map(NodeId);
                state.error.clear();
                app.select_tool("selection");
            }
            Err(error) => {
                state.error = error;
                ui.colored_label(ui.visuals().error_fg_color, &state.error);
            }
        }
        set_pstate(ui.ctx(), KEY, state);
        return true;
    }
    if let Some(owner) = owner {
        state.owner = Some(owner);
    }
    let Some(id) = state.owner else {
        return false;
    };
    let Some(spec) = app.session.active().and_then(|d| d.doc.node(id)).and_then(|n| n.extras().nurbs_areas.as_deref()).cloned() else {
        state.owner = None;
        state.area = None;
        state.mode = 0;
        state.previous_tool = None;
        state.hover_face = None;
        state.hover_source = None;
        set_pstate(ui.ctx(), KEY, state);
        return false;
    };
    let is_boundary = selected.iter().any(|v| *v == spec.base || spec.dividers.contains(v));
    let extra: Vec<_> = selected
        .iter()
        .filter(|v| **v != spec.base && !spec.dividers.contains(v))
        .filter(|v| {
            app.session
                .active()
                .and_then(|d| d.doc.node(**v))
                .and_then(|n| n.live_shape())
                .is_some_and(|s| matches!(s, vectorcraft_doc::LiveShape::Nurbs { .. }))
        })
        .copied()
        .collect();
    if !extra.is_empty() && ui.button("Add Selected Dividers").clicked() {
        run(app, &mut state, "nurbs.areas.dividers", json!({"id":id.0,"add":extra.iter().map(|v|v.0).collect::<Vec<_>>()}));
    }
    if (owner.is_none() && !selected.is_empty()) || is_boundary {
        if ui.button("Back to NURBS Areas").clicked() {
            run(app, &mut state, "select.set", json!({"ids":[id.0]}));
            app.select_tool("selection");
        }
        set_pstate(ui.ctx(), KEY, state);
        return false;
    }
    ui.heading("NURBS Areas");
    if let Some(problem) = &spec.problem {
        ui.colored_label(ui.visuals().error_fg_color, problem);
    }
    common_controls(app, ui, &mut state, id, &spec);
    boundaries(app, ui, &mut state, id, &spec);
    ui.separator();
    area_rows(app, ui, &mut state, &spec, &selected);
    if let Some(face) = selected.iter().find(|id| spec.faces.iter().any(|f| &f.id == *id)) {
        state.area = Some(*face);
        state.immersed = true;
    }
    if state.area.is_none_or(|id| !spec.faces.iter().any(|f| f.id == id)) {
        state.area = spec.faces.first().map(|f| f.id);
    }
    ui.horizontal_wrapped(|ui| {
        if ui.button("Select on Canvas").clicked() {
            run(app, &mut state, "nurbs.areas.pick", json!({"id":id.0,"mode":"select"}));
        }
        if state.mode != 0 && ui.button("Cancel").clicked() {
            cancel(app, &mut state);
        }
    });
    // run_ui_command reads/writes this state too; publish before arming a pick below.
    set_pstate(ui.ctx(), KEY, state.clone());
    if let Some(face) = state.area.and_then(|id| spec.faces.iter().find(|f| f.id == id)) {
        fills(app, ui, &mut state, id, &spec, face, &selected);
    }
    if !state.error.is_empty() {
        ui.colored_label(ui.visuals().error_fg_color, &state.error);
    }
    if state.mode != 0 {
        ui.label("Click an area on the canvas. Escape cancels.");
    }
    set_pstate(ui.ctx(), KEY, state);
    true
}

fn area_color_button(app: &mut VectorcraftApp, ui: &mut Ui, state: &mut State, face: &vectorcraft_doc::nurbs_areas::Area, targets: &[u64]) {
    let color = app
        .session
        .active()
        .and_then(|d| vectorcraft_engine::cmd::nurbs_areas::material(&d.doc, face.material))
        .and_then(|m| m.color_paint().color())
        .unwrap_or(vectorcraft_color::Color::WHITE);
    let [r, g, b, _] = color.to_rgba8(1.0);
    let swatch = egui::Color32::from_rgba_unmultiplied(r, g, b, (face.fill_opacity * 255.0).round() as u8);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
    egui::color_picker::show_color_at(ui.painter(), swatch, rect);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Area Color and Opacity"));
    let response = response.on_hover_text("Area Color and Opacity");
    crate::extension_widgets::popover(&response, response.clicked(), |ui| {
        let mut picked = egui::Color32::from_rgb(r, g, b);
        let (color_changed, eyedropper) = color_picker::picker(ui, &mut picked);
        let mut opacity = f64::from(face.fill_opacity) * 100.0;
        let opacity_changed = ui.add(egui::Slider::new(&mut opacity, 0.0..=100.0).text("Opacity %")).changed();
        if color_changed || opacity_changed {
            // A batch settles the active interaction; it cannot be used as a drag preview.
            // Send both values so every preview is complete relative to its original snapshot.
            live(
                app,
                state,
                "nurbs.areas.fill",
                json!({"id":state.owner.map(|v|v.0),"areas":targets,
                "color":format!("#{:02x}{:02x}{:02x}",picked.r(),picked.g(),picked.b()),"opacity":opacity}),
            );
        }
        if eyedropper {
            if state.live {
                if let Err(error) = app.session.commit_interaction() {
                    state.error = error.to_string();
                    return;
                }
                state.live = false;
            }
            set_pstate(ui.ctx(), KEY, state.clone());
            run(app, state, "nurbs.areas.pick", json!({"id":state.owner.map(|v|v.0),"area":face.id.0,"areas":targets,"mode":"color"}));
            ui.close();
        }
    });
}

fn area_rows(app: &mut VectorcraftApp, ui: &mut Ui, state: &mut State, spec: &vectorcraft_doc::nurbs_areas::Areas, selected: &[NodeId]) {
    let mut hovered = None;
    for (index, face) in spec.faces.iter().enumerate() {
        let name =
            app.session.active().and_then(|d| d.doc.node(face.id)).and_then(|n| n.name.clone()).unwrap_or_else(|| format!("Region {}", index + 1));
        let response = ui
            .horizontal(|ui| {
                ui.push_id(("region-color", face.id.0), |ui| area_color_button(app, ui, state, face, &[face.id.0]));
                ui.selectable_label(state.area == Some(face.id), name)
            })
            .inner;
        if response.hovered() {
            hovered = Some(face.id);
            if state.hovered_row != hovered {
                state.hover_face = hovered;
                state.hover_until = ui.input(|i| i.time) + 0.8;
                ui.ctx().request_repaint();
            }
        }
        if response.clicked() {
            state.area = Some(face.id);
            state.immersed = true;
            let mut ids = if ui.input(|i| i.modifiers.command || i.modifiers.ctrl) {
                selected.iter().filter(|id| spec.faces.iter().any(|f| f.id == **id)).map(|id| id.0).collect::<Vec<_>>()
            } else {
                vec![]
            };
            if let Some(index) = ids.iter().position(|id| *id == face.id.0) {
                ids.remove(index);
            } else {
                ids.push(face.id.0);
            }
            run(app, state, "select.set", json!({"ids":ids}));
        }
    }
    state.hovered_row = hovered;
}

fn object_controls(app: &mut VectorcraftApp, ui: &mut Ui, state: &mut State, owner: NodeId, area: Option<NodeId>) {
    let Some(node) = app.session.active().and_then(|d| d.doc.node(area.unwrap_or(owner))) else { return };
    let mut name = node.name.clone().unwrap_or_default();
    let mut visible = node.visible;
    ui.push_id(("area-properties", area.unwrap_or(owner).0), |ui| {
        ui.horizontal(|ui| {
            let changed = ui.checkbox(&mut visible, "Visibility").changed();
            let label = ui.label("Name");
            let renamed = ui.text_edit_singleline(&mut name).labelled_by(label.id).changed();
            if changed || renamed {
                run(app, state, "nurbs.areas.appearance", json!({"id":owner.0,"area":area.map(|id|id.0),"name":name,"visible":visible}));
            }
        });
    });
}

fn transparency(app: &mut VectorcraftApp, ui: &mut Ui, state: &mut State, owner: NodeId, area: Option<NodeId>) {
    let Some(node) = app.session.active().and_then(|d| d.doc.node(area.unwrap_or(owner))) else { return };
    let mut opacity = f64::from(node.opacity) * 100.0;
    let mut blend = node.blend;
    if let Some(face) =
        area.and_then(|area| app.session.active()?.doc.node(owner)?.extras().nurbs_areas.as_ref()?.faces.iter().find(|f| f.id == area))
    {
        opacity = f64::from(face.fill_opacity) * 100.0;
        blend = face.fill_blend;
    }
    let before = blend;
    ui.push_id(("area-transparency", area.unwrap_or(owner).0), |ui| {
        let changed = ui.add(egui::Slider::new(&mut opacity, 0.0..=100.0).text("Opacity %")).changed();
        if area.is_some() {
            crate::extension_widgets::select_value(
                ui,
                "blend",
                "Blend",
                &mut blend,
                &vectorcraft_color::BlendMode::ALL.into_iter().map(|mode| (mode, mode.label().to_owned())).collect::<Vec<_>>(),
            );
        }
        if changed || blend != before {
            live(app, state, "nurbs.areas.appearance", json!({"id":owner.0,"area":area.map(|id|id.0),"opacity":opacity,"blend":blend}));
        }
    });
}

fn common_controls(app: &mut VectorcraftApp, ui: &mut Ui, state: &mut State, id: NodeId, spec: &vectorcraft_doc::nurbs_areas::Areas) {
    object_controls(app, ui, state, id, None);
    transparency(app, ui, state, id, None);
    let mut region_colors = spec.region_colors;
    if ui.checkbox(&mut region_colors, "Region Colors").changed() {
        run(app, state, "nurbs.areas.appearance", json!({"id":id.0,"regionColors":region_colors}));
    }
    ui.horizontal(|ui| {
        ui.label("Common Color");
        let [r, g, b, _] = spec.common_appearance.fill_paint().color().unwrap_or(vectorcraft_color::Color::WHITE).to_rgba8(1.0);
        let mut color = [r, g, b];
        if ui.color_edit_button_srgb(&mut color).changed() {
            live(app, state, "nurbs.areas.appearance", json!({"id":id.0,"color":format!("#{:02x}{:02x}{:02x}",color[0],color[1],color[2])}));
        }
    });
    ui.horizontal(|ui| {
        ui.label("Stroke");
        let [r, g, b, _] = spec.common_appearance.stroke_paint().color().unwrap_or(vectorcraft_color::Color::BLACK).to_rgba8(1.0);
        let mut color = [r, g, b];
        let changed = ui.color_edit_button_srgb(&mut color).changed();
        let mut width = spec.common_appearance.stroke().map_or(1.0, |s| s.width);
        let label = ui.label("Width");
        let resized = ui.add(egui::DragValue::new(&mut width).range(0.0..=10000.0).speed(0.1)).labelled_by(label.id).changed();
        if changed || resized {
            live(
                app,
                state,
                "nurbs.areas.appearance",
                json!({"id":id.0,"strokeColor":format!("#{:02x}{:02x}{:02x}",color[0],color[1],color[2]),"strokeWidth":width}),
            );
        }
    });
}

pub(crate) fn overlays(app: &VectorcraftApp) -> Vec<vectorcraft_tools::Overlay> {
    let Some(ctx) = &app.ui_ctx else { return vec![] };
    let state: State = pstate(ctx, KEY);
    let time = ctx.input(|i| i.time);
    let Some(doc) = app.session.active().filter(|d| d.uid == state.doc) else { return vec![] };
    let face = state
        .owner
        .and_then(|id| doc.doc.node(id))
        .and_then(|n| n.extras().nurbs_areas.as_ref())
        .and_then(|s| s.faces.iter().find(|f| Some(f.id) == state.hover_face))
        .filter(|_| time < state.hover_until)
        .map(|f| f.outline.to_bezpath());
    let source = state.hover_source.filter(|_| time < state.source_hover_until).and_then(|id| doc.doc.node(id)).and_then(|node| {
        let vectorcraft_doc::LiveShape::Nurbs { curve, xf, .. } = node.live_shape()? else { return None };
        let mut path = curve.to_bezpath(0.05).ok()?;
        path.apply_affine(*xf);
        Some(path)
    });
    let overlays: Vec<_> = [face, source]
        .into_iter()
        .flatten()
        .map(|path| vectorcraft_tools::Overlay::Path { path, color: [255, 170, 25], width: 3.0, dashed: false })
        .collect();
    if !overlays.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
    }
    overlays
}

fn boundaries(app: &mut VectorcraftApp, ui: &mut Ui, state: &mut State, id: NodeId, spec: &vectorcraft_doc::nurbs_areas::Areas) {
    ui.add_space(6.0);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            let name = app.session.active().and_then(|d| d.doc.node(spec.base)).map(|n| n.display_name()).unwrap_or_default();
            ui.strong(format!("Base: {name}"));
            if ui.button("Edit Base Curve").clicked() {
                edit_base(app, state, id, spec.base);
            }
        });
    });
    ui.add_space(6.0);
    state.hover_source = None;
    for (label, source) in spec.dividers.iter().map(|id| ("Divider", *id)) {
        let row = ui.horizontal(|ui| {
            let name = app.session.active().and_then(|d| d.doc.node(source)).map(|n| n.display_name()).unwrap_or_else(|| "Deleted".into());
            ui.label(format!("{label}: {name}"));
            if ui.small_button("Edit").clicked() {
                run(app, state, "select.set", json!({"ids":[source.0]}));
                app.select_tool("nurbs");
            }
            if source != spec.base && ui.small_button("Remove").clicked() {
                run(app, state, "nurbs.areas.dividers", json!({"id":id.0,"remove":[source.0]}));
            }
        });
        if row.response.contains_pointer() {
            state.hover_source = Some(source);
            state.source_hover_until = ui.input(|i| i.time) + 0.1;
            ui.ctx().request_repaint();
        }
    }
}

fn fills(
    app: &mut VectorcraftApp,
    ui: &mut Ui,
    state: &mut State,
    id: NodeId,
    spec: &vectorcraft_doc::nurbs_areas::Areas,
    face: &vectorcraft_doc::nurbs_areas::Area,
    selected: &[NodeId],
) {
    let targets: Vec<_> = selected.iter().filter(|v| spec.faces.iter().any(|f| &f.id == *v)).map(|v| v.0).collect();
    let targets = if targets.is_empty() { vec![face.id.0] } else { targets };
    let material = app.session.active().and_then(|d| vectorcraft_engine::cmd::nurbs_areas::material(&d.doc, face.material));
    ui.separator();
    if ui.button("Load Image…").clicked() {
        run(app, state, "nurbs.areas.loadRaster", json!({"id":id.0,"areas":targets}));
    }
    ui.horizontal_wrapped(|ui| {
        ui.push_id("selected-area-color", |ui| area_color_button(app, ui, state, face, &targets));
        if ui.button("Current Fill").on_hover_text("Apply the current color, gradient, or pattern").clicked() {
            run(app, state, "nurbs.areas.fill", json!({"id":id.0,"areas":targets}));
        }
    });
    ui.horizontal_wrapped(|ui| {
        if ui.button("Eyedropper: Copy").clicked() {
            run(app, state, "nurbs.areas.pick", json!({"id":id.0,"area":face.id.0,"mode":"copy"}));
        }
        if ui.button("Eyedropper: Link").clicked() {
            run(app, state, "nurbs.areas.pick", json!({"id":id.0,"area":face.id.0,"mode":"link"}));
        }
        if ui.button("Make Unique").clicked() {
            run(app, state, "nurbs.areas.unique", json!({"id":id.0,"areas":targets}));
        }
    });
    let mut uses = 0usize;
    if let Some(d) = app.session.active() {
        d.doc.walk(|n| {
            if let Some(a) = &n.extras().nurbs_areas {
                uses += a.faces.iter().filter(|f| f.material == face.material).count();
            }
        });
    }
    ui.label(if uses > 1 { format!("Shared fill: {uses} areas") } else { "Independent Fill".into() });
    object_controls(app, ui, state, id, Some(face.id));
    transparency(app, ui, state, id, Some(face.id));
    raster_controls(app, ui, state, id, &targets, material.as_ref());
}

fn raster_controls(app: &mut VectorcraftApp, ui: &mut Ui, state: &mut State, id: NodeId, targets: &[u64], material: Option<&Material>) {
    let mut images = vec![];
    if let Some(d) = app.session.active() {
        d.doc.walk(|n| {
            if let NodeKind::Image(image) = &n.kind {
                images.push((n.id, n.display_name(), image.key.clone()));
            }
        });
    }
    let mut image_keys = std::collections::BTreeSet::new();
    images.sort_by_key(|v| !v.1.starts_with("Fill raster: "));
    images.retain(|image| image_keys.insert(image.2.clone()));
    if state.image.is_none_or(|id| !images.iter().any(|v| v.0 == id)) {
        state.image = images.first().map(|v| v.0);
    }
    let image_label = ui.label("Image Fill");
    let mut load = false;
    let mut picked = false;
    let mut restore = false;
    let mut toggle = false;
    let mut remove = false;
    ui.horizontal(|ui| {
        if let Some(Material::Raster { enabled, .. }) = material {
            toggle = ui
                .push_id("raster-visibility", |ui| {
                    crate::extension_widgets::icon_button(
                        ui,
                        if *enabled { "eye" } else { "eye-off" },
                        if *enabled { "Temporarily Hide Image Fill" } else { "Show Image Fill" },
                        false,
                        26.0,
                    )
                    .clicked()
                })
                .inner;
            restore = ui
                .push_id("raster-restore", |ui| {
                    crate::extension_widgets::icon_button_enabled(
                        ui,
                        "scaling",
                        "Apply Image / Restore Placement",
                        false,
                        state.image.is_some(),
                        26.0,
                    )
                    .clicked()
                })
                .inner;
            remove = ui
                .push_id("raster-remove", |ui| crate::extension_widgets::icon_button(ui, "trash-2", "Remove Image Fill", false, 26.0).clicked())
                .inner;
        }
        {
            use craft::ui::contract::Entry;
            let mut entries = vec![Entry::new(0usize, tl!("Load Image from Disk")).stepped(false), Entry::separator()];
            entries.extend(images.iter().enumerate().map(|(i, (_, name, _))| Entry::new(i + 1, name.clone())));
            let current = state.image.and_then(|id| images.iter().position(|v| v.0 == id)).map_or(usize::MAX, |i| i + 1);
            if current == usize::MAX {
                entries.push(Entry::new(current, tl!("Place an image in the document")).enabled(false));
            }
            let (response, chosen) = crate::extension_widgets::choice(ui, (KEY, "image"), tl!("Image"), current, &entries);
            if let Some(chosen) = chosen {
                if chosen == 0 {
                    load = true;
                } else if let Some((id, _, _)) = images.get(chosen - 1) {
                    picked |= state.image != Some(*id);
                    state.image = Some(*id);
                }
            }
            response
        }
        .labelled_by(image_label.id);
    });
    if load {
        run(app, state, "nurbs.areas.loadRaster", json!({"id":id.0,"areas":targets}));
    }
    if picked || restore {
        run(app, state, "nurbs.areas.fill", json!({"id":id.0,"areas":targets,"image":state.image.map(|id|id.0),"fit":true}));
    }
    if let Some(Material::Raster { image, enabled, .. }) = material {
        if toggle {
            run(app, state, "nurbs.areas.fill", json!({"id":id.0,"areas":targets,"rasterEnabled":!*enabled}));
        }
        if remove {
            run(app, state, "nurbs.areas.fill", json!({"id":id.0,"areas":targets,"removeRaster":true}));
        }
        let context = Some((id.0, targets.to_vec(), image.key.clone()));
        if state.raster_context != context || (!state.live && state.raster_last != image.xf) {
            state.raster_context = context;
            state.raster_base = image.xf;
            state.raster_last = image.xf;
            state.shift = [0.0; 2];
            state.angle = 0.0;
            state.scale = 1.0;
        }
        let mut changed = false;
        ui.label("Offset (Image Pixels)");
        ui.horizontal_wrapped(|ui| {
            let x = ui.label("X");
            changed |= ui.add(egui::DragValue::new(&mut state.shift[0])).labelled_by(x.id).changed();
            let y = ui.label("Y");
            changed |= ui.add(egui::DragValue::new(&mut state.shift[1])).labelled_by(y.id).changed();
        });
        ui.horizontal_wrapped(|ui| {
            let angle = ui.label("Rotation °");
            changed |= ui.add(egui::DragValue::new(&mut state.angle)).labelled_by(angle.id).changed();
            let scale = ui.label("Scale");
            changed |= ui.add(egui::DragValue::new(&mut state.scale).speed(0.01).range(0.001..=1000.0)).labelled_by(scale.id).changed();
        });
        if changed {
            let xf = Affine::translate((state.shift[0], state.shift[1]))
                * Affine::translate((f64::from(image.width) * 0.5, f64::from(image.height) * 0.5))
                * Affine::rotate(state.angle.to_radians())
                * Affine::scale(state.scale)
                * Affine::translate((-f64::from(image.width) * 0.5, -f64::from(image.height) * 0.5))
                * state.raster_base;
            live(app, state, "nurbs.areas.fill", json!({"id":id.0,"areas":targets,"imageTransform":xf.as_coeffs()}));
            if state.error.is_empty() {
                state.raster_last = xf;
            }
        }
    }
}
#[cfg(test)]
mod nurbs_areas_panel_tests {
    use super::*;
    use vectorcraft_engine::Session;

    fn fixture() -> (VectorcraftApp, egui::Context, u64, u64, u64) {
        let mut app = VectorcraftApp::new(Session::new(), Default::default());
        let ctx = egui::Context::default();
        app.ui_ctx = Some(ctx.clone());
        app.session.execute("file.new", &json!({"width":200,"height":200})).unwrap();
        let base = app
            .session
            .execute(
                "nurbs.create",
                &json!({"controls":[{"x":0,"y":0},{"x":100,"y":0},{"x":100,"y":100},{"x":0,"y":100}],"corners":[0,1,2,3],"periodic":true}),
            )
            .unwrap()["id"]
            .clone();
        let divider = app.session.execute("nurbs.create", &json!({"controls":[{"x":-10,"y":50},{"x":110,"y":50}]})).unwrap()["id"].clone();
        let id = app.session.execute("nurbs.areas.create", &json!({"base":base,"dividers":[divider]})).unwrap()["id"].as_u64().unwrap();
        let a = app.session.execute("nurbs.areas.at", &json!({"id":id,"x":25,"y":25})).unwrap()["area"].as_u64().unwrap();
        let b = app.session.execute("nurbs.areas.at", &json!({"id":id,"x":25,"y":75})).unwrap()["area"].as_u64().unwrap();
        (app, ctx, id, a, b)
    }

    fn press(app: &mut VectorcraftApp, ctx: &egui::Context, space: bool) -> bool {
        let mut claimed = false;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            claimed = canvas(app, ui, true, Some(Point::new(25.0, 25.0)), space);
        });
        out.textures_delta.clear();
        claimed
    }

    #[test]
    fn canvas_copy_link_cancel_and_navigation() {
        let (mut app, ctx, id, a, b) = fixture();
        app.session.execute("nurbs.areas.fill", &json!({"id":id,"area":a,"color":"#ff0000"})).unwrap();
        app.session.execute("select.set", &json!({"ids":[b]})).unwrap();
        for mode in ["copy", "link"] {
            let mut state: State = pstate(&ctx, KEY);
            run(&mut app, &mut state, "nurbs.areas.pick", json!({"id":id,"area":b,"mode":mode}));
            assert!(state.error.is_empty(), "{}", state.error);
            set_pstate(&ctx, KEY, state);
            assert!(!press(&mut app, &ctx, true));
            assert!(press(&mut app, &ctx, false));
            let doc = &app.session.active().unwrap().doc;
            let spec = doc.node(NodeId(id)).unwrap().extras().nurbs_areas.as_ref().unwrap();
            let fa = spec.faces.iter().find(|f| f.id.0 == a).unwrap();
            let fb = spec.faces.iter().find(|f| f.id.0 == b).unwrap();
            assert_eq!(fa.material == fb.material, mode == "link");
            assert_eq!(
                vectorcraft_engine::cmd::nurbs_areas::material(doc, fa.material),
                vectorcraft_engine::cmd::nurbs_areas::material(doc, fb.material)
            );
            assert_eq!(pstate::<State>(&ctx, KEY).mode, 0);
        }
        command(&mut app, "nurbs.areas.pick", &json!({"id":id,"mode":"select"})).unwrap().unwrap();
        command(&mut app, "nurbs.areas.pick", &json!({"mode":"cancel"})).unwrap().unwrap();
        assert!(!press(&mut app, &ctx, false));
        command(&mut app, "nurbs.areas.pick", &json!({"id":id,"mode":"select"})).unwrap().unwrap();
        assert!(press(&mut app, &ctx, false));
        assert_eq!(app.session.active().unwrap().selection.objects, vec![NodeId(a)]);
    }
    #[test]
    fn immersed_double_click_outside_opens_base_editor() {
        let (mut app, ctx, id, a, _) = fixture();
        let uid = app.session.active().unwrap().uid;
        let base = app.session.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas.as_ref().unwrap().base;
        set_pstate(&ctx, KEY, State { doc: uid, owner: Some(NodeId(id)), area: Some(NodeId(a)), immersed: true, ..Default::default() });
        app.select_tool("selection");
        assert!(!double_click_outside(&mut app, Point::new(25.0, 25.0)));
        assert!(double_click_outside(&mut app, Point::new(150.0, 150.0)));
        assert_eq!(app.session.tool_id(), "nurbs");
        assert_eq!(app.session.active().unwrap().selection.objects, vec![base]);
    }

    #[test]
    fn panel_draws_and_raster_picker_cancel_does_not_edit_document() {
        let (mut app, ctx, id, _, _) = fixture();
        app.session.execute("select.set", &json!({"ids":[id]})).unwrap();
        let before = vectorcraft_format::save_file(&app.session.active().unwrap().doc);
        let picker = crate::tests::picks::scripted(&mut app);
        let result = command(&mut app, "nurbs.areas.loadRaster", &json!({"id":id})).unwrap().unwrap();
        assert_eq!(result["pending"], "fileDialog");
        picker.cancel();
        crate::file_asks::poll(&mut app);
        assert_eq!(vectorcraft_format::save_file(&app.session.active().unwrap().doc), before);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(show(&mut app, ui));
        });
        assert!(!out.shapes.is_empty());
        out.textures_delta.clear();
    }

    #[test]
    #[ignore = "manual GPU screenshot; set VECTORCRAFT_AREAS_PANEL_PNG"]
    fn panel_screenshot() {
        let (mut app, _, id, a, b) = fixture();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([50, 120, 210, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        app.session
            .execute("nurbs.areas.fill", &json!({"id":id,"areas":[a,b],"dataBase64":vectorcraft_format::base64_encode(png.get_ref())}))
            .unwrap();
        app.session.execute("select.set", &json!({"ids":[id]})).unwrap();
        let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(420.0, 950.0)).build_ui(|ui| {
            app.ui_ctx = Some(ui.ctx().clone());
            show(&mut app, ui);
        });
        harness.run();
        harness.render().unwrap().save(std::env::var("VECTORCRAFT_AREAS_PANEL_PNG").unwrap()).unwrap();
    }
}
