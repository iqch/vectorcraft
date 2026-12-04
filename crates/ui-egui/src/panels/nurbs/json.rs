//! Native file dialogs around Craft NURBS' standard CurveFile codec.
use crate::{
    VectorcraftApp,
    file_asks::{self, Owner},
};
use craft::host::{PickRequest, Picked};
use serde_json::{Value, json};

pub(crate) fn command(app: &mut VectorcraftApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    if !matches!(id, "nurbs.saveJSONFile" | "nurbs.loadJSONFile") {
        return None;
    }
    Some((|| {
        if id == "nurbs.saveJSONFile" {
            let exported = app.run("nurbs.exportJSON", p.clone())?;
            let text = exported.get("json").and_then(Value::as_str).ok_or("NURBS export returned no JSON")?;
            let bytes = text.as_bytes().to_vec();
            if let Some(download) = app.services.download.as_mut() {
                download("curve.json", &bytes)?;
                return Ok(json!({"download":"curve.json"}));
            }
            let request = PickRequest::save("nurbs-json").file_name("curve.json").filter("Craft NURBS JSON", &["json"]);
            return Ok(file_asks::save(app, request, bytes, Owner::Document, |_, _| Ok(Value::Null)));
        }
        let request = PickRequest::open("nurbs-json").filter("Craft NURBS JSON", &["json"]);
        Ok(file_asks::ask(app, request, Owner::Document, |app, picked| {
            let bytes = match picked {
                Picked::Contents(files) => match files.into_iter().next() {
                    Some((_, bytes)) => bytes,
                    None => return Ok(Value::Null),
                },
                _ => {
                    let Some(path) = picked.first_path() else { return Ok(Value::Null) };
                    let path = path.to_string_lossy();
                    if let Some(read) = app.services.read_head.as_ref() {
                        read(&path, vectorcraft_doc::nurbs_json::MAX_JSON_BYTES + 1)?
                    } else {
                        app.services.read.as_ref().ok_or("File reading is unavailable")?(&path)?
                    }
                }
            };
            if bytes.len() > vectorcraft_doc::nurbs_json::MAX_JSON_BYTES {
                return Err("NURBS JSON exceeds 64 MiB".into());
            }
            let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
            let result = app.run("nurbs.importJSON", json!({"json":text}))?;
            app.select_tool("nurbs");
            app.status(tl!("NURBS curve loaded from JSON"));
            Ok(result)
        }))
    })())
}

pub(super) fn show(app: &mut VectorcraftApp, ui: &mut egui::Ui) {
    let can_save = super::selected(app).is_some();
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(can_save, egui::Button::new(tl!("Save Curve as JSON"))).clicked()
            && let Err(error) = app.run("nurbs.saveJSONFile", json!({}))
        {
            app.status(error);
        }
        if ui.add_enabled(app.session.active().is_some(), egui::Button::new(tl!("Load Curve from JSON"))).clicked()
            && let Err(error) = app.run("nurbs.loadJSONFile", json!({}))
        {
            app.status(error);
        }
    });
    ui.separator();
}
