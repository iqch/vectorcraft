use super::*;

fn app() -> (VectorcraftApp, egui::Context) {
    let mut app = VectorcraftApp::new(vectorcraft_engine::Session::new(), crate::Services::default());
    let ctx = egui::Context::default();
    let shared = Arc::new(Shared::default());
    shared.connected.store(true, Ordering::Release);
    shared.epoch.store(1, Ordering::Release);
    let mut remote = RemoteSession {
        shared,
        id: "test".into(),
        ready_file: PathBuf::new(),
        started: Instant::now(),
        last_capture: Instant::now(),
        capture: None,
        capture_meta: Value::Null,
        capture_epoch: 0,
        geometry: None,
        revision: 0,
        sequence: 0,
        ready: true,
        close_requested: false,
    };
    remote.update_geometry(&ctx);
    remote.ready = true;
    app.remote_session = Some(remote);
    (app, ctx)
}

fn call(app: &mut VectorcraftApp, ctx: &egui::Context, method: &str, mut params: Value) -> Value {
    params["_remoteEpoch"] = json!(1);
    let (req, _) = RemoteRequest::new(method, params);
    match super::handle(app, ctx, &req).unwrap_or_else(|| control::input::handle(app, ctx, &req.method, &req.params)) {
        Outcome::Done(v) => v,
        _ => panic!("unexpected capture"),
    }
}

#[test]
fn rejects_stale_coordinates_without_admitting_input_but_reset_is_unconditional() {
    let (mut app, ctx) = app();
    assert_eq!(call(&mut app, &ctx, "ui.mouse.move", json!({"x":10,"y":10,"surfaceRevision":0}))["ok"], false);
    assert_eq!(app.remote_input.inspect()["queuedEvents"], 0);
    assert_eq!(call(&mut app, &ctx, "ui.input.reset", json!({}))["ok"], true);
}

#[test]
fn disconnected_and_previous_epoch_requests_cannot_execute() {
    let (mut app, ctx) = app();
    let state = app.remote_session.as_ref().unwrap().shared.clone();
    state.epoch.store(2, Ordering::Release);
    assert_eq!(call(&mut app, &ctx, "session.close", json!({"policy":"discard"}))["ok"], false);
    assert_ne!(app.ui.status, "quit");
    state.epoch.store(1, Ordering::Release);
    state.connected.store(false, Ordering::Release);
    assert_eq!(call(&mut app, &ctx, "ui.input.inspect", json!({}))["ok"], false);
}

#[test]
fn resize_rejects_bad_sizes_and_invalidates_previous_surface() {
    let (mut app, ctx) = app();
    for p in [json!({}), json!({"width":-1,"height":500}), json!({"width":90000,"height":500}), json!({"width":"500","height":500})] {
        assert_eq!(call(&mut app, &ctx, "session.resize", p)["ok"], false);
    }
    let before = app.remote_session.as_ref().unwrap().revision;
    assert_eq!(call(&mut app, &ctx, "session.resize", json!({"width":900,"height":700}))["ok"], true);
    assert!(app.remote_session.as_ref().unwrap().revision > before);
    assert!(!app.remote_session.as_ref().unwrap().ready);
}

#[test]
fn close_requires_explicit_policy_and_refuses_dirty_documents() {
    let (mut app, ctx) = app();
    app.run("file.new", json!({"width":100,"height":100})).unwrap();
    app.run("shape.rectangle", json!({"x":10,"y":10,"width":20,"height":20})).unwrap();
    assert_eq!(call(&mut app, &ctx, "session.close", json!({}))["ok"], false);
    assert_eq!(call(&mut app, &ctx, "session.close", json!({"policy":"refuseDirty"}))["ok"], false);
    assert_eq!(call(&mut app, &ctx, "session.close", json!({"policy":"discard"}))["ok"], true);
    assert!(app.remote_session.as_ref().unwrap().close_requested);
}

#[test]
fn only_ui_contract_is_exposed_and_version_is_from_running_handler() {
    let (mut app, ctx) = app();
    assert_eq!(call(&mut app, &ctx, "engine.execute", json!({"command":"file.new"}))["ok"], false);
    assert_eq!(call(&mut app, &ctx, "session.hello", json!({}))["result"]["protocols"]["input"], 1);
    assert_eq!(call(&mut app, &ctx, "ui.input.inspect", json!({}))["result"]["version"], 1);
}

#[test]
fn root_capture_slot_delivers_once_and_drops_on_cancel() {
    let ctx = egui::Context::default();
    let (slot, callback) = CaptureSlot::new(&ctx);
    let image = Arc::new(egui::ColorImage::filled([4, 3], egui::Color32::WHITE));
    callback.complete(image.clone());
    assert!(Arc::ptr_eq(&slot.take().unwrap().unwrap(), &image));
    assert!(slot.take().is_none());
    let (slot, callback) = CaptureSlot::new(&ctx);
    let weak = Arc::downgrade(&slot);
    drop(slot);
    callback.complete(image);
    assert!(weak.upgrade().is_none());
}
