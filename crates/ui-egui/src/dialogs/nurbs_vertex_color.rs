//! Full RGBA picker for an editable NURBS control, with one preview transaction.
use super::preview::LivePreview;
use crate::VectorcraftApp;
use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, HeldAnswer, HeldOk, StackDialog, dialog_id};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::overlay::CloseReason;
use serde_json::{Value, json};
use vectorcraft_doc::{LiveShape, NodeId, NodeKind, nurbs_color::ColorStroke};
use vectorcraft_geom::nurbs::NurbsPath;
pub(super) const KIND: &str = "nurbsVertexColor";
fn fields(app: &VectorcraftApp, p: &Value) -> Result<serde_json::Map<String, Value>, String> {
    let id = p.get("id").and_then(Value::as_u64).ok_or("missing NURBS id")?;
    let index = p.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or("missing vertex index")?;
    let st = app.session.active().ok_or("no document")?;
    let node = st.doc.node(NodeId(id)).ok_or("missing object")?;
    let NodeKind::Path { live: Some(live), .. } = &node.kind else {
        return Err("select an editable NURBS".into());
    };
    let LiveShape::Nurbs { curve, color_stroke, .. } = &**live else {
        return Err("select an editable NURBS".into());
    };
    let path: Vec<String> = serde_json::from_value(p.get("path").cloned().unwrap_or(json!([]))).map_err(|e| e.to_string())?;
    let rgba = curve.source_at(&path).ok_or("missing pasted source")?.controls().get(index).ok_or("missing control")?.color.map(|v| v as f32);
    let fields = json!({"id":id,"index":index,"uid":st.uid,"curve":curve,"rgba":rgba,"original":rgba,"path":path,"color_stroke":color_stroke});
    fields.as_object().cloned().ok_or_else(|| "Invalid NURBS color fields".to_owned())
}
fn params(app: &VectorcraftApp, fields: &serde_json::Map<String, Value>) -> Result<Value, String> {
    if app.session.active().map(|s| s.uid) != fields.get("uid").and_then(Value::as_u64) {
        return Err("document changed".into());
    }
    let id = fields.get("id").and_then(Value::as_u64).ok_or("missing id")?;
    let index = fields.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or("missing index")?;
    let mut curve: NurbsPath = serde_json::from_value(fields.get("curve").cloned().ok_or("missing curve")?).map_err(|e| e.to_string())?;
    let rgba: [f32; 4] = serde_json::from_value(fields.get("rgba").cloned().ok_or("missing RGBA")?).map_err(|e| e.to_string())?;
    if rgba.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v)) {
        return Err("RGBA must be in [0,1]".into());
    }
    let changed = fields.get("rgba") != fields.get("original");
    if changed {
        let path: Vec<String> = serde_json::from_value(fields.get("path").cloned().unwrap_or(json!([]))).map_err(|e| e.to_string())?;
        let source = curve.source_at(&path).ok_or("missing pasted source")?;
        let mut cp = *source.controls().get(index).ok_or("missing control")?;
        cp.color = rgba.map(f64::from);
        let source = source.set_control(index, cp).map_err(|e| e.to_string())?;
        curve = curve.replace_source_at(&path, source).map_err(|e| e.to_string())?;
    }
    let mut style = fields.get("color_stroke").cloned().unwrap_or(Value::Null);
    if changed && style.is_null() {
        style = json!(ColorStroke::default());
    }
    Ok(json!({"id":id,"curve":curve,"color_stroke":style}))
}

struct VertexDialog {
    id: DialogId,
    fields: serde_json::Map<String, Value>,
    held: HeldAnswer<serde_json::Map<String, Value>>,
    open: bool,
}

pub(super) fn open(app: &mut VectorcraftApp, p: &Value) -> Result<(), String> {
    let fields = fields(app, p)?;
    let dialogs = app.dialogs().ok_or("no window")?;
    if dialogs.with(|h| h.is_open::<VertexDialog>()) {
        return Err("NURBS vertex color is already open".into());
    }
    dialogs.with(|h| h.open(VertexDialog { id: dialog_id(KIND), fields, held: HeldAnswer::new(), open: true }));
    Ok(())
}

impl StackDialog for VertexDialog {
    type Result = serde_json::Map<String, Value>;
    fn id(&self) -> DialogId {
        self.id
    }
    fn key(&self) -> Option<&str> {
        Some(KIND)
    }
    fn show(&mut self, ui: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<Self::Result>> {
        let finish = self.held.is_accepted() && !craft::ui::runtime::measure::active(ui.ctx());
        let refusal = self.held.refusal().map(|(r, f)| (r.clone(), f.clone()));
        let shown = FormDialog::new(Label::from("NURBS vertex color".to_owned()), Bind::bound(&mut self.fields))
            .opened(Bind::bound(&mut self.open))
            .accept_stays_open(true)
            .ok_enabled(!self.held.is_waiting())
            .show(ui, |ui, form, fields| {
                ui.label(format!("Control {}", fields.get("index").and_then(Value::as_u64).unwrap_or(0) + 1));
                if let Ok(mut rgba) = serde_json::from_value::<[f32; 4]>(fields.get("rgba").cloned().unwrap_or(Value::Null)) {
                    let mut hsv = egui::ecolor::Hsva::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
                    if egui::color_picker::color_picker_hsva_2d(ui, &mut hsv, egui::color_picker::Alpha::OnlyBlend) {
                        rgba = hsv.to_rgba_unmultiplied();
                    }
                    for (i, label) in ["R", "G", "B", "Alpha"].iter().enumerate() {
                        ui.add(egui::Slider::new(&mut rgba[i], 0.0..=1.0).text(*label));
                    }
                    fields.insert("rgba".into(), json!(rgba));
                }
                if let Some((reason, refused)) = &refusal
                    && refused == fields
                {
                    use craft::ui::contract::Show as _;
                    craft::ui::notices::Notice::new(craft::theme::variant::Tone::Bad, reason.clone())
                        .layout(craft::ui::notices::NoticeLayout::Inline)
                        .show(ui);
                }
                if finish {
                    form.request_close_as(CloseReason::Activated);
                }
                true
            });
        if self.held.refusal().is_some_and(|(_, f)| f != &self.fields) {
            self.held.clear_refusal();
        }
        if shown.picked == Some(0) && !self.held.is_waiting() {
            self.held.file(self.fields.clone());
        }
        if finish && shown.closed == Some(CloseReason::Activated) {
            return Some(self.held.finish().map_or(DialogResult::Cancel, DialogResult::Ok));
        }
        shown.closed.map(|_| DialogResult::Cancel)
    }
    fn confirm(&mut self, _: &egui::Context) -> Option<Self::Result> {
        if self.held.is_accepted() {
            return self.held.finish();
        }
        if !self.held.is_waiting() {
            self.held.file(self.fields.clone());
        }
        None
    }
    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }
    fn json_fields(&self) -> Option<Value> {
        Some(Value::Object(self.fields.clone()))
    }
    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if field != "rgba" {
            return Err("only RGBA is editable".into());
        }
        let rgba: [f32; 4] = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        if rgba.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v)) {
            return Err("RGBA must be in [0,1]".into());
        }
        self.fields.insert(field.into(), value);
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Runtime {
    uid: Option<u64>,
    preview: LivePreview,
}

pub(crate) fn pump(app: &mut VectorcraftApp, ctx: &egui::Context) {
    let Some(dialogs) = app.dialogs() else { return };
    let mut rt = std::mem::take(&mut app.nurbs_vertex_color_rt);
    let state = dialogs.with(|h| h.get_mut::<VertexDialog>().map(|d| (d.fields.clone(), d.held.take(), d.held.is_accepted())));
    let active = app.session.active().map(|s| s.uid);
    if let Some((fields, answer, accepted)) = state {
        let uid = fields.get("uid").and_then(Value::as_u64);
        if rt.uid != uid {
            rt = Runtime { uid, preview: LivePreview::default() };
        }
        if let Some(answer) = answer {
            let verdict = params(app, &answer).and_then(|p| {
                if answer.get("rgba") == answer.get("original") {
                    rt.preview.clone().cancel(app);
                    Ok(())
                } else {
                    rt.preview.clone().commit(app, "nurbs.update", p).map(drop)
                }
            });
            if verdict.is_ok() {
                rt.preview = LivePreview::default();
            }
            dialogs.with(|h| {
                if let Some(d) = h.get_mut::<VertexDialog>() {
                    d.held.answer(verdict.map_err(Label::from));
                }
            });
            ctx.request_repaint();
        } else if !accepted
            && uid == active
            && let Ok(p) = params(app, &fields)
        {
            rt.preview.run(app, fields.get("rgba") != fields.get("original"), "NURBS Vertex Color", "nurbs.update", &p);
        }
    } else {
        if rt.uid.is_some() && rt.uid == active {
            rt.preview.cancel(app);
        }
        rt = Runtime::default();
    }
    app.nurbs_vertex_color_rt = rt;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nurbs_vertex_picker_preview_cancel_confirm_and_undo_preserve_corner_weight() {
        let mut app = VectorcraftApp::new(vectorcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":400,"height":300})).unwrap();
        let id = app
            .run(
                "nurbs.create",
                json!({"controls":[{"x":20,"y":100},{"x":150,"y":20,"weight":1.7},{"x":300,"y":100}],"corners":[1],"color_stroke":{}}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let model = |app: &mut VectorcraftApp| app.run("nurbs.get", json!({"id":id})).unwrap();
        let original = model(&mut app);
        let mut d = fields(&app, &json!({"id":id,"index":1})).unwrap();
        d.insert("rgba".into(), json!([0.2, 0.5, 0.7, 0.4]));
        let p = params(&app, &d).unwrap();
        let mut preview = LivePreview::default();
        assert!(matches!(preview.run(&mut app, true, "NURBS Vertex Color", "nurbs.update", &p), Some(Ok(_))));
        assert_ne!(model(&mut app), original);
        preview.cancel(&mut app);
        assert_eq!(model(&mut app), original);
        let mut d = fields(&app, &json!({"id":id,"index":1})).unwrap();
        d.insert("rgba".into(), json!([0.0, 0.0, 1.0, 0.5]));
        let p = params(&app, &d).unwrap();
        LivePreview::default().commit(&mut app, "nurbs.update", p).unwrap();
        let modified = model(&mut app);
        let c: NurbsPath = serde_json::from_value(modified["curve"].clone()).unwrap();
        assert_eq!(c.controls()[1].color, [0.0, 0.0, 1.0, 0.5]);
        assert_eq!(c.controls()[1].weight, 1.7);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(model(&mut app), original);
        let mut d = fields(&app, &json!({"id":id,"index":1})).unwrap();
        d.insert("rgba".into(), json!([1.0, 0.0, 0.0, 2.0]));
        assert!(params(&app, &d).is_err());
        assert_eq!(model(&mut app), original);
    }
    #[test]
    fn nurbs_vertex_picker_edits_pasted_source_without_moving_bindings() {
        use vectorcraft_geom::{
            Point,
            nurbs::{ControlPoint, PasteMode},
        };
        let cp = |x, y| ControlPoint::new(Point::new(x, y), 1.0);
        let base = NurbsPath::from_controls(vec![cp(20.0, 100.0), cp(300.0, 100.0)]).unwrap();
        let child = NurbsPath::from_controls(vec![cp(80.0, 100.0), cp(160.0, 20.0), cp(240.0, 100.0)]).unwrap();
        let root = base.paste_curve(child, "Ink".into(), PasteMode::Normalized, 1.0).unwrap();
        let mut app = VectorcraftApp::new(vectorcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":400,"height":300})).unwrap();
        let id = app.run("nurbs.create", json!({"curve":root,"color_stroke":{}})).unwrap()["id"].as_u64().unwrap();
        let mut d = fields(&app, &json!({"id":id,"path":["Ink"],"index":1})).unwrap();
        d.insert("rgba".into(), json!([0.0, 1.0, 0.0, 0.25]));
        let p = params(&app, &d).unwrap();
        LivePreview::default().commit(&mut app, "nurbs.update", p).unwrap();
        let result = app.run("nurbs.get", json!({"id":id})).unwrap();
        let edited: NurbsPath = serde_json::from_value(result["curve"].clone()).unwrap();
        assert_eq!(edited.source_at(&["Ink".into()]).unwrap().controls()[1].color, [0.0, 1.0, 0.0, 0.25]);
        assert_eq!(edited.controls(), root.controls());
        assert_eq!(edited.pastes()[0].anchors, root.pastes()[0].anchors);
    }
}
