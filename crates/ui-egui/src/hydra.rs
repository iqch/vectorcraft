//! Native Hydra worker orchestration and object controls. No USD Python bindings.
use crate::VectorcraftApp;
use craft::host::PickRequest;
use serde_json::{Value, json};
use vectorcraft_doc::NodeId;
use vectorcraft_engine::cmd::hydra::{self as model, Spec};

#[cfg(not(target_arch = "wasm32"))]
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Runtime {
    open: bool,
    source: String,
    pub sdk: String,
    pub plugin_path: String,
    message: String,
    info: std::sync::Arc<Value>,
    info_key: Option<(u64, u64)>,
    preview: Option<egui::TextureHandle>,
    preview_key: String,
    draft: Option<(u64, u64, String, Spec)>,
    tab: u8,
    live_disabled: bool,
    pending: Option<Pending>,
    last_live: f64,
    renders_started: u64,
    collapsed: std::collections::HashSet<String>,
    tree_filter: String,
    inspected: Option<(u64, u64, String, String)>,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<Worker>,
    #[cfg(not(target_arch = "wasm32"))]
    running: Option<Job>,
}
struct Pending {
    document: u64,
    object: NodeId,
    spec: Spec,
}
#[cfg(not(target_arch = "wasm32"))]
struct Work {
    helper: PathBuf,
    sdk: PathBuf,
    plugins: String,
    request: Value,
    cancel: Arc<AtomicBool>,
    reply: Sender<Result<(Value, Vec<u8>), String>>,
}
#[cfg(not(target_arch = "wasm32"))]
struct Worker {
    tx: Sender<Work>,
    stop: Arc<AtomicBool>,
}
#[cfg(not(target_arch = "wasm32"))]
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    document: u64,
    object: NodeId,
    signature: String,
    operation: String,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<(Value, Vec<u8>), String>>,
}
impl Drop for Runtime {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(job) = &self.running {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

pub(crate) fn selected(app: &VectorcraftApp) -> Option<NodeId> {
    let doc = app.session.active()?;
    if doc.selection.objects.len() != 1 {
        return None;
    }
    let id = doc.selection.objects.first().copied()?;
    doc.doc.node(id).filter(|n| model::is_hydra(n)).map(|_| id)
}

fn choose_source(app: &mut VectorcraftApp, then: impl FnOnce(&mut VectorcraftApp, String) -> Result<Value, String> + 'static) -> Value {
    if app.automation_asked() {
        return Value::Null;
    }
    crate::file_asks::ask(
        app,
        PickRequest::open("hydra").filter("USD scene", &["usd", "usda", "usdc", "usdz"]),
        crate::file_asks::Owner::Document,
        move |app, picked| {
            let Some(path) = picked.first_path() else { return Ok(Value::Null) };
            then(app, path.to_string_lossy().into_owned())
        },
    )
}

pub(crate) fn command(app: &mut VectorcraftApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    match id {
        "hydra.new" => Some((|| {
            let Some(source) = p.get("scene").and_then(Value::as_str).map(str::to_owned) else {
                if app.automation_asked() {
                    return Err("An explicit USD scene path is required for automation".into());
                }
                app.hydra_rt.open = true;
                let mut p = p.clone();
                return Ok(choose_source(app, move |app, path| {
                    p["scene"] = json!(path);
                    app.run("hydra.new", p)
                }));
            };
            let mut spec = p.get("spec").cloned().unwrap_or_else(|| json!({}));
            if !spec.is_object() {
                return Err("Hydra spec must be an object".into());
            }
            spec["scene"] = json!(source);
            let result = app.run("hydra.create", json!({"spec":spec}))?;
            let object = result.get("id").and_then(Value::as_u64).ok_or("Hydra object was not created")?;
            app.hydra_rt.open = true;
            start(app, NodeId(object), "render")?;
            Ok(result)
        })()),
        "hydra.panel" => {
            app.hydra_rt.open = true;
            Some(Ok(json!({})))
        }
        "hydra.render" | "hydra.reload" | "hydra.inspectScene" => Some((|| {
            let object = model::selected(&app.session, p).map_err(|e| e.to_string())?;
            start(
                app,
                object,
                if id == "hydra.inspectScene" {
                    "inspect"
                } else if id == "hydra.reload" {
                    "reload"
                } else {
                    "render"
                },
            )?;
            Ok(json!({"background":true,"id":object.0}))
        })()),
        "hydra.cancel" => {
            cancel(app);
            Some(Ok(json!({})))
        }
        "hydra.status" => Some(Ok(
            json!({"message":app.hydra_rt.message,"sceneInfo":app.hydra_rt.info.as_ref(),"running":is_running(app),"pending":app.hydra_rt.pending.is_some(),"rendersStarted":app.hydra_rt.renders_started,"lastLiveStart":app.hydra_rt.last_live}),
        )),
        "hydra.preview" => Some((|| {
            if app.ui.answering_control && app.automation_roots.is_some() {
                return Err("Native USD rendering requires an unrestricted trusted loopback session".into());
            }
            let object = model::selected(&app.session, p).map_err(|e| e.to_string())?;
            let doc = app.session.active().ok_or("no document open")?;
            let base = app
                .hydra_rt
                .pending
                .as_ref()
                .filter(|q| q.document == doc.uid && q.object == object)
                .map(|q| q.spec.clone())
                .or_else(|| doc.doc.node(object).and_then(model::spec))
                .ok_or("not a Hydra object")?;
            let mut value = serde_json::to_value(base).map_err(|e| e.to_string())?;
            let changes = p.get("values").and_then(Value::as_object).ok_or("values must be an object")?;
            if let Some(map) = value.as_object_mut() {
                for (k, v) in changes {
                    map.insert(k.clone(), v.clone());
                }
            }
            let spec: Spec = serde_json::from_value(value).map_err(|e| e.to_string())?;
            spec.validate()?;
            let signature = doc.doc.node(object).and_then(model::spec).ok_or("not a Hydra object")?.signature()?;
            app.hydra_rt.draft = Some((doc.uid, object.0, signature, spec.clone()));
            app.hydra_rt.pending = Some(Pending { document: doc.uid, object, spec });
            Ok(json!({"queued":true}))
        })()),
        _ => None,
    }
}

fn is_running(app: &VectorcraftApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.hydra_rt.running.is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}
fn cancel(app: &mut VectorcraftApp) {
    app.hydra_rt.pending = None;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(job) = &app.hydra_rt.running {
        job.cancel.store(true, Ordering::Relaxed);
    }
    app.hydra_rt.message = "Render cancelled; previous pixels kept".into();
}

fn start(app: &mut VectorcraftApp, object: NodeId, operation: &str) -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, object, operation);
        Err("Hydra rendering requires the native desktop worker".into())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if app.ui.answering_control && app.automation_roots.is_some() {
            return Err(
                "Native USD dependencies cannot be confined to automation roots; use the interactive UI or an unrestricted trusted loopback session"
                    .into(),
            );
        }
        let doc = app.session.active().ok_or("no document open")?;
        let spec = doc.doc.node(object).and_then(model::spec).ok_or("select a Hydra object")?;
        spec.validate()?;
        let document = doc.uid;
        let signature = spec.signature()?;
        let helper = std::env::var_os("VECTORCRAFT_HYDRA_HELPER")
            .map(PathBuf::from)
            .or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.join("hydra-render.exe"))))
            .ok_or("cannot locate Hydra helper")?;
        if !helper.is_file() {
            return Err(format!("Native Hydra helper not found: {}. Run scripts/build-hydra.cmd", helper.display()));
        }
        if app.hydra_rt.sdk.is_empty() {
            app.hydra_rt.sdk =
                std::env::var("VECTORCRAFT_HYDRA_SDK").unwrap_or_else(|_| "C:/Program Files/Side Effects Software/Houdini 22.0.368".into());
        }
        let sdk = PathBuf::from(&app.hydra_rt.sdk);
        let plugins = if app.hydra_rt.plugin_path.is_empty() {
            std::env::var("VECTORCRAFT_HYDRA_PLUGIN_PATH").unwrap_or_default()
        } else {
            app.hydra_rt.plugin_path.clone()
        };
        let mut request = serde_json::to_value(spec).map_err(|e| e.to_string())?;
        request["operation"] = json!(if operation == "reload" { "render" } else { operation });
        request["reload"] = json!(operation == "reload");
        if let Some(previous) = app.hydra_rt.running.take() {
            previous.cancel.store(true, Ordering::Relaxed);
        }
        let flag = Arc::new(AtomicBool::new(false));
        let cancelled = flag.clone();
        let (tx, rx) = channel();
        if app.hydra_rt.worker.is_none() {
            let (sender, receiver) = channel::<Work>();
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = stop.clone();
            std::thread::Builder::new()
                .name("hydra-session".into())
                .spawn(move || {
                    let mut client = None;
                    while !stopped.load(Ordering::Relaxed) {
                        match receiver.recv_timeout(Duration::from_millis(100)) {
                            Ok(work) => {
                                let result = if work.cancel.load(Ordering::Relaxed) {
                                    Err("Render cancelled".into())
                                } else {
                                    run_worker(&work.helper, &work.sdk, &work.plugins, &work.request, &work.cancel, &mut client)
                                };
                                // Closing the UI or superseding a job may drop its receiver.
                                let _ = work.reply.send(result);
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(_) => break,
                        }
                    }
                    drop(client);
                })
                .map_err(|e| e.to_string())?;
            app.hydra_rt.worker = Some(Worker { tx: sender, stop });
        }
        let worker = app.hydra_rt.worker.as_ref().ok_or("Hydra session is unavailable")?;
        worker.tx.send(Work { helper, sdk, plugins, request, cancel: cancelled, reply: tx }).map_err(|_| "Hydra session disconnected")?;
        let operation = operation.to_string();
        app.hydra_rt.running = Some(Job { document, object, signature, operation, cancel: flag, result: rx });
        app.hydra_rt.renders_started = app.hydra_rt.renders_started.saturating_add(1);
        app.hydra_rt.message = "Hydra is rendering…".into();
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Client {
    folder: PathBuf,
    process: std::process::Child,
    key: (PathBuf, PathBuf, String),
}
#[cfg(not(target_arch = "wasm32"))]
impl Drop for Client {
    fn drop(&mut self) {
        // Only the helper owned by this session is stopped.
        let _ = self.process.kill();
        let _ = self.process.wait();
        for file in ["request.json", "request.tmp", "response.json", "response.tmp", "pixels.rgba", "worker.log"] {
            let _ = std::fs::remove_file(self.folder.join(file));
        }
        // Never recurse through a temporary directory or user-provided path.
        let _ = std::fs::remove_dir(&self.folder);
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn spawn_client(helper: &Path, sdk: &Path, plugins: &str) -> Result<Client, String> {
    use std::{
        fs,
        process::{Command, Stdio},
    };
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut created = None;
    for _ in 0..64 {
        let folder = std::env::temp_dir().join(format!("vectorcraft-hydra-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match fs::create_dir(&folder) {
            Ok(()) => {
                created = Some(folder);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    let folder = created.ok_or("cannot create an exclusive Hydra session directory")?;
    let spawn = (|| {
        let output = fs::File::create(folder.join("worker.log")).map_err(|e| e.to_string())?;
        let mut path = vec![sdk.join("bin")];
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
        let mut paths = vec![sdk.join("bin/usd_plugins")];
        if !plugins.is_empty() {
            paths.extend(std::env::split_paths(plugins));
        }
        let mut command = Command::new(helper);
        command
            .arg("--serve")
            .arg(&folder)
            .arg(std::process::id().to_string())
            .env("PATH", std::env::join_paths(path).map_err(|e| e.to_string())?)
            .env("PXR_PLUGINPATH_NAME", std::env::join_paths(paths).map_err(|e| e.to_string())?)
            .env("HFS", sdk)
            .stdin(Stdio::null())
            .stderr(Stdio::from(output.try_clone().map_err(|e| e.to_string())?))
            .stdout(Stdio::from(output));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        command.spawn().map_err(|e| e.to_string())
    })();
    match spawn {
        Ok(process) => Ok(Client { folder, process, key: (helper.to_owned(), sdk.to_owned(), plugins.into()) }),
        Err(e) => {
            let _ = fs::remove_file(folder.join("worker.log"));
            let _ = fs::remove_dir(folder);
            Err(e)
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn run_worker(
    helper: &Path,
    sdk: &Path,
    plugins: &str,
    request: &Value,
    cancel: &AtomicBool,
    client: &mut Option<Client>,
) -> Result<(Value, Vec<u8>), String> {
    use std::fs;
    let key = (helper.to_owned(), sdk.to_owned(), plugins.to_owned());
    let reuse = client.as_mut().is_some_and(|c| c.key == key && matches!(c.process.try_wait(), Ok(None)));
    if !reuse {
        *client = None;
        *client = Some(spawn_client(helper, sdk, plugins)?);
    }
    let run = (|| {
        let session = client.as_mut().ok_or("Hydra session unavailable")?;
        let response = session.folder.join("response.json");
        let raw = session.folder.join("pixels.rgba");
        // Single owner / single request: removing the preceding reply before atomic dispatch is safe.
        if response.exists() {
            fs::remove_file(&response).map_err(|e| e.to_string())?;
        }
        let input = session.folder.join("request.tmp");
        fs::write(&input, serde_json::to_vec(request).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        fs::rename(&input, session.folder.join("request.json")).map_err(|e| e.to_string())?;
        let began = Instant::now();
        let limit = Duration::from_secs(request.get("timeout").and_then(Value::as_u64).unwrap_or(60) + 15);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("Render cancelled".into());
            }
            if began.elapsed() > limit || fs::metadata(session.folder.join("worker.log")).is_ok_and(|m| m.len() > 8 * 1024 * 1024) {
                return Err("Hydra timed out or exceeded the log limit".into());
            }
            if response.exists() {
                break;
            }
            if let Some(status) = session.process.try_wait().map_err(|e| e.to_string())? {
                return Err(format!("Hydra worker exited with {status}; check SDK and plugin paths"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if fs::metadata(&response).map_err(|e| e.to_string())?.len() > 4 * 1024 * 1024 {
            return Err("Hydra response too large".into());
        }
        let info: Value = serde_json::from_slice(&fs::read(response).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        if info.get("ok").and_then(Value::as_bool) != Some(true) {
            return Ok((info, Vec::new()));
        }
        if request.get("operation").and_then(Value::as_str) != Some("render") {
            return Ok((info, Vec::new()));
        }
        let w = request.get("width").and_then(Value::as_u64).unwrap_or(0);
        let h = request.get("height").and_then(Value::as_u64).unwrap_or(0);
        if w == 0
            || h == 0
            || w > 16384
            || h > 16384
            || w * h > 16_777_216
            || info.get("width").and_then(Value::as_u64) != Some(w)
            || info.get("height").and_then(Value::as_u64) != Some(h)
        {
            return Err("invalid Hydra dimensions".into());
        }
        if fs::metadata(&raw).map_err(|e| e.to_string())?.len() != w * h * 4 {
            return Err("incomplete Hydra RGBA image".into());
        }
        let bytes = fs::read(raw).map_err(|e| e.to_string())?;
        let image = image::RgbaImage::from_raw(w as u32, h as u32, bytes).ok_or("invalid RGBA result")?;
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok((info, png.into_inner()))
    })();
    if run.is_err() {
        *client = None;
    }
    match run {
        Ok((info, _)) if info.get("ok").and_then(Value::as_bool) != Some(true) => {
            Err(info.get("error").and_then(Value::as_str).unwrap_or("Hydra worker failed").into())
        }
        other => other,
    }
}

pub(crate) fn poll(app: &mut VectorcraftApp, ctx: &egui::Context) {
    poll_finished(app, ctx);
    pump_live(app, ctx);
}

fn pump_live(app: &mut VectorcraftApp, ctx: &egui::Context) {
    if app.hydra_rt.pending.is_none() {
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(25));
    if is_running(app) {
        return;
    }
    let now = app.now();
    if now - app.hydra_rt.last_live < 0.25 {
        return;
    }
    let Some(pending) = app.hydra_rt.pending.take() else {
        return;
    };
    if app.session.active().map(|d| d.uid) != Some(pending.document) {
        return;
    }
    let result = pending
        .spec
        .validate()
        .and_then(|_| serde_json::to_value(&pending.spec).map_err(|e| e.to_string()))
        .and_then(|values| app.run("hydra.set", json!({"id":pending.object.0,"values":values})));
    if let Err(e) = result {
        app.hydra_rt.message = e;
        return;
    }
    if let Some((document, id, signature, _)) = &mut app.hydra_rt.draft
        && *document == pending.document
        && *id == pending.object.0
    {
        *signature = pending.spec.signature().unwrap_or_default();
    }
    app.hydra_rt.last_live = now;
    if let Err(e) = start(app, pending.object, "render") {
        app.hydra_rt.message = e;
    }
}

fn poll_finished(app: &mut VectorcraftApp, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(job) = app.hydra_rt.running.as_ref() else {
            return;
        };
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
                return;
            }
            Err(_) => Err("Hydra worker disconnected".into()),
        };
        let Some(job) = app.hydra_rt.running.take() else {
            return;
        };
        if job.cancel.load(Ordering::Relaxed) {
            app.hydra_rt.message = "Render cancelled; previous pixels kept".into();
            return;
        }
        if app.session.active().map(|d| d.uid) != Some(job.document) {
            app.hydra_rt.message = "Document changed; render result discarded".into();
            return;
        }
        let current = app.session.active().and_then(|d| d.doc.node(job.object)).and_then(model::spec).and_then(|s| s.signature().ok());
        if current.as_deref() != Some(job.signature.as_str()) {
            app.hydra_rt.message = "Hydra settings changed; result discarded".into();
            return;
        }
        match result {
            Ok((info, png)) => {
                app.hydra_rt.info = std::sync::Arc::new(info);
                app.hydra_rt.info_key = Some((job.document, job.object.0));
                if !png.is_empty() {
                    match app
                        .run("hydra.cache", json!({"id":job.object.0,"signature":job.signature,"dataBase64":vectorcraft_format::base64_encode(&png)}))
                    {
                        Ok(_) => {
                            app.hydra_rt.message = if app.hydra_rt.info.get("converged").and_then(Value::as_bool) == Some(false) {
                                "Rendered preview; delegate did not converge before the limit"
                            } else {
                                "Hydra render complete"
                            }
                            .into();
                            app.hydra_rt.preview_key.clear();
                        }
                        Err(e) => app.hydra_rt.message = e,
                    }
                } else {
                    app.hydra_rt.message = format!("Hydra {} complete", job.operation);
                }
            }
            Err(e) => app.hydra_rt.message = e,
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

pub(crate) fn properties(app: &mut VectorcraftApp, ui: &mut egui::Ui, id: NodeId) {
    ui.label(egui::RichText::new("Hydra · USD").strong());
    if ui.button("Scene / camera / renderer…").clicked() {
        app.hydra_rt.open = true;
    }
    ui.horizontal(|ui| {
        if ui.button("Render").clicked()
            && let Err(e) = start(app, id, "render")
        {
            app.hydra_rt.message = e;
        }
        if is_running(app) && ui.button("Cancel").clicked() {
            cancel(app);
        }
    });
    ui.label(&app.hydra_rt.message);
}

pub(crate) fn show(app: &mut VectorcraftApp, ctx: &egui::Context) {
    if !app.hydra_rt.open {
        return;
    }
    let mut open = true;
    egui::Window::new("Hydra · USD scene").open(&mut open).default_size([1040.0, 760.0]).min_width(820.0).max_width(1440.0).vscroll(true).show(
        ctx,
        |ui| {
            let Some(id) = selected(app) else {
                ui.label("Select a Hydra object or create one from a USD file.");
                ui.horizontal(|ui| {
                    ui.add_sized([ui.available_width() - 220.0, 24.0], egui::TextEdit::singleline(&mut app.hydra_rt.source));
                    if ui.button("Choose USD…").clicked() {
                        choose_source(app, |app, path| {
                            app.hydra_rt.source = path;
                            Ok(Value::Null)
                        });
                    }
                    if ui.button("Create").clicked() {
                        let path = app.hydra_rt.source.clone();
                        if let Err(e) = app.run("hydra.new", json!({"scene":path})) {
                            app.hydra_rt.message = e;
                        }
                    }
                });
                ui.label(&app.hydra_rt.message);
                return;
            };
            let Some(stored) = app.session.active().and_then(|d| d.doc.node(id)).and_then(model::spec) else {
                return;
            };
            let document = app.session.active().map_or(0, |d| d.uid);
            let signature = stored.signature().unwrap_or_default();
            let mut config = app
                .hydra_rt
                .draft
                .as_ref()
                .filter(|(d, i, s, _)| *d == document && *i == id.0 && *s == signature)
                .map(|(_, _, _, s)| s.clone())
                .unwrap_or_else(|| stored.clone());
            let before = config.clone();
            let info = if app.hydra_rt.info_key == Some((document, id.0))
                && app.hydra_rt.info.get("scene").and_then(Value::as_str) == Some(config.scene.as_str())
            {
                app.hydra_rt.info.clone()
            } else {
                std::sync::Arc::new(Value::Null)
            };
            let inspect_key = (document, id.0, config.scene.clone(), config.renderer.clone());
            if info.is_null() && app.hydra_rt.inspected.as_ref() != Some(&inspect_key) && !is_running(app) {
                app.hydra_rt.inspected = Some(inspect_key);
                if let Err(e) = start(app, id, "inspect") {
                    app.hydra_rt.message = e;
                }
            }
            let mut render = false;
            let mut reload = false;
            let mut inspect = false;
            let mut apply = false;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut app.hydra_rt.tab, 0, "View");
                ui.selectable_value(&mut app.hydra_rt.tab, 1, "Scene and Renderer");
                ui.separator();
                let mut live = !app.hydra_rt.live_disabled;
                if ui.checkbox(&mut live, "Auto-update ≤ 4/s").changed() {
                    app.hydra_rt.live_disabled = !live;
                    if live {
                        render = true;
                    } else {
                        app.hydra_rt.pending = None;
                    }
                }
                if ui.button("Render").clicked() {
                    render = true;
                }
                if is_running(app) && ui.button("Stop").clicked() {
                    cancel(app);
                }
            });
            ui.separator();
            if app.hydra_rt.tab == 0 {
                view_controls(app, ui, id, &mut config, &info);
            } else {
                scene_controls(app, ui, id, &mut config, &info, &mut reload, &mut inspect);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if app.hydra_rt.live_disabled && ui.button("Apply").clicked() {
                    apply = true;
                }
                ui.label(&app.hydra_rt.message);
                if app.hydra_rt.pending.is_some() {
                    ui.spinner();
                    ui.label("Latest settings pending");
                }
                if let Some(ms) = info.get("elapsedMs").and_then(Value::as_f64) {
                    ui.label(format!("{ms:.0} ms"));
                }
            });
            let changed = config != before;
            let mut base = signature;
            if apply || reload || inspect {
                app.hydra_rt.pending = None;
                match serde_json::to_value(&config)
                    .map_err(|e| e.to_string())
                    .and_then(|values| app.run("hydra.set", json!({"id":id.0,"values":values})))
                {
                    Ok(_) => base = config.signature().unwrap_or_default(),
                    Err(e) => {
                        app.hydra_rt.message = e;
                        reload = false;
                        inspect = false;
                    }
                }
            }
            if reload {
                if let Err(e) = start(app, id, "reload") {
                    app.hydra_rt.message = e;
                }
            } else if inspect {
                if let Err(e) = start(app, id, "inspect") {
                    app.hydra_rt.message = e;
                }
            } else if render || (changed && !app.hydra_rt.live_disabled) {
                app.hydra_rt.pending = Some(Pending { document, object: id, spec: config.clone() });
                ui.ctx().request_repaint();
            }
            app.hydra_rt.draft = Some((document, id.0, base, config));
        },
    );
    app.hydra_rt.open = open;
}

fn angle_number(ui: &mut egui::Ui, label: &str, value: &mut f64, range: std::ops::RangeInclusive<f64>) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::DragValue::new(value).range(range).suffix("°").speed(0.25));
    });
}

fn view_controls(app: &mut VectorcraftApp, ui: &mut egui::Ui, id: NodeId, config: &mut Spec, info: &Value) {
    let width = ui.available_width();
    let image_width = (width - 400.0).clamp(240.0, 800.0);
    let image_height = (image_width * config.height as f32 / config.width.max(1) as f32).clamp(220.0, 470.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(200.0, image_height), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.label(egui::RichText::new("Camera").strong());
            {
                let options: Vec<_> = std::iter::once((String::new(), "Free View".to_owned()))
                    .chain(
                        info.get("cameras")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(|name| (name.to_owned(), name.to_owned())),
                    )
                    .collect();
                crate::extension_widgets::select_value(ui, "hydra-camera", "Camera", &mut config.camera, &options)
            };
            ui.add_enabled_ui(config.camera.is_empty(), |ui| {
                if ui.checkbox(&mut config.frame_scene, "Frame Scene").changed() && !config.frame_scene {
                    if let Some(distance) = info.get("resolvedDistance").and_then(Value::as_f64) {
                        config.distance = distance * config.zoom;
                    }
                    if let Some(target) = info.get("resolvedTarget").and_then(Value::as_array) {
                        for (i, v) in config.target.iter_mut().enumerate() {
                            *v = target.get(i).and_then(Value::as_f64).unwrap_or(*v);
                        }
                    }
                }
                ui.horizontal(|ui| {
                    ui.label("Distance");
                    ui.add_enabled(!config.frame_scene, egui::DragValue::new(&mut config.distance).range(0.0001..=1e12).speed(0.1));
                });
                ui.label("Camera Center");
                for (label, value) in ["X", "Y", "Z"].into_iter().zip(config.target.iter_mut()) {
                    ui.horizontal(|ui| {
                        ui.label(label);
                        ui.add_enabled(!config.frame_scene, egui::DragValue::new(value).speed(0.1));
                    });
                }
                ui.separator();
                angle_number(ui, "Pitch", &mut config.pitch, -90.0..=90.0);
                angle_number(ui, "Roll", &mut config.roll, -180.0..=180.0);
                angle_number(ui, "Yaw", &mut config.yaw, -180.0..=180.0);
                angle_number(ui, "FOV", &mut config.fov, 1.0..=179.99);
                ui.horizontal(|ui| {
                    ui.label("Zoom");
                    ui.add(egui::DragValue::new(&mut config.zoom).range(0.01..=100.0).speed(0.01));
                });
            });
            if !config.camera.is_empty() {
                ui.label("Transform and lens settings come from the USD camera.");
            }
        });
        ui.vertical(|ui| {
            ui.spacing_mut().slider_width = (image_width - 160.0).max(100.0);
            preview(app, ui, id, egui::vec2(image_width, image_height));
            ui.add_enabled_ui(config.camera.is_empty(), |ui| {
                ui.add(egui::Slider::new(&mut config.yaw, -180.0..=180.0).text("Yaw").suffix("°"));
                ui.add(egui::Slider::new(&mut config.zoom, 0.01..=100.0).logarithmic(true).text("Zoom ×"));
            });
            ui.add_sized([image_width, 24.0], egui::TextEdit::singleline(&mut config.camera).hint_text("USD camera path; leave empty for Free View"));
        });
        ui.add_enabled_ui(config.camera.is_empty(), |ui| {
            ui.horizontal_top(|ui| {
                for (label, value, min, max) in
                    [("Pitch", &mut config.pitch, -90.0, 90.0), ("Roll", &mut config.roll, -180.0, 180.0), ("FOV", &mut config.fov, 1.0, 179.99)]
                {
                    ui.vertical(|ui| {
                        ui.label(label);
                        ui.spacing_mut().slider_width = image_height - 35.0;
                        ui.add(egui::Slider::new(value, min..=max).vertical().show_value(false));
                    });
                }
            });
        });
    });
}

fn scene_controls(app: &mut VectorcraftApp, ui: &mut egui::Ui, id: NodeId, config: &mut Spec, info: &Value, reload: &mut bool, inspect: &mut bool) {
    ui.horizontal(|ui| {
        ui.label("USD");
        ui.add_sized([(ui.available_width() - 275.0).max(120.0), 24.0], egui::TextEdit::singleline(&mut config.scene));
        if ui.button("Replace Scene…").clicked() {
            let mut replacement = config.clone();
            choose_source(app, move |app, path| {
                replacement.scene = path;
                replacement.camera.clear();
                replacement.excluded_paths.clear();
                replacement.frame_scene = true;
                app.hydra_rt.pending = None;
                app.run("hydra.set", json!({"id":id.0,"values":replacement}))?;
                start(app, id, "reload")?;
                Ok(Value::Null)
            });
        }
        if ui.button("Reload").clicked() {
            *reload = true;
        }
    });
    ui.horizontal(|ui| {
        ui.label("Renderer");
        {
            let options: Vec<_> = info
                .get("renderers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|r| {
                    let id = r.get("id")?.as_str()?;
                    Some((id.to_owned(), r.get("label").and_then(Value::as_str).unwrap_or(id).to_owned()))
                })
                .collect();
            if crate::extension_widgets::select_value(ui, "hydra-renderer", "Renderer", &mut config.renderer, &options).changed() {
                config.renderer_settings.clear();
            }
        };
        ui.label("Size, px");
        ui.add(egui::DragValue::new(&mut config.width).range(1..=16384));
        ui.label("×");
        ui.add(egui::DragValue::new(&mut config.height).range(1..=16384));
    });
    ui.horizontal(|ui| {
        ui.label("Frame");
        ui.spacing_mut().slider_width = (ui.available_width() - 185.0).max(180.0);
        let first = info.get("startFrame").and_then(Value::as_f64).unwrap_or(1.0);
        let last = info.get("endFrame").and_then(Value::as_f64).unwrap_or(1.0).max(first);
        ui.add(egui::Slider::new(&mut config.frame, first..=last).show_value(false).step_by(1.0));
        ui.add(egui::DragValue::new(&mut config.frame).speed(0.1));
        ui.label(format!("[{first}…{last}]"));
    });
    ui.horizontal(|ui| {
        ui.label("Detail");
        ui.add(egui::Slider::new(&mut config.complexity, 1.0..=2.0).step_by(0.05));
        crate::extension_widgets::select_value(
            ui,
            "hydra-mode",
            "Mode",
            &mut config.draw_mode,
            &[
                ("smooth", "Smooth"),
                ("flat", "Flat Shading"),
                ("wireframe", "Wireframe"),
                ("wireOnSurface", "Wire on Surface"),
                ("points", "Points"),
                ("geometry", "Geometry"),
                ("geometryFlat", "Geometry: Flat"),
                ("geometrySmooth", "Geometry: Smooth"),
            ]
            .into_iter()
            .map(|(id, name)| (id.to_owned(), name.to_owned()))
            .collect::<Vec<_>>(),
        );
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut config.lighting, "Lighting");
        ui.checkbox(&mut config.scene_materials, "USD Materials");
        ui.checkbox(&mut config.scene_lights, "USD Lights");
        crate::extension_widgets::select_value(
            ui,
            "hydra-culling",
            "Culling",
            &mut config.cull_style,
            &["none", "back", "front", "backUnlessDoubleSided"].into_iter().map(|id| (id.to_owned(), id.to_owned())).collect::<Vec<_>>(),
        );
    });
    ui.horizontal(|ui| {
        ui.label("Purpose");
        ui.checkbox(&mut config.show_guides, "guide");
        ui.checkbox(&mut config.show_proxy, "proxy");
        ui.checkbox(&mut config.show_render, "render");
        ui.separator();
        ui.label("Time Limit, s");
        ui.add(egui::DragValue::new(&mut config.timeout).range(1..=3600));
        ui.label("Iterations");
        ui.add(egui::DragValue::new(&mut config.iterations).range(1..=4096));
    });
    ui.collapsing("Selected Renderer Settings", |ui| {
        if info.get("renderer").and_then(Value::as_str) != Some(config.renderer.as_str()) {
            ui.label("Refresh information after selecting a renderer.");
        } else {
            delegate_controls(ui, config, info);
        }
        if ui.button("Refresh Information").clicked() {
            *inspect = true;
        }
    });
    ui.separator();
    scene_tree(app, ui, config, info);
    ui.collapsing("Runtime Environment", |ui| {
        ui.label("SDK Directory");
        ui.text_edit_singleline(&mut app.hydra_rt.sdk);
        ui.label("Additional Plugin Paths (; separated)");
        ui.text_edit_singleline(&mut app.hydra_rt.plugin_path);
    });
}

fn delegate_controls(ui: &mut egui::Ui, config: &mut Spec, info: &Value) {
    let Some(settings) = info.get("rendererSettings").and_then(Value::as_array) else {
        ui.label("Information has not been loaded yet.");
        return;
    };
    if settings.is_empty() {
        ui.label("The renderer exposes no additional settings. Samples does not apply to this renderer.");
    }
    for setting in settings {
        let Some(key) = setting.get("key").and_then(Value::as_str) else {
            continue;
        };
        let label = setting.get("label").and_then(Value::as_str).unwrap_or(key);
        let is_samples = key == "convergedSamplesPerPixel";
        let mut value = config
            .renderer_settings
            .get(key)
            .cloned()
            .or_else(|| if is_samples { Some(json!(config.samples)) } else { None })
            .unwrap_or_else(|| setting.get("value").cloned().unwrap_or(Value::Null));
        let old = value.clone();
        ui.push_id(key, |ui| {
            ui.horizontal(|ui| {
                ui.label(label).on_hover_text(key);
                match &mut value {
                    Value::Bool(v) => {
                        ui.checkbox(v, "");
                    }
                    Value::Number(n) => {
                        if let Some(mut v) = n.as_i64() {
                            if ui
                                .add(egui::DragValue::new(&mut v).range(if is_samples { 1..=1_048_576 } else { i32::MIN as i64..=i32::MAX as i64 }))
                                .changed()
                            {
                                *n = v.into();
                            }
                        } else if let Some(mut v) = n.as_f64()
                            && ui.add(egui::DragValue::new(&mut v).speed(0.01)).changed()
                            && let Some(v) = serde_json::Number::from_f64(v)
                        {
                            *n = v;
                        }
                    }
                    Value::String(v) => {
                        ui.text_edit_singleline(v);
                    }
                    _ => {
                        ui.label("Unsupported value type");
                    }
                }
                if ui.small_button("Reset").clicked() {
                    config.renderer_settings.remove(key);
                    if is_samples {
                        config.samples = 64;
                    }
                }
            });
        });
        if value != old {
            if is_samples {
                config.samples = value.as_u64().unwrap_or(64).clamp(1, 1_048_576) as u32;
            }
            config.renderer_settings.insert(key.into(), value);
        }
    }
    ui.label("Samples (if exposed by the delegate) are samples per pixel: more samples reduce noise and increase render time.");
}

fn scene_tree(app: &mut VectorcraftApp, ui: &mut egui::Ui, config: &mut Spec, info: &Value) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("USD Tree").strong());
        ui.add(egui::TextEdit::singleline(&mut app.hydra_rt.tree_filter).hint_text("Search by path").desired_width(220.0));
        if ui.button("Enable All").clicked() {
            config.excluded_paths.clear();
        }
    });
    let Some(nodes) = info.get("tree").and_then(Value::as_array) else {
        ui.label("Scene tree information has not been loaded yet.");
        return;
    };
    if info.get("treeTruncated").and_then(Value::as_bool) == Some(true) {
        ui.label("Showing the first 20,000 scene nodes.");
    }
    let filter = app.hydra_rt.tree_filter.to_lowercase();
    let rows: Vec<_> = nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let path = n.get("path")?.as_str()?;
            if !filter.is_empty() && !path.to_lowercase().contains(&filter) {
                return None;
            }
            if filter.is_empty() && ancestors(path).any(|p| app.hydra_rt.collapsed.contains(p)) {
                return None;
            }
            Some((i, n, path))
        })
        .collect();
    egui::ScrollArea::vertical().id_salt("hydra-tree").max_height(300.0).show_rows(ui, 24.0, rows.len(), |ui, range| {
        for row in range {
            let Some((index, node, path)) = rows.get(row) else {
                continue;
            };
            ui.push_id(*index, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space((path.matches('/').count().saturating_sub(1) * 14).min(180) as f32);
                    let has_children =
                        nodes.get(index + 1).and_then(|n| n.get("path")).and_then(Value::as_str).is_some_and(|p| p.starts_with(&format!("{path}/")));
                    if has_children {
                        let closed = app.hydra_rt.collapsed.contains(*path);
                        if ui.small_button(if closed { "▶" } else { "▼" }).clicked() {
                            if closed {
                                app.hydra_rt.collapsed.remove(*path);
                            } else {
                                app.hydra_rt.collapsed.insert((*path).into());
                            }
                        }
                    } else {
                        ui.add_space(22.0);
                    }
                    let inherited = ancestors(path).any(|p| config.excluded_paths.iter().any(|x| x == p));
                    let mut enabled = !inherited && !config.excluded_paths.iter().any(|p| p == path);
                    if ui
                        .add_enabled(!inherited, egui::Checkbox::new(&mut enabled, node.get("name").and_then(Value::as_str).unwrap_or(path)))
                        .on_hover_text(*path)
                        .changed()
                    {
                        config.excluded_paths.retain(|p| p != path);
                        if !enabled {
                            config.excluded_paths.push((*path).into());
                        }
                    }
                    ui.weak(node.get("type").and_then(Value::as_str).unwrap_or(""));
                });
            });
        }
    });
}

fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').skip(1).map(|(i, _)| path.get(..i).unwrap_or(""))
}

fn preview(app: &mut VectorcraftApp, ui: &mut egui::Ui, id: NodeId, size: egui::Vec2) {
    let image = app.session.active().and_then(|d| {
        d.doc.node(id).and_then(|n| match &n.kind {
            vectorcraft_doc::NodeKind::Image(im) => d.doc.images.get(&im.key).map(|blob| (im.key.clone(), blob.bytes.clone())),
            _ => None,
        })
    });
    let Some((key, bytes)) = image else {
        return;
    };
    if app.hydra_rt.preview_key != key {
        app.hydra_rt.preview = None;
        // A cached object may have been relinked to arbitrary image bytes.
        let dimensions =
            image::ImageReader::new(std::io::Cursor::new(bytes.as_slice())).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok());
        if dimensions.is_some_and(|(w, h)| w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 16_777_216)
            && let Ok(image) = image::load_from_memory(&bytes)
        {
            let image = image.to_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            app.hydra_rt.preview = Some(ui.ctx().load_texture(
                "hydra-preview",
                egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                egui::TextureOptions::LINEAR,
            ));
            app.hydra_rt.preview_key = key;
        }
    }
    if let Some(texture) = &app.hydra_rt.preview {
        let painter = ui.painter().clone();
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let cell = 16.0;
        let colors = [ui.visuals().faint_bg_color, ui.visuals().extreme_bg_color];
        for y in 0..(size.y / cell).ceil() as usize {
            for x in 0..(size.x / cell).ceil() as usize {
                let tile = egui::Rect::from_min_size(rect.min + egui::vec2(x as f32 * cell, y as f32 * cell), egui::vec2(cell, cell)).intersect(rect);
                painter.rect_filled(tile, 0.0, colors[(x + y) % 2]);
            }
        }
        let aspect = texture.size_vec2();
        let scale = (size.x / aspect.x).min(size.y / aspect.y);
        let image_rect = egui::Rect::from_center_size(rect.center(), aspect * scale);
        painter.image(texture.id(), image_rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    }
}
