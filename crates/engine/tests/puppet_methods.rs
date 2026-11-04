#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_engine::Session;
use vectorcraft_tools::distort::puppet_solver::Method;

#[test]
fn method_is_per_open_document_and_does_not_dirty_or_undo_artwork() {
    let mut session = Session::new();
    session.execute("file.new", &json!({})).unwrap();
    let first = session.active_index().unwrap();
    let dirty = session.active().unwrap().is_dirty();
    let doc = session.active().unwrap().doc.clone();
    session.execute("object.puppetWarp.method", &json!({"method":"PBD"})).unwrap();
    assert_eq!(session.active().unwrap().is_dirty(), dirty);
    assert!(std::sync::Arc::ptr_eq(&doc, &session.active().unwrap().doc));
    session.execute("shape.rectangle", &json!({"x":10,"y":10,"width":100,"height":60})).unwrap();
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(session.active().unwrap().puppet_method, Method::Pbd);
    session.execute("file.new", &json!({})).unwrap();
    let second = session.active_index().unwrap();
    assert_eq!(session.execute("object.puppetWarp.method", &json!({})).unwrap()["method"], "Basic");
    session.execute("object.puppetWarp.method", &json!({"method":"ARAP"})).unwrap();
    assert!(session.set_active(first));
    assert_eq!(session.execute("object.puppetWarp.method", &json!({})).unwrap()["method"], "PBD");
    assert!(session.set_active(second));
    assert_eq!(session.execute("object.puppetWarp.method", &json!({})).unwrap()["method"], "ARAP");
    assert!(session.execute("object.puppetWarp.method", &json!({"method":"unknown"})).is_err());
    assert_eq!(session.active().unwrap().puppet_method, Method::Arap);
}

#[test]
fn each_method_applies_warp_and_reports_selected_solver() {
    let mut session = Session::new();
    session.execute("file.new", &json!({})).unwrap();
    session.execute("shape.rectangle", &json!({"x":10,"y":10,"width":100,"height":60})).unwrap();
    let mut params = session.execute("object.puppetWarp.pins", &json!({})).unwrap();
    params["moved"][0][0] = json!(params["moved"][0][0].as_f64().unwrap() + 12.0);
    params.as_object_mut().unwrap().remove("method");
    let state = session.active().unwrap();
    let original = state.doc.node(state.selection.objects[0]).unwrap().clone();
    for method in Method::ALL {
        session.execute("object.puppetWarp.method", &json!({"method":method.name()})).unwrap();
        session.execute("object.puppetWarp", &params).unwrap();
        let state = session.active().unwrap();
        let result = state.doc.node(state.selection.objects[0]).unwrap().clone();
        assert_ne!(result, original, "{} must deform artwork", method.name());
        assert_eq!(session.execute("object.puppetWarp.pins", &json!({})).unwrap()["method"], method.name());
    }
}
