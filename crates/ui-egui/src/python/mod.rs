//! Optional desktop CPython host. Python never borrows the live Rust document:
//! queries get a detached snapshot, callbacks run after a frame/command boundary.
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyModule};
use serde_json::{Value, json};

use crate::{VectorcraftApp, menus};

mod console_ansi;
mod events;
pub(crate) mod remote;
mod repl;
pub mod ui;

const LIMIT: usize = 512;
const COMMAND: &str = "python.invoke";

#[derive(Clone)]
pub(super) struct Menu {
    path: Vec<String>,
    before: String,
    callback: Option<u64>,
}

pub(super) struct Item {
    pub id: u64,
    pub path: Vec<String>,
    pub label: String,
    callback: Py<PyAny>,
    pub icon: String,
    image: Option<ui::Icon>,
    pub bold: bool,
    pub italic: bool,
    pub color: Option<(u8, u8, u8)>,
    pub enabled: bool,
}

#[derive(Default)]
struct Host {
    ui: ui::UiState,
    menu_icons: std::collections::HashMap<Vec<String>, ui::Icon>,
    menu_glyphs: std::collections::HashMap<Vec<String>, String>,
    observer: events::Observer,
    ready: bool,
    started: bool,
    active: bool,
    version: String,
    document: Value,
    document_key: Option<(u64, u64)>,
    selection: Vec<u64>,
    paths: Vec<Vec<String>>,
    menus: Vec<Menu>,
    items: Vec<Item>,
    next_id: u64,
    logs: Vec<String>,
    files: Vec<String>,
    show_log: bool,
    initialized: bool,
    requests: Vec<(u64, u64, String, Value, Vec<u64>)>,
    request_id: u64,
    document_uid: u64,
    session: Option<vectorcraft_engine::Session>,
}

thread_local! { static HOST: RefCell<Host> = RefCell::new(Host::default()); }

fn host<T>(f: impl FnOnce(&mut Host) -> PyResult<T>) -> PyResult<T> {
    HOST.with(|cell| {
        let mut h = cell.try_borrow_mut().map_err(|_| PyRuntimeError::new_err("reentrant Python host call"))?;
        if !h.active {
            return Err(PyRuntimeError::new_err("VectorCraft API is available on the application's UI thread only"));
        }
        f(&mut h)
    })
}

fn record(text: String) {
    log::info!("Python: {text}");
    HOST.with(|cell| {
        if let Ok(mut h) = cell.try_borrow_mut() {
            if h.logs.len() >= LIMIT {
                h.logs.remove(0);
            }
            h.logs.push(text.chars().take(16_384).collect());
        }
    });
}

#[pyfunction]
fn _log(text: String) {
    record(text);
}

#[pyfunction]
fn _show_log() -> PyResult<()> {
    host(|h| {
        h.show_log = true;
        Ok(())
    })
}

#[pyfunction]
fn _document_json() -> PyResult<String> {
    host(|h| Ok(h.document.to_string()))
}

#[pyfunction]
fn _object_tree_json() -> PyResult<String> {
    host(|h| Ok(h.document.get("layers").cloned().unwrap_or_else(|| json!([])).to_string()))
}

#[pyfunction]
fn _menu_paths_json() -> PyResult<String> {
    host(|h| Ok(json!(h.paths).to_string()))
}

/// Lend the owned session to Python for this call, without raw pointers or nested UI loops.
/// The drop guard restores it even if a Rust dependency unwinds.
fn with_session<T>(app: &mut VectorcraftApp, f: impl FnOnce() -> T) -> T {
    struct Restore<'a>(&'a mut vectorcraft_engine::Session);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            HOST.with(|h| {
                if let Some(session) = h.borrow_mut().session.take() {
                    *self.0 = session;
                }
            });
        }
    }
    HOST.with(|h| h.borrow_mut().session = Some(std::mem::take(&mut app.session)));
    let _restore = Restore(&mut app.session);
    f()
}

#[pyfunction]
fn _execute(command: String, params: String) -> PyResult<String> {
    if params.len() > 100 * 1024 * 1024 {
        return Err(PyValueError::new_err("request too large"));
    }
    let params = serde_json::from_str(&params).map_err(|e| PyValueError::new_err(e.to_string()))?;
    host(|h| {
        let session = h.session.as_mut().ok_or_else(|| {
            PyRuntimeError::new_err("engine access outside host tick: connect this Qt handler with vectorcraft.qt_callback(handler)")
        })?;
        h.observer.observe(session);
        let result = vectorcraft_engine::guard::catch_panic(|| session.execute(&command, &params))
            .map_err(PyRuntimeError::new_err)?
            .map_err(|e| PyRuntimeError::new_err(e.to_string()));
        h.observer.observe(session);
        h.document = session.execute("document.inspect", &json!({})).unwrap_or_else(|_| json!({"layers": []}));
        h.document_uid = session.active().map_or(0, |d| d.uid);
        h.document_key = session.active().map(|d| (d.uid, d.revision));
        result.map(|v| v.to_string())
    })
}

#[pyfunction]
fn _watch(document_id: Option<u64>) -> PyResult<(u64, u64)> {
    host(|h| {
        let session = h.session.as_ref().ok_or_else(|| PyRuntimeError::new_err("subscribe inside a startup, menu or qt_callback handler"))?;
        let uid = document_id.or_else(|| session.active().map(|d| d.uid)).ok_or_else(|| PyValueError::new_err("no active document"))?;
        h.observer.observe(session);
        h.observer.watch(session, uid).map_err(PyValueError::new_err)?;
        Ok((uid, h.observer.sequence))
    })
}

#[pyfunction]
fn _unwatch(document_id: u64) -> PyResult<()> {
    host(|h| {
        h.observer.unwatch(document_id);
        Ok(())
    })
}

#[pyfunction]
fn _events_json() -> PyResult<String> {
    host(|h| {
        if let Some(session) = &h.session {
            h.observer.observe(session);
        }
        Ok(h.observer.take().to_string())
    })
}

#[pyfunction]
fn _event_origin(origin: Vec<u64>) -> PyResult<()> {
    if origin.len() > LIMIT {
        return Err(PyValueError::new_err("event dependency chain is too long"));
    }
    host(|h| {
        h.observer.origin = origin;
        Ok(())
    })
}

#[pyfunction]
fn _submit(command: String, params: String) -> PyResult<u64> {
    if params.len() > 100 * 1024 * 1024 {
        return Err(PyValueError::new_err("request too large"));
    }
    let params: Value = serde_json::from_str(&params).map_err(|e| PyValueError::new_err(e.to_string()))?;
    host(|h| {
        if h.requests.len() >= 32 {
            return Err(PyRuntimeError::new_err("Python request queue is full"));
        }
        h.request_id += 1;
        h.requests.push((h.request_id, h.document_uid, command, params, h.observer.origin.clone()));
        Ok(h.request_id)
    })
}

#[pyfunction]
fn _cancel_request(id: u64) -> PyResult<()> {
    host(|h| {
        h.requests.retain(|r| r.0 != id);
        Ok(())
    })
}

fn valid_path(path: &[String]) -> bool {
    !path.is_empty() && path.len() <= 16 && path.iter().all(|p| !p.trim().is_empty() && p.len() <= 256)
}

#[pyfunction]
fn _register_menu(path: Vec<String>, before: String) -> PyResult<()> {
    host(|h| {
        if !valid_path(&path) {
            return Err(PyValueError::new_err("invalid menu path"));
        }
        if path.len() == 1 && !menus::menu_tree().iter().any(|(title, _)| *title == before) {
            return Err(PyValueError::new_err("before must name an existing built-in top-level menu"));
        }
        if h.paths.contains(&path) {
            return Ok(());
        }
        if h.menus.len() >= LIMIT {
            return Err(PyValueError::new_err("too many Python menus"));
        }
        let parent = path.get(..path.len().saturating_sub(1)).unwrap_or_default();
        if !parent.is_empty() && !h.paths.iter().any(|p| p == parent) {
            return Err(PyValueError::new_err("parent menu does not exist"));
        }
        h.paths.push(path.clone());
        h.menus.push(Menu { path, before, callback: None });
        h.ui.request_repaint();
        Ok(())
    })
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (path, label, callback, icon, bold, italic, color, enabled, monochrome=false, icon_color=None))]
fn _add_item(
    path: Vec<String>,
    label: String,
    callback: Py<PyAny>,
    icon: String,
    bold: bool,
    italic: bool,
    color: Option<(u8, u8, u8)>,
    enabled: bool,
    monochrome: bool,
    icon_color: Option<(u8, u8, u8, u8)>,
) -> PyResult<u64> {
    let image = ui::item_icon(&icon, monochrome, icon_color)?;
    host(|h| {
        if !h.paths.contains(&path) {
            return Err(PyValueError::new_err("menu does not exist"));
        }
        if label.trim().is_empty() || label.len() > 1024 || icon.len() > 4096 {
            return Err(PyValueError::new_err("invalid menu label/icon"));
        }
        if h.items.len() >= LIMIT {
            return Err(PyValueError::new_err("too many Python menu items"));
        }
        h.next_id = h.next_id.saturating_add(1);
        let id = h.next_id;
        h.items.push(Item { id, path, label, callback, icon, image, bold, italic, color, enabled });
        h.ui.request_repaint();
        Ok(id)
    })
}

#[pyfunction]
fn _set_menu_callback(path: Vec<String>, callback: Py<PyAny>) -> PyResult<()> {
    host(|h| if h.menus.iter().any(|m| m.path == path) { Ok(()) } else { Err(PyValueError::new_err("a Qt menu needs its own custom menu title")) })?;
    let id = _add_item(path.clone(), "Qt menu".into(), callback, String::new(), false, false, None, true, false, None)?;
    host(|h| {
        let m = h.menus.iter_mut().find(|m| m.path == path).ok_or_else(|| PyValueError::new_err("a Qt menu needs its own custom menu title"))?;
        m.callback = Some(id);
        Ok(())
    })
}

fn install(py: Python<'_>) -> PyResult<()> {
    let module = PyModule::new(py, "vectorcraft")?;
    ui::install(&module)?;
    module.add_function(wrap_pyfunction!(_log, &module)?)?;
    module.add_function(wrap_pyfunction!(_submit, &module)?)?;
    module.add_function(wrap_pyfunction!(_execute, &module)?)?;
    module.add_function(wrap_pyfunction!(_watch, &module)?)?;
    module.add_function(wrap_pyfunction!(_unwatch, &module)?)?;
    module.add_function(wrap_pyfunction!(_events_json, &module)?)?;
    module.add_function(wrap_pyfunction!(_event_origin, &module)?)?;
    module.add_function(wrap_pyfunction!(_cancel_request, &module)?)?;
    module.add_function(wrap_pyfunction!(_show_log, &module)?)?;
    module.add_function(wrap_pyfunction!(_document_json, &module)?)?;
    module.add_function(wrap_pyfunction!(_object_tree_json, &module)?)?;
    module.add_function(wrap_pyfunction!(_menu_paths_json, &module)?)?;
    module.add_function(wrap_pyfunction!(_register_menu, &module)?)?;
    module.add_function(wrap_pyfunction!(_add_item, &module)?)?;
    module.add_function(wrap_pyfunction!(_set_menu_callback, &module)?)?;
    py.import("sys")?.getattr("modules")?.set_item("vectorcraft", &module)?;
    let deployed = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.join("vectorcraft_bootstrap.py")));
    let source = match deployed.filter(|p| p.is_file()) {
        Some(path) => std::fs::read_to_string(path).map_err(|e| PyRuntimeError::new_err(e.to_string()))?,
        None => include_str!("bootstrap.py").to_string(),
    };
    let code = std::ffi::CString::new(source).map_err(|e| PyValueError::new_err(e.to_string()))?;
    py.run(&code, Some(&module.dict()), None)
}

fn error(py: Python<'_>, e: PyErr) {
    let text = py
        .import("traceback")
        .and_then(|m| m.call_method1("format_exception", (e.value(py),)))
        .and_then(|v| v.extract::<Vec<String>>())
        .map(|v| v.concat())
        .unwrap_or_else(|_| e.to_string());
    record(text);
}

/// Primary scripts directories, then each PYTHON_PATH entry in order. Empty entries
/// never mean the current directory; aliases of the same file execute only once.
fn startup_files(primary: &[PathBuf], extra: Option<&std::ffi::OsStr>) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    let dirs = primary.iter().cloned().chain(extra.into_iter().flat_map(std::env::split_paths));
    let mut paths = Vec::new();
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    for (index, dir) in dirs.enumerate() {
        if index >= LIMIT {
            return Err("VECTORCRAFT_SCRIPTS_DIR and PYTHON_PATH contain too many directories".into());
        }
        if dir.as_os_str().is_empty() {
            continue;
        }
        if dir.is_dir() {
            paths.push(dir.canonicalize().map_err(|e| e.to_string())?);
        }
        let file = dir.join("userSetup.py");
        if file.is_file() {
            let file = file.canonicalize().map_err(|e| e.to_string())?;
            let key = if cfg!(windows) { file.to_string_lossy().to_lowercase() } else { file.to_string_lossy().into_owned() };
            if seen.insert(key) {
                files.push(file);
            }
        }
    }
    Ok((paths, files))
}

/// VECTORCRAFT_SCRIPTS_DIR uses semicolons on every supported desktop OS.
fn configured_scripts_dirs(value: &std::ffi::OsStr) -> Vec<PathBuf> {
    #[cfg(unix)]
    let dirs = {
        use std::os::unix::ffi::OsStrExt;
        value.as_bytes().split(|&b| b == b';').map(|part| PathBuf::from(std::ffi::OsStr::from_bytes(part)))
    };
    #[cfg(not(unix))]
    let dirs = std::env::split_paths(value);
    dirs.filter(|p| !p.as_os_str().is_empty()).collect()
}

fn scripts_dirs() -> Vec<PathBuf> {
    if let Some(value) = std::env::var_os("VECTORCRAFT_SCRIPTS_DIR") {
        let dirs = configured_scripts_dirs(&value);
        if !dirs.is_empty() {
            return dirs;
        }
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.join("scripts"))).filter(|p| p.is_dir()) {
        return vec![dir];
    }
    vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts")]
}

fn available_paths() -> Vec<Vec<String>> {
    fn visit(path: &[String], items: &[craft::menu::Node], out: &mut Vec<Vec<String>>) {
        for item in items {
            if let craft::menu::Node::Submenu { label: title, children: items, .. } = item {
                let mut child = path.to_vec();
                child.push(title.to_string());
                out.push(child.clone());
                visit(&child, items, out);
            }
        }
    }
    let mut out = vec![];
    for (title, items) in menus::menu_tree() {
        let path = vec![title.to_string()];
        out.push(path.clone());
        visit(&path, &items, &mut out);
    }
    out
}

fn refresh(app: &mut VectorcraftApp) {
    HOST.with(|h| {
        if let Ok(mut h) = h.try_borrow_mut() {
            h.document_uid = app.session.active().map_or(0, |d| d.uid);
        }
    });
    let key = app.session.active().map(|d| (d.uid, d.revision));
    let selection: Vec<_> = app.session.active().map(|d| d.selection.objects.iter().map(|id| id.0).collect()).unwrap_or_default();
    let changed = HOST.with(|h| h.try_borrow().is_ok_and(|h| h.document_key != key || h.selection != selection || h.document.is_null()));
    if changed {
        let document = if key.is_some() {
            app.session.execute("document.inspect", &json!({})).unwrap_or_else(|e| json!({"layers": [], "error": e.to_string()}))
        } else {
            json!({"layers": [], "selection": [], "artboards": []})
        };
        HOST.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                h.document = document;
                h.document_key = key;
                h.selection = selection;
            }
        });
    }
}

/// Record an edit boundary without invoking Python or borrowing the application later.
pub(crate) fn observe_session(session: &vectorcraft_engine::Session) {
    HOST.with(|h| {
        if let Ok(mut h) = h.try_borrow_mut() {
            h.observer.observe(session);
        }
    });
}

/// Called only after a completed UI pass. Startup waits for initial file loads.
pub fn ready() -> bool {
    HOST.with(|h| match h.try_borrow_mut() {
        Ok(mut h) if !h.ready => {
            h.ready = true;
            true
        }
        _ => false,
    })
}

pub fn tick(app: &mut VectorcraftApp, ctx: &egui::Context) {
    let remote_session = app.is_remote_session();
    // Unit harnesses must not execute a developer's personal startup scripts.
    if cfg!(test) {
        return;
    }
    ui::refresh_window(app);
    let start = HOST.with(|h| h.try_borrow().is_ok_and(|h| h.ready && !h.started));
    if start && app.opening.pending.is_empty() && !app.file_dialog_open() {
        HOST.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                h.started = true;
                h.active = true;
                h.paths = available_paths();
            }
        });
        refresh(app);
        // Deployment places python314.dll and its ._pth alongside the executable.
        // Keep the interpreter for process lifetime: Qt objects may retain Python.
        Python::initialize();
        with_session(app, || {
            Python::attach(|py| {
                let init = (|| -> PyResult<()> {
                    let sys = py.import("sys")?;
                    let version: (u8, u8) =
                        (sys.getattr("version_info")?.get_item(0)?.extract()?, sys.getattr("version_info")?.get_item(1)?.extract()?);
                    if version != (3, 14) {
                        return Err(PyRuntimeError::new_err("VectorCraft requires CPython 3.14"));
                    }
                    let text: String = sys.getattr("version")?.extract()?;
                    host(|h| {
                        h.version = text;
                        Ok(())
                    })?;
                    install(py)?;
                    host(|h| {
                        h.initialized = true;
                        Ok(())
                    })?;
                    let primary = scripts_dirs();
                    let extra = std::env::var_os("PYTHON_PATH");
                    record(format!(
                        "Python startup {}: executable={:?}, cwd={:?}\n",
                        crate::DELTA_REVISION,
                        std::env::current_exe(),
                        std::env::current_dir()
                    ));
                    record(format!("VECTORCRAFT_SCRIPTS_DIR={:?}\n", std::env::var_os("VECTORCRAFT_SCRIPTS_DIR")));
                    record(format!("PYTHON_PATH={extra:?}\n"));
                    for (index, dir) in primary.iter().enumerate() {
                        record(format!(
                            "Primary scripts [{index}]: {dir:?}; is_dir={}; userSetup.py={}\n",
                            dir.is_dir(),
                            dir.join("userSetup.py").is_file()
                        ));
                    }
                    let (paths, files) = startup_files(&primary, extra.as_deref()).map_err(PyRuntimeError::new_err)?;
                    record(format!("Python startup resolved paths: {paths:?}\n"));
                    record(format!("Python startup resolved files: {files:?}\n"));
                    // Add search directories in their configured order, ahead of site packages.
                    for path in paths.iter().rev() {
                        sys.getattr("path")?.call_method1("insert", (0, path.to_string_lossy().as_ref()))?;
                    }
                    for file in files {
                        let path = file.to_string_lossy().into_owned();
                        host(|h| {
                            h.files.push(path.clone());
                            Ok(())
                        })?;
                        record(format!("userSetup: {path}\n"));
                        let kwargs = PyDict::new(py);
                        kwargs.set_item("run_name", "__vectorcraft_userSetup__")?;
                        if let Err(e) = py.import("runpy")?.call_method("run_path", (&path,), Some(&kwargs)) {
                            error(py, e);
                        }
                    }
                    Ok(())
                })();
                if let Err(e) = init {
                    error(py, e);
                }
            })
        });
    }
    let active = HOST.with(|h| h.try_borrow().is_ok_and(|h| h.initialized));
    if active {
        HOST.with(|h| h.borrow_mut().observer.observe(&app.session));
        refresh(app);
        repl::tick(app, ctx);
        let requests = HOST.with(|h| h.try_borrow_mut().map(|mut h| std::mem::take(&mut h.requests)).unwrap_or_default());
        for (id, uid, command, params, origin) in requests {
            let active = Python::attach(|py| py.import("vectorcraft")?.call_method1("_request_active", (id,))?.extract::<bool>());
            if !matches!(active, Ok(true)) {
                continue;
            }
            HOST.with(|h| {
                let mut h = h.borrow_mut();
                h.observer.observe(&app.session);
                h.observer.origin = origin;
            });
            let result = if uid != app.session.active().map_or(0, |d| d.uid) {
                Err("active document changed before Python request ran".to_string())
            } else {
                vectorcraft_engine::guard::catch_panic(|| app.run(&command, params)).and_then(|r| r)
            };
            HOST.with(|h| {
                let mut h = h.borrow_mut();
                h.observer.observe(&app.session);
                h.observer.origin.clear();
            });
            Python::attach(|py| {
                let (value, err) = match result {
                    Ok(v) => (v.to_string(), String::new()),
                    Err(e) => ("null".into(), e),
                };
                if let Err(e) = py.import("vectorcraft").and_then(|m| m.call_method1("_complete", (id, value, err))) {
                    error(py, e);
                }
            });
        }
        with_session(app, || {
            Python::attach(|py| {
                let result = py.import("vectorcraft").and_then(|m| m.call_method0("_pump_qt")).and_then(|v| v.extract::<bool>());
                match result {
                    Ok(qt) => {
                        if qt {
                            ctx.request_repaint_after(Duration::from_millis(16));
                        }
                    }
                    Err(e) => error(py, e),
                }
                if remote_session {
                    remote::tick(ctx);
                }
            })
        });
        if HOST.with(|h| h.borrow().observer.pending()) {
            ctx.request_repaint();
        }
    }
    ui::repaint(ctx);
}

pub fn command(app: &mut VectorcraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        "python.info" => Some(Ok(HOST.with(|h| {
            h.try_borrow()
                .map(|h| json!({"revision":crate::DELTA_REVISION,"started":h.started,"version":h.version,"startupFiles":h.files,"logs":h.logs}))
                .unwrap_or(Value::Null)
        }))),
        "python.showConsole" => {
            repl::open();
            Some(Ok(json!({})))
        }
        "python.showLog" => {
            HOST.with(|h| {
                if let Ok(mut h) = h.try_borrow_mut() {
                    h.show_log = true;
                }
            });
            Some(Ok(json!({})))
        }
        COMMAND => {
            if !HOST.with(|h| h.try_borrow().is_ok_and(|h| h.initialized)) {
                return Some(Err("Python is not initialized".into()));
            }
            refresh(app);
            let Some(id) = params.get("id").and_then(Value::as_u64) else {
                return Some(Err("python.invoke needs an item id".into()));
            };
            Some(with_session(app, || {
                Python::attach(|py| {
                    let callback = host(|h| {
                        h.items
                            .iter()
                            .find(|i| i.id == id && i.enabled)
                            .map(|i| i.callback.clone_ref(py))
                            .ok_or_else(|| PyValueError::new_err("Python menu item not found or disabled"))
                    });
                    match callback.and_then(|f| f.call0(py)) {
                        Ok(value) => match py.import("vectorcraft").and_then(|m| m.call_method1("_schedule_callback", (value,))) {
                            Ok(_) => Ok(json!({"id":id})),
                            Err(e) => {
                                let msg = e.to_string();
                                error(py, e);
                                Err(msg)
                            }
                        },
                        Err(e) => {
                            let msg = e.to_string();
                            error(py, e);
                            Err(msg)
                        }
                    }
                })
            }))
        }
        _ => None,
    }
}

pub fn show_console(ctx: &egui::Context) {
    let initialized = HOST.with(|h| h.try_borrow().is_ok_and(|h| h.initialized));
    repl::show(ctx, initialized);
}

pub fn show_log(ctx: &egui::Context) {
    let (mut open, text) = HOST.with(|h| h.try_borrow().map(|h| (h.show_log, h.logs.join(""))).unwrap_or_default());
    if open {
        egui::Window::new("Python log").open(&mut open).default_size([720.0, 400.0]).show(ctx, |ui| {
            egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                ui.monospace(text);
            });
        });
        HOST.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                h.show_log = open;
            }
        });
    }
}

pub fn custom_roots(before: &str) -> Vec<String> {
    HOST.with(|h| {
        h.try_borrow()
            .map(|h| h.menus.iter().filter(|m| m.path.len() == 1 && m.before == before).filter_map(|m| m.path.first().cloned()).collect())
            .unwrap_or_default()
    })
}

pub fn root_callback(title: &str) -> Option<u64> {
    HOST.with(|h| h.try_borrow().ok().and_then(|h| h.menus.iter().find(|m| m.path == [title]).and_then(|m| m.callback)))
}

pub fn draw_items(ui: &mut egui::Ui, path: &[String], clicked: &mut Option<(String, Value)>) {
    // Snapshot descriptors without retaining a RefCell borrow while egui recurses.
    let (items, children) = HOST.with(|h| match h.try_borrow() {
        Ok(h) => (
            h.items
                .iter()
                .filter(|i| i.path == path)
                .map(|i| (i.id, i.label.clone(), i.icon.clone(), i.bold, i.italic, i.color, i.enabled))
                .collect::<Vec<_>>(),
            h.menus
                .iter()
                .filter(|m| m.path.len() == path.len() + 1 && m.path.starts_with(path))
                .filter_map(|m| m.path.last().cloned())
                .collect::<Vec<_>>(),
        ),
        Err(_) => (vec![], vec![]),
    });
    for (id, label, icon, bold, italic, color, enabled) in items {
        let image = ui::item_image(id, ui.ctx());
        let text = if icon.is_empty() || image.is_some() { label } else { format!("{icon}  {label}") };
        let mut text = egui::RichText::new(text);
        if bold {
            text = text.strong();
        }
        if italic {
            text = text.italics();
        }
        if let Some((r, g, b)) = color {
            text = text.color(egui::Color32::from_rgb(r, g, b));
        }
        let button = match image {
            Some(image) => egui::Button::image_and_text(image, text).image_tint_follows_text_color(false),
            None => egui::Button::new(text),
        };
        if ui.add_enabled(enabled, button).clicked() {
            *clicked = Some((COMMAND.into(), json!({"id":id})));
            ui.close();
        }
    }
    for title in children {
        let mut child = path.to_vec();
        child.push(title.clone());
        let button = ui::menu_button(ui, &child, egui::RichText::new(title));
        egui::containers::menu::SubMenuButton::from_button(button.right_text(egui::containers::menu::SubMenuButton::arrow_atom(None)))
            .ui(ui, |ui| draw_items(ui, &child, clicked));
    }
}

pub fn entries() -> Vec<menus::MenuEntry> {
    HOST.with(|h| {
        h.try_borrow()
            .map(|h| {
                h.items
                    .iter()
                    .map(|i| menus::MenuEntry {
                        path: i.path.clone(),
                        shown_path: i.path.clone(),
                        label: i.label.clone(),
                        command: Some(COMMAND.into()),
                        params: json!({"id":i.id}),
                        enabled: i.enabled,
                        shortcut: String::new(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Add Python menu nodes to the framework tree. Existing submenu paths are matched by English names.
pub(crate) fn menu_nodes(path: &[String], nodes: &mut Vec<craft::menu::Node>) {
    let (items, children) = HOST.with(|h| {
        let h = h.borrow();
        (
            h.items.iter().filter(|i| i.path == path).map(|i| (i.id, i.label.clone())).collect::<Vec<_>>(),
            h.menus
                .iter()
                .filter(|m| m.path.len() == path.len() + 1 && m.path.starts_with(path))
                .filter_map(|m| m.path.last().cloned())
                .collect::<Vec<_>>(),
        )
    });
    for node in nodes.iter_mut() {
        if let craft::menu::Node::Submenu { label, children, .. } = node {
            let mut child = path.to_vec();
            child.push(label.clone());
            menu_nodes(&child, children);
        }
    }
    for label in children {
        if nodes.iter().any(|n| matches!(n, craft::menu::Node::Submenu { label: l, .. } if *l == label)) {
            continue;
        }
        let mut child = path.to_vec();
        child.push(label.clone());
        let mut nested = Vec::new();
        menu_nodes(&child, &mut nested);
        nodes.push(craft::menu::Node::submenu(label, nested));
    }
    let root_action = if path.len() == 1 { root_callback(&path[0]) } else { None };
    for (id, label) in items {
        let label = if root_action == Some(id) { format!("Open {}", path[0]) } else { label };
        nodes.push(menus::named(label, COMMAND, json!({"id":id})));
    }
}

pub(crate) fn menu_roots() -> Vec<(String, String)> {
    HOST.with(|h| h.borrow().menus.iter().filter(|m| m.path.len() == 1).map(|m| (m.path[0].clone(), m.before.clone())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_module_registers_callbacks_and_returns_detached_dictionaries() {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            h.active = true;
            h.paths = available_paths();
            h.document = json!({"layers":[{"id":42,"name":"AREA","children":[]}]});
        });
        Python::initialize();
        Python::attach(|py| {
            install(py).unwrap();
            let globals = PyDict::new(py);
            py.run(c"import vectorcraft as vc\nassert vc.find_menu('Help') is not None\nassert vc.find_menu('missing') is None\nmenu = vc.add_menu('Python test', before='Help')\ncalls = []\ndef callback():\n\tcalls.append(vc.get_object_tree())\n\treturn\nitem = menu.add_item('Tree', callback, bold=True, color=(1,2,3))\ntree = vc.get_object_tree()\ntree[0]['name'] = 'changed copy'\nassert vc.get_object_tree()[0]['name'] == 'AREA'\n", Some(&globals), None).unwrap();
            let id: u64 = globals.get_item("item").unwrap().unwrap().extract().unwrap();
            let callback = HOST.with(|h| h.borrow().items.iter().find(|i| i.id == id).unwrap().callback.clone_ref(py));
            callback.call0(py).unwrap();
            let calls = globals.get_item("calls").unwrap().unwrap();
            assert_eq!(calls.len().unwrap(), 1);
            assert_eq!(calls.get_item(0).unwrap().get_item(0).unwrap().get_item("name").unwrap().extract::<String>().unwrap(), "AREA");
            // The REPL imports the same live module and keeps variables between submissions.
            let ns = repl::new_namespace(py).unwrap();
            let push = ns.bind(py).get_item("_push").unwrap().unwrap();
            let submit = |source: &str| push.call1((source,)).unwrap().extract::<(String, bool)>().unwrap();
            assert_eq!(submit("vectorcraft is vc"), ("True\n".into(), false));
            assert_eq!(submit("value = 40"), (String::new(), false));
            assert_eq!(submit("value + 2"), ("42\n".into(), false));
            assert!(submit("def f():").1);
            assert!(submit("\treturn value").1);
            assert!(!submit("").1);
            assert_eq!(submit("f()"), ("40\n".into(), false));
            assert_eq!(submit("vc.get_object_tree()[0]['name']"), ("'AREA'\n".into(), false));
            assert!(submit("raise SystemExit(3)").0.contains("SystemExit"));
            assert_eq!(submit("value"), ("40\n".into(), false));
            // Do not retain a test writer or callbacks beyond this test's host.
            let sys = py.import("sys").unwrap();
            for stream in ["stdout", "stderr"] {
                let original = sys.getattr(stream).unwrap().getattr("original").unwrap();
                sys.setattr(stream, original).unwrap();
            }
        });
        HOST.with(|h| *h.borrow_mut() = Host::default());
    }

    #[test]
    fn startup_order_deduplicates_and_skips_empty_and_missing_paths() {
        let root = std::env::temp_dir().join(format!("vectorcraft-python-paths-{}", std::process::id()));
        let a = root.join("primary");
        let b = root.join("second with spaces");
        let c = root.join("extra");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(a.join("userSetup.py"), "# first").unwrap();
        std::fs::write(b.join("userSetup.py"), "# second").unwrap();
        std::fs::write(c.join("userSetup.py"), "# extra").unwrap();
        let extra = std::env::join_paths([b.clone(), a.clone(), PathBuf::new(), root.join("missing")]).unwrap();
        let (_, files) = startup_files(std::slice::from_ref(&a), Some(&extra)).unwrap();
        assert_eq!(files, vec![a.join("userSetup.py").canonicalize().unwrap(), b.join("userSetup.py").canonicalize().unwrap()]);
        let configured = format!(";{};;{};{};", b.display(), root.join("missing").display(), a.display());
        let primary = configured_scripts_dirs(std::ffi::OsStr::new(&configured));
        assert_eq!(primary, vec![b.clone(), root.join("missing"), a.clone()]);
        assert!(configured_scripts_dirs(std::ffi::OsStr::new(";;;")).is_empty());
        assert_eq!(configured_scripts_dirs(a.as_os_str()), vec![a.clone()]);
        let extra = std::env::join_paths([c.clone(), b.clone()]).unwrap();
        let (paths, files) = startup_files(&primary, Some(&extra)).unwrap();
        assert_eq!(paths, vec![b.canonicalize().unwrap(), a.canonicalize().unwrap(), c.canonicalize().unwrap(), b.canonicalize().unwrap()]);
        assert_eq!(
            files,
            vec![
                b.join("userSetup.py").canonicalize().unwrap(),
                a.join("userSetup.py").canonicalize().unwrap(),
                c.join("userSetup.py").canonicalize().unwrap()
            ]
        );
        std::fs::remove_file(c.join("userSetup.py")).unwrap();
        std::fs::remove_dir(c).unwrap();
        std::fs::remove_file(a.join("userSetup.py")).unwrap();
        std::fs::remove_file(b.join("userSetup.py")).unwrap();
        std::fs::remove_dir(a).unwrap();
        std::fs::remove_dir(b).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
