#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_doc::NodeId;
use vectorcraft_engine::Session;

#[test]
fn selected_curves_use_selection_order_and_undo_atomically() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":200,"height":200})).unwrap();
    // The base is created last, so paint order cannot accidentally pass this test.
    let a = s.execute("nurbs.create", &json!({"controls":[{"x":10,"y":0},{"x":15,"y":10},{"x":20,"y":0}]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("nurbs.create", &json!({"controls":[{"x":60,"y":0},{"x":70,"y":10},{"x":80,"y":0}]})).unwrap()["id"].as_u64().unwrap();
    let base = s.execute("nurbs.create", &json!({"controls":[{"x":0,"y":0},{"x":100,"y":0}]})).unwrap()["id"].as_u64().unwrap();
    s.execute("select.set", &json!({"ids":[base,b,a]})).unwrap();
    let result = s.execute("nurbs.paste", &json!({})).unwrap();
    assert_eq!(result["id"], base);
    let info = s.execute("nurbs.get", &json!({"id":base})).unwrap();
    assert_eq!(info["pasted"][0]["name"], format!("curve-{b}"));
    assert_eq!(info["pasted"][1]["name"], format!("curve-{a}"));
    assert!(s.active().unwrap().doc.node(NodeId(a)).is_none());
    assert_eq!(s.active().unwrap().selection.objects, vec![NodeId(base)]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.active().unwrap().doc.node(NodeId(a)).is_some());
    assert!(s.active().unwrap().doc.node(NodeId(b)).is_some());
}
