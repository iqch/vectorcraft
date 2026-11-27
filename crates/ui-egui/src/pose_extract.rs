//! Native asynchronous pose extraction through the shared ONNX worker.
#[cfg(not(target_arch = "wasm32"))]
mod native {
    use crate::VectorcraftApp;
    use craft::host::PickRequest;
    use serde_json::{Value, json};
    use std::{
        path::{Path, PathBuf},
        process::{Child, Command, Stdio},
        time::Duration,
    };
    use vectorcraft_doc::{ImageObject, NodeId, NodeKind};
    use vectorcraft_geom::Affine;

    #[derive(Clone)]
    struct Model {
        name: String,
        path: PathBuf,
        detector: bool,
        whole_body: bool,
    }
    pub(crate) struct Runtime {
        queued: std::collections::VecDeque<(u64, NodeId)>,
        open: bool,
        models: Vec<Model>,
        selected: usize,
        detector: usize,
        from_file: bool,
        whole_image: bool,
        threshold: f32,
        device: String,
        threads: usize,
        message: String,
        job: Option<Job>,
    }
    impl Default for Runtime {
        fn default() -> Self {
            Self {
                queued: Default::default(),
                open: false,
                models: vec![],
                selected: 0,
                detector: 0,
                from_file: false,
                whole_image: false,
                threshold: 0.3,
                device: std::env::var("VECTORCRAFT_MODELS_DEVICE").unwrap_or_else(|_| "cpu".into()),
                threads: std::env::var("VECTORCRAFT_MODELS_THREADS").ok().and_then(|s| s.parse::<usize>().ok()).unwrap_or(6).clamp(1, 64),
                message: String::new(),
                job: None,
            }
        }
    }
    struct Job {
        automatic: bool,
        child: Child,
        document: u64,
        source: Option<(NodeId, Box<ImageObject>)>,
        folder: PathBuf,
    }
    impl Drop for Job {
        fn drop(&mut self) {
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }

    fn scan(dir: &Path, depth: usize, models: &mut Vec<Model>) -> Result<(), String> {
        if depth > 8 || models.len() >= 128 {
            return Ok(());
        }
        let detail = dir.join("detail.json");
        if detail.is_file() {
            let value: Value =
                serde_json::from_slice(&std::fs::read(&detail).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", detail.display()))?;
            let file = value["onnx_config"]["save_file"].as_str().unwrap_or("end2end.onnx");
            let path = dir.join(file);
            let task = value["codebase"]["task"].as_str().unwrap_or("");
            let config = value["codebase"]["config"].as_str().unwrap_or("");
            if path.is_file() && matches!(task, "PoseDetection" | "ObjectDetection") {
                let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("model").to_owned();
                if (task == "ObjectDetection" || dir.join("pipeline.json").is_file()) && !models.iter().any(|m| m.path == path) {
                    models.push(Model {
                        name,
                        path,
                        detector: task == "ObjectDetection",
                        whole_body: config.contains("wholebody") || config.contains("ucoco"),
                    });
                }
            }
        }
        let mut dirs = vec![];
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                dirs.push(entry.path());
            }
        }
        dirs.sort();
        for child in dirs {
            scan(&child, depth + 1, models)?;
        }
        Ok(())
    }
    fn load(rt: &mut Runtime) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let candidates = [
            exe.parent().unwrap_or(Path::new(".")).join("models/models.json"),
            std::env::current_dir().map_err(|e| e.to_string())?.join("models/models.json"),
        ];
        let catalog = candidates.iter().find(|p| p.is_file()).ok_or("models/models.json missing")?;
        let text = std::fs::read_to_string(catalog).map_err(|e| e.to_string())?;
        let value: Value =
            serde_json::from_str(&crate::remove_background::clean_json(text.trim_start_matches('\u{feff}'))).map_err(|e| e.to_string())?;
        let relative = value["openpose"].as_str().ok_or("models.json must contain an openpose directory")?;
        let mut roots = vec![catalog.parent().unwrap_or(Path::new(".")).to_path_buf()];
        roots.extend(
            std::env::var("VECTORCRAFT_MODELS_PATHS")
                .unwrap_or_default()
                .split(';')
                .filter(|s| !s.trim().is_empty())
                .map(|s| PathBuf::from(s.trim().trim_matches('"'))),
        );
        let mut models = vec![];
        for root in roots {
            let dir = root.join(relative);
            if dir.is_dir() {
                scan(&dir, 0, &mut models)?;
                if models.iter().any(|m| !m.detector) {
                    break;
                }
            }
        }
        if !models.iter().any(|m| !m.detector) {
            return Err("No OpenPose extractors found; check VECTORCRAFT_MODELS_PATHS and models.json openpose".into());
        }
        models.sort_by_key(|m| {
            (
                if m.name == "dwpose-t" {
                    0
                } else if m.name == "rtmpose-t" {
                    1
                } else {
                    2
                },
                m.name.clone(),
            )
        });
        rt.models = models;
        rt.selected = rt.models.iter().position(|m| !m.detector).unwrap_or(0);
        rt.detector = rt.models.iter().position(|m| m.detector).unwrap_or(0);
        rt.message = "Models found. Choose a source and start processing.".into();
        Ok(())
    }
    fn folder() -> Result<PathBuf, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..4096 {
            let path = std::env::temp_dir().join(format!("vectorcraft-pose-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Cannot create worker directory".into())
    }

    pub(crate) fn available(app: &VectorcraftApp) -> bool {
        app.session
            .active()
            .is_some_and(|s| s.selection.objects.iter().any(|id| matches!(s.doc.node(*id).map(|n| &n.kind), Some(NodeKind::Image(_)))))
    }
    pub(crate) fn running(app: &VectorcraftApp) -> bool {
        app.pose_extract_rt.job.is_some()
    }
    /// Place queues only newly created raster nodes, independently of later selection changes.
    pub(crate) fn placed(app: &mut VectorcraftApp, result: &Value) {
        let Some(state) = app.session.active() else {
            return;
        };
        let uid = state.uid;
        let mut images = std::collections::BTreeSet::new();
        if let Some(ids) = result["ids"].as_array() {
            for id in ids.iter().filter_map(Value::as_u64) {
                if let Some(node) = state.doc.node(NodeId(id)) {
                    node.walk(&mut |node| {
                        if matches!(node.kind, NodeKind::Image(_)) {
                            images.insert(node.id);
                        }
                    });
                }
            }
        }
        for id in images {
            if !app.pose_extract_rt.queued.contains(&(uid, id)) {
                app.pose_extract_rt.queued.push_back((uid, id));
            }
        }
        if !app.pose_extract_rt.queued.is_empty() {
            app.pose_extract_rt.open = true;
        }
    }
    pub(crate) fn command(app: &mut VectorcraftApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
        if !matches!(id, "pose.extract.panel" | "pose.extract.start" | "pose.extract.cancel" | "pose.extract.status") {
            return None;
        }
        let result: Result<Value, String> = match id {
            "pose.extract.panel" => {
                app.pose_extract_rt.open = true;
                app.pose_extract_rt.from_file = p["source"].as_str() == Some("file");
                match load(&mut app.pose_extract_rt) {
                    Ok(()) => Ok(json!({"open":true})),
                    Err(e) => {
                        app.pose_extract_rt.message = e.clone();
                        Err(e)
                    }
                }
            }
            "pose.extract.start" => start(app),
            "pose.extract.cancel" => {
                app.pose_extract_rt.job = None;
                app.pose_extract_rt.queued.clear();
                app.pose_extract_rt.message = "Processing canceled".into();
                Ok(json!({"cancelled":true}))
            }
            _ => Ok(
                json!({"running":app.pose_extract_rt.job.is_some(),"queued":app.pose_extract_rt.queued.len(),"message":app.pose_extract_rt.message}),
            ),
        };
        if let Err(error) = &result {
            app.pose_extract_rt.message = error.clone();
            app.ui.status = error.clone();
        }
        Some(result)
    }
    fn start(app: &mut VectorcraftApp) -> Result<Value, String> {
        start_source(app, None, false, None)
    }
    fn start_source(app: &mut VectorcraftApp, source_id: Option<NodeId>, automatic: bool, file_bytes: Option<Vec<u8>>) -> Result<Value, String> {
        if app.pose_extract_rt.job.is_some() {
            return Err("Pose extraction is already running".into());
        }
        if crate::remove_background::running(app) {
            return Err("Another ONNX operation is still running".into());
        }
        if app.pose_extract_rt.models.is_empty() {
            load(&mut app.pose_extract_rt)?;
        }
        let model = app.pose_extract_rt.models.get(app.pose_extract_rt.selected).filter(|m| !m.detector).ok_or("Choose a pose model")?.clone();
        let detector = app.pose_extract_rt.models.get(app.pose_extract_rt.detector).filter(|m| m.detector).map(|m| m.path.clone());
        if !app.pose_extract_rt.whole_image && detector.is_none() {
            return Err("Choose a person detector or enable whole-image mode".into());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let helper = exe.with_file_name(if cfg!(windows) { "onnx-worker.exe" } else { "onnx-worker" });
        if !helper.is_file() {
            return Err("onnx-worker missing; run scripts/build.ps1".into());
        }
        let (bytes, source) = if let Some(bytes) = file_bytes {
            (bytes, None)
        } else if app.pose_extract_rt.from_file && source_id.is_none() {
            if app.automation_asked() { return Err("File picking is unavailable to automation".into()); }
            let request = PickRequest::open("pose").filter("Raster", &["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff", "gif"]);
            return Ok(crate::file_asks::ask(app, request, crate::file_asks::Owner::Document, move |app, picked| {
                let Some(path) = picked.first_path() else { return Ok(json!({"cancelled":true})) };
                let bytes = app.services.read.as_ref().ok_or("File reading unavailable")?(&path.to_string_lossy())?;
                start_source(app, None, automatic, Some(bytes))
            }));
        } else {
            let state = app.session.active().ok_or("No document")?;
            let id = source_id
                .or_else(|| {
                    state.selection.objects.iter().copied().find(|id| matches!(state.doc.node(*id).map(|n| &n.kind), Some(NodeKind::Image(_))))
                })
                .ok_or("Select a raster image")?;
            let Some(NodeKind::Image(image)) = state.doc.node(id).map(|n| &n.kind) else {
                return Err("Placed raster disappeared".into());
            };
            let blob = state.doc.images.get(&image.key).or(image.pixels.as_deref()).ok_or("Raster pixels unavailable; embed the image first")?;
            (blob.bytes.as_slice().to_vec(), Some((id, image.clone())))
        };
        if bytes.len() > 256 * 1024 * 1024 {
            return Err("Raster file exceeds 256 MiB".into());
        }
        let document = app.session.active().ok_or("No document")?.uid;
        let dir = folder()?;
        let input = dir.join("input");
        let output = dir.join("pose.json");
        std::fs::write(&input, bytes).map_err(|e| e.to_string())?;
        let request = dir.join("request.json");
        std::fs::write(&request,serde_json::to_vec_pretty(&json!({"operation":"pose","model":model.path,"detector":detector,"input":input,"output":output,"device":app.pose_extract_rt.device,"threads":app.pose_extract_rt.threads,"whole_image":app.pose_extract_rt.whole_image,"detection_threshold":app.pose_extract_rt.threshold})).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        let log = std::fs::File::create(dir.join("worker.log")).map_err(|e| e.to_string())?;
        let mut process = Command::new(&helper);
        process.arg(&request).stdin(Stdio::null()).stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?)).stderr(Stdio::from(log));
        if std::env::var_os("ORT_DYLIB_PATH").is_none() {
            process.env(
                "ORT_DYLIB_PATH",
                helper.with_file_name(if cfg!(windows) {
                    "onnxruntime.dll"
                } else if cfg!(target_os = "macos") {
                    "libonnxruntime.dylib"
                } else {
                    "libonnxruntime.so"
                }),
            );
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            process.creation_flags(0x08000000);
        }
        let child = process.spawn().map_err(|e| e.to_string())?;
        app.pose_extract_rt.message = format!("{} — processing; log: {}", model.name, dir.display());
        app.pose_extract_rt.job = Some(Job { child, document, source, folder: dir.clone(), automatic });
        Ok(json!({"started":true,"logs":dir}))
    }

    pub(crate) fn poll(app: &mut VectorcraftApp, ctx: &egui::Context) {
        if app.pose_extract_rt.job.is_none() && !app.pose_extract_rt.queued.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
            let documents: std::collections::BTreeSet<_> = app.session.documents().iter().map(|s| s.uid).collect();
            app.pose_extract_rt.queued.retain(|(doc, _)| documents.contains(doc));
            if !app.session.in_interaction()
                && !crate::remove_background::running(app)
                && let Some(uid) = app.session.active().map(|s| s.uid)
                && let Some(index) = app.pose_extract_rt.queued.iter().position(|(doc, _)| *doc == uid)
                && let Some((_, id)) = app.pose_extract_rt.queued.remove(index)
                && let Err(error) = start_source(app, Some(id), true, None)
            {
                app.ui.status = error.clone();
                app.pose_extract_rt.message = error;
            }
        }
        let Some(job) = &mut app.pose_extract_rt.job else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(100));
        let status = match job.child.try_wait() {
            Ok(None) => return,
            other => other,
        };
        if app.session.in_interaction() {
            return;
        }
        if status.as_ref().is_ok_and(|s| s.is_some_and(|s| s.success()))
            && app.session.active().map(|s| s.uid) != Some(job.document)
            && app.session.documents().iter().any(|s| s.uid == job.document)
        {
            app.pose_extract_rt.message = "Result ready. Return to the source document.".into();
            return;
        }
        let Some(job) = app.pose_extract_rt.job.take() else {
            return;
        };
        let result = (|| -> Result<usize, String> {
            if !status.map_err(|e| e.to_string())?.ok_or("Worker status missing")?.success() {
                return Err(format!("Worker failed; see {}", job.folder.join("worker.log").display()));
            }
            let state = app.session.active().filter(|s| s.uid == job.document).ok_or("Source document closed; result kept in worker logs")?;
            let previous_selection = job.automatic.then(|| (state.selection.clone(), state.isolation));
            let value: Value =
                serde_json::from_slice(&std::fs::read(job.folder.join("pose.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            let count = value["people"].as_array().ok_or("Invalid worker result")?.len();
            if count == 0 {
                return Err("No people found. Try lowering the threshold or using single-person mode.".into());
            }
            let width = value["canvas_width"].as_f64().filter(|v| *v > 0.).ok_or("Image width missing")?;
            let height = value["canvas_height"].as_f64().filter(|v| *v > 0.).ok_or("Image height missing")?;
            let frame = if let Some((id, image)) = &job.source {
                if !matches!(state.doc.node(*id).map(|n|&n.kind),Some(NodeKind::Image(current))if current==image) {
                    return Err("Source raster changed; result kept in worker logs".into());
                }
                image.xf * Affine::scale_non_uniform(f64::from(image.width) / width, f64::from(image.height) / height)
            } else {
                let rect = state.doc.artboards.first().ok_or("No artboard")?.rect;
                let scale = (rect.width() / width).min(rect.height() / height);
                Affine::translate((rect.center().x - width * scale * 0.5, rect.center().y - height * scale * 0.5)) * Affine::scale(scale)
            };
            app.run("pose.import", json!({"data":value,"frame":frame.as_coeffs()}))?;
            if let Some((selection, isolation)) = previous_selection {
                app.session.select(|_, selected| *selected = selection).map_err(|e| e.to_string())?;
                if let Some(state) = app.session.active_mut() {
                    state.isolation = isolation;
                }
                app.sync_views();
            } else {
                app.select_tool("poseEdit");
            }
            let _ = std::fs::remove_file(job.folder.join("input"));
            Ok(count)
        })();
        match result {
            Ok(count) => {
                app.pose_extract_rt.message = format!("Pose objects created: {count}. Log: {}", job.folder.display());
            }
            Err(error) => {
                let message = format!("{error}; log: {}", job.folder.display());
                app.ui.status = message.clone();
                app.pose_extract_rt.message = message;
            }
        }
    }
    pub(crate) fn show(app: &mut VectorcraftApp, ctx: &egui::Context) {
        if !app.pose_extract_rt.open {
            return;
        }
        let mut open = true;
        let mut run = false;
        let mut refresh = false;
        let mut cancel = false;
        egui::Window::new("Extract Pose from Image")
            .id(egui::Id::unique("pose-extract-window"))
            .open(&mut open)
            .resizable(false)
            .default_width(430.)
            .show(ctx, |ui| {
                let rt = &mut app.pose_extract_rt;
                let busy = rt.job.is_some();
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut rt.from_file, false, "Selected Image");
                        ui.radio_value(&mut rt.from_file, true, "File from Disk");
                    });
                    egui::ComboBox::from_id_salt("pose-extractor")
                        .selected_text(rt.models.get(rt.selected).map_or("Choose a Model", |m| m.name.as_str()))
                        .show_ui(ui, |ui| {
                            for (i, m) in rt.models.iter().enumerate().filter(|(_, m)| !m.detector) {
                                ui.selectable_value(
                                    &mut rt.selected,
                                    i,
                                    format!("{} ({})", m.name, if m.whole_body { "body, face, hands" } else { "body" }),
                                );
                            }
                        });
                    ui.checkbox(&mut rt.whole_image, "Single Person in Entire Image (No Detector)");
                    ui.add_enabled_ui(!rt.whole_image, |ui| {
                        egui::ComboBox::from_id_salt("pose-detector")
                            .selected_text(rt.models.get(rt.detector).filter(|m| m.detector).map_or("Detector Not Found", |m| m.name.as_str()))
                            .show_ui(ui, |ui| {
                                for (i, m) in rt.models.iter().enumerate().filter(|(_, m)| m.detector) {
                                    ui.selectable_value(&mut rt.detector, i, &m.name);
                                }
                            });
                        ui.add(egui::Slider::new(&mut rt.threshold, 0.05..=0.95).text("Detector Threshold"));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Device");
                        egui::ComboBox::from_id_salt("pose-device").selected_text(&rt.device).show_ui(ui, |ui| {
                            for device in ["cpu", "cuda", "directml"] {
                                ui.selectable_value(&mut rt.device, device.into(), device);
                            }
                        });
                        ui.add(egui::DragValue::new(&mut rt.threads).range(1..=64).prefix("Threads "));
                    });
                    ui.horizontal(|ui| {
                        run = ui.button("Extract Pose").clicked();
                        refresh = ui.button("Refresh Models").clicked();
                    });
                });
                if busy {
                    ui.spinner();
                    cancel = ui.button("Cancel").clicked();
                }
                ui.label(&rt.message);
            });
        app.pose_extract_rt.open = open;
        if refresh {
            if let Err(e) = load(&mut app.pose_extract_rt) {
                app.pose_extract_rt.message = e;
            }
        }
        if cancel {
            app.pose_extract_rt.job = None;
            app.pose_extract_rt.queued.clear();
            app.pose_extract_rt.message = "Processing canceled".into();
        }
        if run {
            if let Err(e) = start(app) {
                app.pose_extract_rt.message = e;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn find_people_place_queues_clipped_raster() {
            let mut app = crate::VectorcraftApp::new(vectorcraft_engine::Session::new(), Default::default());
            app.run("file.new", serde_json::json!({"width":200,"height":100})).unwrap();
            app.run("shape.rectangle", serde_json::json!({"x":10,"y":10,"width":80,"height":60})).unwrap();
            let mut png = std::io::Cursor::new(vec![]);
            image::RgbaImage::from_pixel(8, 4, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
            crate::place::run_for_user(&mut app,&serde_json::json!({"name":"person.png","dataBase64":vectorcraft_format::base64_encode(png.get_ref()),"fit":true,"clip":true,"findPeople":true})).unwrap();
            assert_eq!(app.pose_extract_rt.queued.len(), 1);
            let (uid, id) = app.pose_extract_rt.queued[0];
            let state = app.session.active().unwrap();
            assert_eq!(uid, state.uid);
            assert!(matches!(state.doc.node(id).unwrap().kind, vectorcraft_doc::NodeKind::Image(_)));
            assert!(app.pose_extract_rt.job.is_none(), "placing only queues; inference starts later off the UI thread");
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
pub(crate) fn placed(_: &mut crate::VectorcraftApp, _: &serde_json::Value) {}
#[cfg(target_arch = "wasm32")]
pub(crate) fn running(_: &crate::VectorcraftApp) -> bool {
    false
}
#[cfg(target_arch = "wasm32")]
pub(crate) fn show(_: &mut crate::VectorcraftApp, _: &egui::Context) {}
#[cfg(target_arch = "wasm32")]
pub(crate) fn poll(_: &mut crate::VectorcraftApp, _: &egui::Context) {}
#[cfg(target_arch = "wasm32")]
pub(crate) fn command(_: &mut crate::VectorcraftApp, id: &str, _: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
    id.starts_with("pose.extract.").then(|| Err("Native ONNX inference is unavailable in the browser".into()))
}
