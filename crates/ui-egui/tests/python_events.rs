#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// Exercise the exact observer independently of CPython/Qt and UI frame scheduling.
#[path = "../src/python/events.rs"]
mod events;

use events::Observer;
use serde_json::{Value, json};
use vectorcraft_engine::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap()
}

fn fixture() -> (Session, u64, u64) {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"width":100,"height":100}));
    let id = run(&mut s, "shape.rectangle", json!({"x":10,"y":10,"width":20,"height":30}))["id"].as_u64().unwrap();
    let uid = s.active().unwrap().uid;
    (s, uid, id)
}

#[test]
fn detects_real_geometry_without_notifying_parent_and_ignores_queries_and_selection() {
    let (mut s, uid, id) = fixture();
    let mut observer = Observer::default();
    observer.watch(&s, uid).unwrap();
    run(&mut s, "document.inspect", json!({}));
    run(&mut s, "select.none", json!({}));
    observer.observe(&s);
    assert!(observer.take()["events"].as_array().unwrap().is_empty());
    run(&mut s, "object.move", json!({"ids":[id],"dx":12,"dy":-3}));
    observer.observe(&s);
    let result = observer.take();
    let changes = result["events"][0]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["id"], id);
    assert!(changes[0]["fields"].as_array().unwrap().contains(&json!("geometry")));
    // A copied node with identical properties is not a change.
    run(&mut s, "object.setProps", json!({"ids":[id],"opacity":100}));
    observer.observe(&s);
    assert!(observer.take()["events"].as_array().unwrap().is_empty());
}

#[test]
fn preserves_undo_redo_delete_origins_and_document_close() {
    let (mut s, uid, id) = fixture();
    let mut observer = Observer::default();
    observer.watch(&s, uid).unwrap();
    observer.origin = vec![7, 9];
    run(&mut s, "object.setProps", json!({"ids":[id],"name":"AREA","opacity":50}));
    observer.observe(&s);
    observer.origin.clear();
    run(&mut s, "edit.undo", json!({}));
    observer.observe(&s);
    run(&mut s, "edit.redo", json!({}));
    observer.observe(&s);
    let result = observer.take();
    let events = result["events"].as_array().unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["origin"], json!([7, 9]));
    assert_eq!(events[1]["origin"], json!([]));
    assert_eq!(events[1]["changes"][0]["before"]["name"], "AREA");
    assert!(events[0]["sequence"].as_u64().unwrap() < events[2]["sequence"].as_u64().unwrap());
    run(&mut s, "edit.clear", json!({"ids":[id]}));
    observer.observe(&s);
    assert!(
        observer.take()["events"][0]["changes"].as_array().unwrap().iter().any(|c| c["id"] == id && c["type"] == "deleted" && c["after"].is_null())
    );
    run(&mut s, "file.close", json!({}));
    observer.observe(&s);
    assert_eq!(observer.take()["events"][0]["type"], "documentClosed");
    assert!(!observer.pending());
}

#[test]
fn second_subscription_keeps_pending_changes_and_overflow_requests_resync() {
    let (mut s, uid, id) = fixture();
    let mut observer = Observer::default();
    observer.watch(&s, uid).unwrap();
    for i in 0..140 {
        run(&mut s, "object.setProps", json!({"ids":[id],"name":format!("Object {i}")}));
        observer.observe(&s);
        observer.watch(&s, uid).unwrap();
    }
    let result = observer.take();
    assert_eq!(result["events"][0]["type"], "resync");
    assert!(result["pending"].as_bool().unwrap());
    while observer.pending() {
        observer.take();
    }
    run(&mut s, "object.move", json!({"ids":[id],"dx":1,"dy":0}));
    observer.observe(&s);
    observer.unwatch(uid);
    assert!(!observer.pending());
}

#[test]
fn creation_pixels_and_document_metadata_have_distinct_notifications() {
    use std::io::Cursor;
    let (mut s, uid, _) = fixture();
    let mut observer = Observer::default();
    observer.watch(&s, uid).unwrap();
    run(&mut s, "document.userMetadata", json!({"value":{"note":"not an object edit"}}));
    observer.observe(&s);
    assert!(observer.take()["events"].as_array().unwrap().is_empty());

    let png = |color| {
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba(color));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        vectorcraft_format::base64_encode(bytes.get_ref())
    };
    let placed = run(&mut s, "file.place", json!({"dataBase64":png([255,0,0,128]),"name":"original.png","link":false}));
    let id = placed["ids"][0].as_u64().unwrap();
    observer.observe(&s);
    assert!(observer.take()["events"][0]["changes"].as_array().unwrap().iter().any(|c| c["id"] == id && c["type"] == "created"));
    run(&mut s, "image.replaceBytes", json!({"id":id,"dataBase64":png([0,255,0,64])}));
    observer.observe(&s);
    let events = observer.take();
    let changes = events["events"][0]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["id"], id);
    assert!(changes[0]["fields"].as_array().unwrap().contains(&json!("pixels")));
    assert!(!changes[0].to_string().contains("dataBase64"));
}

#[test]
fn overflow_preserves_document_close_without_retaining_its_snapshot() {
    let (mut s, uid, _) = fixture();
    let mut observer = Observer::default();
    observer.watch(&s, uid).unwrap();
    run(&mut s, "file.close", json!({}));
    observer.observe(&s);
    run(&mut s, "file.new", json!({"width":100,"height":100}));
    let next_uid = s.active().unwrap().uid;
    assert_ne!(uid, next_uid);
    observer.watch(&s, next_uid).unwrap();
    let id = run(&mut s, "shape.rectangle", json!({"x":0,"y":0,"width":10,"height":10}))["id"].as_u64().unwrap();
    for index in 0..140 {
        run(&mut s, "object.setProps", json!({"ids":[id],"name":format!("Object {index}")}));
        observer.observe(&s);
    }
    let result = observer.take();
    assert_eq!(result["events"][0]["type"], "resync");
    assert_eq!(result["events"][1]["type"], "documentClosed");
    assert_eq!(result["events"][1]["documentId"], uid);
    observer.unwatch(next_uid);
    assert!(!observer.pending());
}
