//! SESSION.1 / FRAME.1: an opt-in, process-owned root UI session for a delivery server.
//! Native only. Browser authentication and process supervision belong to the delivery server.
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use crate::{
    VectorcraftApp,
    control::{self},
};
use craft::automation::Reply as Outcome;
use serde_json::{Value, json};
use std::sync::{atomic::AtomicU8, mpsc::Sender};

#[cfg(test)]
mod tests;
mod transport;
mod vp9;

pub type ControlResponse = Value;

pub struct RemoteRequest {
    pub method: String,
    pub params: Value,
    pub reply: Sender<ControlResponse>,
    state: Arc<AtomicU8>,
}

/// A request's state: waiting to run, taken by the app ([`RemoteRequest::claim`]), or given up
/// by its caller before that ([`Ticket::give_up`]). It leaves `QUEUED` once, one way or the other.
const QUEUED: u8 = 0;
const STARTED: u8 = 1;
const GIVEN_UP: u8 = 2;

/// The caller's side of a queued [`RemoteRequest`].
pub struct Ticket(Arc<AtomicU8>);

impl Ticket {
    /// Stop waiting for the request → `true` when it had not started, and so never runs: a caller
    /// told "timeout" can then retry without the edit being applied twice, or applied later when
    /// nobody expects it (#1725). `false`: the app is running it (or has); its outcome is unknown.
    pub fn give_up(&self) -> bool {
        self.0.compare_exchange(QUEUED, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }
}

impl RemoteRequest {
    pub fn new(method: impl Into<String>, params: Value) -> (Self, std::sync::mpsc::Receiver<ControlResponse>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (Self { method: method.into(), params, reply: tx, state: Arc::new(AtomicU8::new(QUEUED)) }, rx)
    }

    /// The caller's handle on this request, to give it up with.
    pub fn ticket(&self) -> Ticket {
        Ticket(self.state.clone())
    }

    /// Take the request to run it → `false` when its caller gave it up meanwhile (don't run it).
    pub fn claim(&self) -> bool {
        self.state.compare_exchange(QUEUED, STARTED, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }
}

const FRAME_BYTES: usize = 64 * 1024 * 1024;

/// Owns the result of one root viewport screenshot. The backend callback retains only a
/// Weak reference: timing out or dropping the session also drops its wake handle.
struct CaptureSlot {
    ctx: egui::Context,
    result: Mutex<Option<Result<Arc<egui::ColorImage>, &'static str>>>,
}

impl CaptureSlot {
    fn new(ctx: &egui::Context) -> (Arc<Self>, egui::ScreenshotCallback) {
        let slot = Arc::new(Self { ctx: ctx.clone(), result: Mutex::new(None) });
        let weak = Arc::downgrade(&slot);
        let callback = egui::ScreenshotCallback::new(move |image| {
            let Some(slot) = weak.upgrade() else { return };
            let result = if image.pixels.len().checked_mul(4).is_some_and(|n| n <= FRAME_BYTES)
                && image.size[0].checked_mul(image.size[1]) == Some(image.pixels.len())
            {
                Ok(image)
            } else {
                Err("Invalid or oversized screenshot")
            };
            *slot.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            slot.ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
        (slot, callback)
    }

    fn take(&self) -> Option<Result<Arc<egui::ColorImage>, &'static str>> {
        self.result.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}
const FRAME_INTERVAL: Duration = Duration::from_millis(67);
const DEFAULT_DOUBLE_CLICK_DELAY_MS: u32 = 500;

pub struct Config {
    pub session_id: String,
    pub token: String,
    pub ready_file: PathBuf,
}

impl Config {
    /// All three variables must be supplied together. The token is never written to discovery.
    pub fn from_env() -> Result<Option<Self>, String> {
        let names = ["VECTORCRAFT_REMOTE_SESSION", "VECTORCRAFT_REMOTE_TOKEN", "VECTORCRAFT_REMOTE_READY"];
        if names.iter().all(|n| std::env::var_os(n).is_none()) {
            return Ok(None);
        }
        let get = |n| std::env::var(n).map_err(|_| format!("Missing or non-Unicode {n}"));
        let session_id = get(names[0])?;
        let token = get(names[1])?;
        let ready_file = PathBuf::from(get(names[2])?);
        if session_id.is_empty() || session_id.len() > 128 || !session_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err("Remote session ID must contain 1..128 ASCII letters, digits, '-' or '_'".into());
        }
        if token.len() < 32 || token.len() > 256 || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("Remote token must contain 32..256 printable ASCII characters".into());
        }
        if !ready_file.is_absolute() {
            return Err("VECTORCRAFT_REMOTE_READY must be an absolute, new file path".into());
        }
        Ok(Some(Self { session_id, token, ready_file }))
    }
}

struct Frame {
    image: Arc<egui::ColorImage>,
    metadata: Value,
    epoch: u64,
    captured: Instant,
}

struct Shared {
    stop: AtomicBool,
    connected: AtomicBool,
    epoch: AtomicU64,
    reset: AtomicBool,
    streaming: AtomicBool,
    stream_epoch: AtomicU64,
    frame: Mutex<Option<Frame>>,
    error: Mutex<Option<String>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            stop: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            epoch: AtomicU64::new(0),
            reset: AtomicBool::new(false),
            streaming: AtomicBool::new(false),
            stream_epoch: AtomicU64::new(0),
            frame: Mutex::new(None),
            error: Mutex::new(None),
        }
    }
}

impl Shared {
    fn error(&self, message: impl ToString) {
        if let Ok(mut error) = self.error.lock() {
            *error = Some(message.to_string());
        }
    }
}

pub(crate) struct RemoteSession {
    shared: Arc<Shared>,
    id: String,
    ready_file: PathBuf,
    started: Instant,
    last_capture: Instant,
    capture: Option<Arc<CaptureSlot>>,
    capture_meta: Value,
    capture_epoch: u64,
    geometry: Option<(f32, f32, f32)>,
    revision: u64,
    sequence: u64,
    ready: bool,
    pub(crate) close_requested: bool,
}

impl Drop for RemoteSession {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.capture = None;
        // Discovery is not reused: the host must check PID/sessionId and remove stale files.
        if let Err(e) = std::fs::remove_file(&self.ready_file) {
            log::debug!("remote discovery cleanup: {e}");
        }
    }
}

impl VectorcraftApp {
    pub fn start_remote_session(&mut self, config: Config, ctx: &egui::Context) -> Result<(), String> {
        if self.channel.is_some() || self.remote_session.is_some() {
            return Err("A control endpoint is already installed".into());
        }
        let shared = Arc::new(Shared::default());
        let requests = transport::start(&config, shared.clone(), ctx.clone())?;
        self.remote_rx = Some(requests);
        self.services.control_start = None;
        self.services.native_menu = None;
        self.services.print = None;
        ctx.set_embed_viewports(true);
        // egui measures click intervals at UI delivery. A remote click can wait for
        // transport and for earlier button events to reach separate UI passes.
        ctx.options_mut(|options| options.input_options.max_double_click_delay = f64::from(DEFAULT_DOUBLE_CLICK_DELAY_MS) / 1000.0);
        self.remote_session = Some(RemoteSession {
            shared,
            id: config.session_id,
            ready_file: config.ready_file,
            started: Instant::now(),
            last_capture: Instant::now(),
            capture: None,
            capture_meta: Value::Null,
            capture_epoch: 0,
            geometry: None,
            revision: 0,
            sequence: 0,
            ready: false,
            close_requested: false,
        });
        ctx.request_repaint();
        Ok(())
    }

    pub(crate) fn remote_tick(&mut self, ctx: &egui::Context) {
        let Some(remote) = self.remote_session.as_mut() else { return };
        if remote.shared.reset.swap(false, Ordering::AcqRel) {
            self.remote_input.reset();
            ctx.request_repaint();
        }
        remote.update_geometry(ctx);
        if let Some(result) = remote.capture.as_ref().and_then(|s| s.take()) {
            remote.capture = None;
            match result {
                Ok(image) if remote.capture_meta["surfaceRevision"].as_u64() == Some(remote.revision) => {
                    let expected_w = remote.capture_meta["pixelWidth"].as_u64();
                    let expected_h = remote.capture_meta["pixelHeight"].as_u64();
                    if expected_w != Some(image.width() as u64) || expected_h != Some(image.height() as u64) {
                        return;
                    }
                    remote.ready = true;
                    if let Ok(mut error) = remote.shared.error.lock() {
                        *error = None;
                    }
                    if let Ok(mut latest) = remote.shared.frame.lock() {
                        *latest =
                            Some(Frame { image, metadata: remote.capture_meta.clone(), epoch: remote.capture_epoch, captured: remote.last_capture });
                    }
                }
                Ok(_) => {} // Resize raced readback. The next capture has current geometry.
                Err(e) => remote.shared.error(format!("Root capture failed: {e:?}")),
            }
        }
        if remote.capture.is_some() && remote.last_capture.elapsed() > Duration::from_secs(3) {
            remote.capture = None;
            remote.ready = false;
            remote.shared.error("Root capture timed out; a presented frame is required");
        }
        if remote.shared.streaming.load(Ordering::Acquire) {
            ctx.request_repaint_after(FRAME_INTERVAL);
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }
    }

    pub(crate) fn remote_capture(&mut self, ctx: &egui::Context) {
        let Some(remote) = self.remote_session.as_mut() else { return };
        if ctx.viewport_id() != egui::ViewportId::ROOT
            || remote.capture.is_some()
            || !remote.shared.streaming.load(Ordering::Acquire)
            || remote.last_capture.elapsed() < FRAME_INTERVAL
        {
            return;
        }
        remote.update_geometry(ctx);
        let Some((w, h, scale)) = remote.geometry else { return };
        if !w.is_finite() || !h.is_finite() || !scale.is_finite() || scale <= 0.0 || !(w * scale).is_finite() || !(h * scale).is_finite() {
            remote.shared.error("Invalid root surface geometry");
            return;
        }
        let pw = (w * scale).round() as usize;
        let ph = (h * scale).round() as usize;
        if !w.is_finite()
            || !h.is_finite()
            || !scale.is_finite()
            || scale <= 0.0
            || pw == 0
            || ph == 0
            || pw.checked_mul(ph).and_then(|n| n.checked_mul(4)).is_none_or(|n| n > FRAME_BYTES)
        {
            remote.shared.error("Root surface exceeds the 64 MiB capture budget");
            return;
        }
        remote.sequence = remote.sequence.saturating_add(1);
        remote.capture_epoch = remote.shared.stream_epoch.load(Ordering::Acquire);
        remote.capture_meta = json!({"sessionId":remote.id,"streamEpoch":remote.capture_epoch,"frameId":remote.sequence,
            "timestampUs":remote.started.elapsed().as_micros().min(u64::MAX as u128) as u64,
            "pixelWidth":pw,"pixelHeight":ph,"logicalWidth":w,"logicalHeight":h,"pixelsPerPoint":scale,
            "surfaceRevision":remote.revision,"codec":"png","window":"root",
            "cursor":ctx.output(|o| format!("{:?}",o.cursor_icon))});
        let (slot, callback) = CaptureSlot::new(ctx);
        remote.capture = Some(slot);
        remote.last_capture = Instant::now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
    }
}

impl RemoteSession {
    pub(crate) fn take_reset(&self) -> bool {
        self.shared.reset.swap(false, Ordering::AcqRel)
    }
    fn update_geometry(&mut self, ctx: &egui::Context) {
        let rect = ctx.input(|i| i.viewport().inner_rect).unwrap_or_else(|| ctx.content_rect());
        let geometry = (rect.width(), rect.height(), ctx.pixels_per_point());
        if self.geometry != Some(geometry) {
            self.geometry = Some(geometry);
            self.revision = self.revision.saturating_add(1);
            self.ready = false;
        }
    }
}

/// Returns None for allowed INPUT.1 requests, which continue through the existing handler.
pub(crate) fn handle(app: &mut VectorcraftApp, ctx: &egui::Context, req: &RemoteRequest) -> Option<Outcome> {
    let Some(remote) = app.remote_session.as_mut() else { return Some(control::err("No active remote session")) };
    remote.update_geometry(ctx);
    let p = &req.params;
    if p.get("window").is_some_and(|w| w.as_str() != Some("root")) {
        return Some(control::err("Only window root is available in remote sessions"));
    }
    let epoch = remote.shared.epoch.load(Ordering::Acquire);
    if !remote.shared.connected.load(Ordering::Acquire) || p["_remoteEpoch"].as_u64() != Some(epoch) {
        return Some(control::err("Stale or unauthenticated remote connection"));
    }
    let success = |value| Some(Outcome::Done(json!({"ok":true,"result":value})));
    match req.method.as_str() {
        "session.hello" | "session.inspect" | "session.heartbeat" => {
            let (w, h, scale) = remote.geometry.unwrap_or((0.0, 0.0, 1.0));
            let error = remote.shared.error.lock().ok().and_then(|e| e.clone());
            success(json!({"sessionId":remote.id,"pid":std::process::id(),"connectionEpoch":epoch,
                "protocols":{"session":1,"input":1,"frame":1},"buildVersion":env!("CARGO_PKG_VERSION"),
                "capabilities":{"registeredQtWidgets":cfg!(feature="python")},
                "ready":remote.ready,"window":"root","surfaceRevision":remote.revision,
                "logicalWidth":w,"logicalHeight":h,"pixelsPerPoint":scale,"heartbeatTimeoutMs":5000,
                "maxFps":15,"captureError":error,
                "doubleClickDelayMs":(app.remote_input.click_delay(ctx) * 1000.0).round() as u32}))
        }
        "session.setDoubleClickDelay" => {
            let Some(ms) = p["delayMs"].as_u64().filter(|ms| (1..=2000).contains(ms)) else {
                return Some(control::err("delayMs must be an integer from 1 to 2000"));
            };
            app.remote_input.set_click_delay(ctx, ms as f64 / 1000.0);
            success(json!({"doubleClickDelayMs":ms}))
        }
        "session.resize" => {
            let dims = p["width"].as_f64().zip(p["height"].as_f64());
            let Some((w, h)) = dims.filter(|(w, h)| w.is_finite() && h.is_finite() && (64.0..=4096.0).contains(w) && (64.0..=4096.0).contains(h))
            else {
                return Some(control::err("width and height must be finite logical sizes in 64..4096"));
            };
            // Invalidate the old coordinate space immediately, before the OS applies resize.
            remote.revision = remote.revision.saturating_add(1);
            remote.ready = false;
            app.remote_input.reset();
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w as f32, h as f32)));
            success(json!({"requested":true}))
        }
        "session.close" => {
            match p["policy"].as_str() {
                Some("refuseDirty") if crate::unsaved::any_dirty(app) => {
                    return Some(control::err("Unsaved documents; save them or explicitly use policy=discard"));
                }
                Some("refuseDirty" | "discard") => {}
                _ => return Some(control::err("Explicit close policy required: refuseDirty or discard")),
            }
            app.remote_input.reset();
            vectorcraft_engine::cmd::recovery::forget_all(&mut app.session);
            if let Some(remote) = &mut app.remote_session {
                remote.close_requested = true;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            success(json!({"closing":true}))
        }
        "ui.input.inspect" | "ui.input.reset" => None,
        "ui.input.focus" if p["focused"] == false => None,
        "ui.mouse.move"
        | "ui.mouse.button"
        | "ui.mouse.doubleClick"
        | "ui.key.event"
        | "ui.modifiers.set"
        | "ui.pointer.leave"
        | "ui.input.batch"
        | "ui.text"
        | "ui.wheel"
        | "ui.ime.event"
        | "ui.input.focus" => {
            if !remote.ready || p["surfaceRevision"].as_u64() != Some(remote.revision) {
                Some(control::err("Stale surfaceRevision or no current root frame; wait for a new frame"))
            } else {
                None
            }
        }
        _ => Some(control::err("Method not available in a remote UI session")),
    }
}

impl VectorcraftApp {
    pub(crate) fn drain_remote_requests(&mut self, ctx: &egui::Context) {
        for _ in 0..256 {
            let Some(req) = self.remote_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { break };
            if !req.claim() {
                continue;
            }
            let roots = self.automation_roots.clone();
            let reply = vectorcraft_engine::file_access::confine(roots.as_ref(), || {
                vectorcraft_engine::guard::catch_panic(|| {
                    handle(self, ctx, &req).unwrap_or_else(|| control::input::handle(self, ctx, &req.method, &req.params))
                })
            });
            let answer = match reply {
                Ok(Outcome::Done(value)) => value,
                Ok(_) => json!({"ok":false,"error":"Unsupported deferred remote reply"}),
                Err(e) => json!({"ok":false,"error":e}),
            };
            let _ = req.reply.send(answer);
        }
    }
}
