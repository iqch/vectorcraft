//! Optional native ONNX worker. The editor never loads inference libraries.
#[cfg(not(target_arch = "wasm32"))]
mod native {
    use crate::VectorcraftApp;
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};
    use std::{
        path::{Path, PathBuf},
        process::{Child, Command, Stdio},
        time::Duration,
    };
    use vectorcraft_doc::{NodeId, NodeKind};

    #[derive(Clone, Deserialize, Serialize)]
    struct Model {
        name: String,
        model: String,
        #[serde(default, alias = "cap")]
        caps: i64,
        #[serde(default)]
        rank: String,
        #[serde(default)]
        profile: String,
        #[serde(default = "auto")]
        activation: String,
    }
    fn auto() -> String {
        "auto".into()
    }
    #[derive(Default)]
    pub(crate) struct Runtime {
        open: bool,
        device: String,
        threads: usize,
        models: Vec<Model>,
        catalog: PathBuf,
        loaded: bool,
        selected: usize,
        message: String,
        job: Option<Job>,
    }
    struct Item {
        id: NodeId,
        key: String,
        output: PathBuf,
    }
    struct Job {
        child: Child,
        document: u64,
        items: Vec<Item>,
        folder: PathBuf,
    }
    impl Drop for Job {
        fn drop(&mut self) {
            // Only this operation's worker is owned by the editor.
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }
    // The supplied catalog allows trailing commas; keep quoted filenames intact.
    pub(crate) fn clean_json(source: &str) -> String {
        let mut out = String::with_capacity(source.len());
        let mut quoted = false;
        let mut escaped = false;
        let mut chars = source.chars().peekable();
        while let Some(c) = chars.next() {
            if quoted {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    quoted = false;
                }
            } else if c == '"' {
                quoted = true;
            } else if c == ',' && chars.clone().find(|c| !c.is_whitespace()).is_some_and(|c| c == ']' || c == '}') {
                continue;
            }
            out.push(c);
        }
        out
    }
    fn load(rt: &mut Runtime) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut paths = vec![];
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("models/models.json"));
        }
        if let Ok(dir) = std::env::current_dir() {
            paths.push(dir.join("models/models.json"));
        }
        let path = paths.into_iter().find(|p| p.is_file()).ok_or("models/models.json was not found")?;
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_str(&clean_json(text.trim_start_matches('\u{feff}'))).map_err(|e| e.to_string())?;
        let mut models: Vec<Model> =
            serde_json::from_value(value.get("remove background").cloned().ok_or("missing remove background catalog")?).map_err(|e| e.to_string())?;
        models.sort_by(|a, b| a.caps.cmp(&b.caps).then_with(|| a.name.cmp(&b.name)));
        if models.is_empty() {
            return Err("No background removal models in catalog".into());
        }
        rt.models = models;
        rt.catalog = path;
        rt.selected = rt.selected.min(rt.models.len().saturating_sub(1));
        rt.loaded = true;
        Ok(())
    }
    fn resolve(rt: &Runtime, model: &Model) -> Option<PathBuf> {
        let local = rt.catalog.parent()?.join(&model.model);
        if local.is_file() {
            return Some(local);
        }
        std::env::var("VECTORCRAFT_MODELS_PATHS")
            .unwrap_or_default()
            .split(';')
            .filter(|s| !s.trim().is_empty())
            .map(|s| Path::new(s.trim().trim_matches('"')).join(&model.model))
            .find(|p| p.is_file())
    }
    pub(crate) fn available(app: &VectorcraftApp) -> bool {
        app.session
            .active()
            .is_some_and(|d| d.selection.objects.iter().any(|id| matches!(d.doc.node(*id).map(|n| &n.kind), Some(NodeKind::Image(_)))))
    }
    pub(crate) fn running(app: &VectorcraftApp) -> bool {
        app.remove_background_rt.job.is_some()
    }
    pub(crate) fn button(app: &mut VectorcraftApp, ui: &mut egui::Ui) {
        if ui.button("Remove Background").clicked() {
            let _ = app.run("image.removeBackground.panel", json!({}));
        }
    }
    pub(crate) fn show(app: &mut VectorcraftApp, ctx: &egui::Context) {
        if !app.remove_background_rt.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Remove Background")
            .id(egui::Id::unique("remove-background-window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(430.0)
            .show(ctx, |ui| {
                if !app.remove_background_rt.loaded {
                    // A bad/missing catalog is retried by Refresh, not on every UI frame.
                    app.remove_background_rt.loaded = true;
                    if let Err(e) = load(&mut app.remove_background_rt) {
                        app.remove_background_rt.message = e;
                    }
                }
                let busy = app.remove_background_rt.job.is_some();
                let names: Vec<_> = app
                    .remove_background_rt
                    .models
                    .iter()
                    .map(|m| (m.name.clone(), m.rank.clone(), resolve(&app.remove_background_rt, m).is_some()))
                    .collect();
                let label = names.get(app.remove_background_rt.selected).map_or("Choose model", |m| m.0.as_str());
                {
                    use craft::ui::contract::Entry;
                    let entries: Vec<_> = names
                        .iter()
                        .enumerate()
                        .map(|(i, (name, rank, found))| {
                            let entry = Entry::new(i, name.clone()).description(format!(
                                "{rank}; {}",
                                if *found { "model found" } else { "file missing: check VECTORCRAFT_MODELS_PATHS" }
                            ));
                            if *found { entry.enabled(!busy) } else { entry.disabled_reason("Model file is missing: check VECTORCRAFT_MODELS_PATHS") }
                        })
                        .collect();
                    let (_, chosen) =
                        crate::extension_widgets::choice(ui, "remove-background-model", label, app.remove_background_rt.selected, &entries);
                    if let Some(chosen) = chosen {
                        app.remove_background_rt.selected = chosen;
                    }
                };
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Device");
                        crate::extension_widgets::select_value(
                            ui,
                            "remove-background-device",
                            "Device",
                            &mut app.remove_background_rt.device,
                            &["cpu", "cuda", "directml"].into_iter().map(|id| (id.to_owned(), id.to_owned())).collect::<Vec<_>>(),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("CPU threads");
                        ui.add(egui::DragValue::new(&mut app.remove_background_rt.threads).range(1..=64));
                    });
                });
                if ui
                    .add_enabled(
                        !busy && available(app) && names.get(app.remove_background_rt.selected).is_some_and(|m| m.2),
                        egui::Button::new("Apply"),
                    )
                    .clicked()
                {
                    let model = app.remove_background_rt.models.get(app.remove_background_rt.selected).map(|m| m.model.clone());
                    if let Err(e) = app.run(
                        "image.removeBackground",
                        json!({"model":model,"device":app.remove_background_rt.device,"threads":app.remove_background_rt.threads}),
                    ) {
                        app.remove_background_rt.message = e;
                    }
                }
                if busy && ui.button("Cancel").clicked() {
                    let _ = app.run("image.removeBackground.cancel", json!({}));
                }
                if ui.add_enabled(!busy, egui::Button::new("Refresh catalog")).clicked() {
                    match load(&mut app.remove_background_rt) {
                        Ok(()) => app.remove_background_rt.message.clear(),
                        Err(e) => app.remove_background_rt.message = e,
                    }
                }
                if !app.remove_background_rt.message.is_empty() {
                    ui.label(&app.remove_background_rt.message);
                }
                if busy {
                    ui.spinner();
                    ui.label("Removing background…");
                }
            });
        app.remove_background_rt.open = open;
    }
    pub(crate) fn command(app: &mut VectorcraftApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
        match id {
            "image.removeBackground.panel" => {
                let rt = &mut app.remove_background_rt;
                if rt.device.is_empty() {
                    rt.device = std::env::var("VECTORCRAFT_MODELS_DEVICE").unwrap_or_else(|_| "cpu".into());
                    rt.threads = std::env::var("VECTORCRAFT_MODELS_THREADS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(6).clamp(1, 64);
                }
                rt.open = true;
                Some(Ok(json!({"open":true})))
            }
            "image.removeBackground" => Some(start(app, p)),
            "image.removeBackground.cancel" => {
                app.remove_background_rt.job = None;
                app.remove_background_rt.message = "Cancelled".into();
                Some(Ok(json!({"cancelled":true})))
            }
            "image.removeBackground.status" => {
                Some(Ok(json!({"running":app.remove_background_rt.job.is_some(),"message":app.remove_background_rt.message})))
            }
            _ => None,
        }
    }
    fn start(app: &mut VectorcraftApp, params: &Value) -> Result<Value, String> {
        if crate::pose_extract::running(app) {
            return Err("A Pose ONNX operation is still running".into());
        }
        if app.remove_background_rt.job.is_some() {
            return Err("Background removal is already running".into());
        }
        if !app.remove_background_rt.loaded {
            load(&mut app.remove_background_rt)?;
        }
        let rt = &app.remove_background_rt;
        let model = if let Some(name) = params.get("model").and_then(Value::as_str) {
            rt.models.iter().find(|m| m.model == name || m.name == name)
        } else {
            rt.models.get(rt.selected)
        }
        .ok_or("Unknown model")?
        .clone();
        let model_path = resolve(rt, &model).ok_or_else(|| format!("Model file missing: {}", model.model))?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let helper = exe.with_file_name(if cfg!(windows) { "onnx-worker.exe" } else { "onnx-worker" });
        if !helper.is_file() {
            return Err("Remove Background worker is missing; run scripts/build.ps1".into());
        }
        let doc = app.session.active().ok_or("No active document")?;
        let ids: Vec<_> =
            doc.selection.objects.iter().copied().filter(|id| matches!(doc.doc.node(*id).map(|n| &n.kind), Some(NodeKind::Image(_)))).collect();
        if ids.is_empty() || ids.len() > 128 {
            return Err("Select 1..128 raster images".into());
        }
        let folder = job_folder()?;
        let mut items = vec![];
        let mut requests = vec![];
        for (index, id) in ids.into_iter().enumerate() {
            if !doc.doc.is_editable(id) {
                return Err("A selected raster is locked".into());
            }
            let Some(NodeKind::Image(image)) = doc.doc.node(id).map(|n| &n.kind) else {
                return Err("Raster disappeared".into());
            };
            let blob = doc.doc.images.get(&image.key).or(image.pixels.as_deref()).ok_or("Raster pixels are unavailable; embed the image first")?;
            let input = folder.join(format!("input-{index}"));
            let output = folder.join(format!("output-{index}.png"));
            std::fs::write(&input, blob.bytes.as_slice()).map_err(|e| e.to_string())?;
            requests.push(json!({"input":input,"output":output}));
            items.push(Item { id, key: image.key.clone(), output });
        }
        let profile = if !model.profile.is_empty() {
            model.profile.clone()
        } else if model.model.to_lowercase().contains("u2net") {
            "u2net".into()
        } else if model.model.to_lowercase().contains("isnet") {
            "isnet".into()
        } else {
            "imagenet".into()
        };
        let request = folder.join("request.json");
        std::fs::write(
            &request,
            serde_json::to_vec_pretty(&json!({"model":model_path,"profile":profile,"activation":model.activation,
            "device":params.get("device").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| std::env::var("VECTORCRAFT_MODELS_DEVICE").unwrap_or_else(|_| "cpu".into())),
            "threads":params.get("threads").and_then(Value::as_u64).unwrap_or_else(|| std::env::var("VECTORCRAFT_MODELS_THREADS").ok().and_then(|s| s.parse().ok()).unwrap_or(6)),"items":requests}))
            .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let log = std::fs::File::create(folder.join("worker.log")).map_err(|e| e.to_string())?;
        let mut process = Command::new(&helper);
        process.arg(&request).stdin(Stdio::null()).stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?)).stderr(Stdio::from(log));
        if std::env::var_os("ORT_DYLIB_PATH").is_none() {
            let dll = helper.with_file_name(if cfg!(windows) {
                "onnxruntime.dll"
            } else if cfg!(target_os = "macos") {
                "libonnxruntime.dylib"
            } else {
                "libonnxruntime.so"
            });
            process.env("ORT_DYLIB_PATH", dll);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            process.creation_flags(0x08000000);
        }
        let child = process.spawn().map_err(|e| format!("Cannot start worker: {e}; logs: {}", folder.display()))?;
        app.remove_background_rt.message = format!("{}; logs: {}", model.name, folder.display());
        app.remove_background_rt.job = Some(Job { child, document: doc.uid, items, folder: folder.clone() });
        Ok(json!({"started":true,"logs":folder}))
    }
    fn job_folder() -> Result<PathBuf, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..4096 {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let folder = std::env::temp_dir().join(format!("vectorcraft-remove-background-{}-{sequence}", std::process::id()));
            match std::fs::create_dir(&folder) {
                Ok(()) => return Ok(folder),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Cannot allocate a worker log directory".into())
    }
    pub(crate) fn poll(app: &mut VectorcraftApp, ctx: &egui::Context) {
        let Some(job) = &mut app.remove_background_rt.job else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(100));
        let status = match job.child.try_wait() {
            Ok(None) => return,
            other => other,
        };
        let Some(job) = app.remove_background_rt.job.take() else {
            return;
        };
        let result = (|| -> Result<(), String> {
            let status = status.map_err(|e| e.to_string())?.ok_or("Worker status unavailable")?;
            if !status.success() {
                return Err(format!("Worker failed ({status}). See {}", job.folder.join("worker.log").display()));
            }
            let doc = app.session.active().filter(|d| d.uid == job.document).ok_or("Active document changed; result was not applied")?;
            let mut commands = vec![];
            for item in &job.items {
                if !doc.doc.is_editable(item.id)
                    || !matches!(doc.doc.node(item.id).map(|n| &n.kind), Some(NodeKind::Image(image)) if image.key == item.key)
                {
                    return Err("Source raster changed or was locked; result was not applied".into());
                }
                let bytes = std::fs::read(&item.output).map_err(|e| e.to_string())?;
                commands
                    .push(json!({"command":"image.replaceBytes","params":{"id":item.id.0,"dataBase64":vectorcraft_format::base64_encode(&bytes)}}));
            }
            app.run("command.batch", json!({"label":"Remove Background","commands":commands}))?;
            // Keep small request/log files; successful jobs need no duplicate image buffers on disk.
            for (index, item) in job.items.iter().enumerate() {
                let _ = std::fs::remove_file(job.folder.join(format!("input-{index}")));
                let _ = std::fs::remove_file(&item.output);
            }
            Ok(())
        })();
        app.remove_background_rt.message = match result {
            Ok(()) => "Background removed. Undo is available.".into(),
            Err(e) => format!("{e}; files: {}", job.folder.display()),
        };
    }
    #[cfg(test)]
    mod tests {
        #[test]
        fn remove_background_catalog_trailing_commas_preserve_strings() {
            let input = r#"{"remove background":[{"name":"quoted \",]","model":"x.onnx","cap":2},],}"#;
            let value: serde_json::Value = serde_json::from_str(&super::clean_json(input)).unwrap();
            let models: Vec<super::Model> = serde_json::from_value(value["remove background"].clone()).unwrap();
            assert_eq!(models[0].caps, 2);
            assert_eq!(models[0].name, "quoted \",]");
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::*;

#[cfg(target_arch = "wasm32")]
#[derive(Default)]
pub(crate) struct Runtime;
#[cfg(target_arch = "wasm32")]
pub(crate) fn available(_: &crate::VectorcraftApp) -> bool {
    false
}
#[cfg(target_arch = "wasm32")]
pub(crate) fn running(_: &crate::VectorcraftApp) -> bool {
    false
}
#[cfg(target_arch = "wasm32")]
pub(crate) fn button(_: &mut crate::VectorcraftApp, _: &mut egui::Ui) {}
#[cfg(target_arch = "wasm32")]
pub(crate) fn show(_: &mut crate::VectorcraftApp, _: &egui::Context) {}
#[cfg(target_arch = "wasm32")]
pub(crate) fn poll(_: &mut crate::VectorcraftApp, _: &egui::Context) {}
#[cfg(target_arch = "wasm32")]
pub(crate) fn command(_: &mut crate::VectorcraftApp, id: &str, _: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
    id.starts_with("image.removeBackground").then(|| Err("Remove Background requires the native application".into()))
}
