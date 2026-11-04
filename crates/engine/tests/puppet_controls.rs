#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::{Value, json};
use vectorcraft_engine::{Session, ViewInfo};
use vectorcraft_geom::Point;
use vectorcraft_tools::{Mods, PointerEvent, PointerKind};

fn fixture() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("shape.rectangle", &json!({"x":100,"y":100,"width":100,"height":100})).unwrap();
    s.execute("object.puppetWarp.method", &json!({"method":"ARAP"})).unwrap();
    s
}

fn pins(s: &mut Session) -> Value {
    s.execute("object.puppetWarp.pins", &json!({})).unwrap()
}

#[test]
fn reset_subset_and_all_preserves_births_and_supports_undo() {
    let mut s = fixture();
    let mut p = pins(&mut s);
    p["moved"][0][0] = json!(p["moved"][0][0].as_f64().unwrap() + 12.0);
    p["moved"][1][1] = json!(p["moved"][1][1].as_f64().unwrap() + 9.0);
    p["angles"][0] = json!(15.0);
    s.execute("object.puppetWarp", &p).unwrap();
    s.execute("object.puppetWarp.reset", &json!({"indices":[0]})).unwrap();
    let reset = pins(&mut s);
    assert_eq!(reset["moved"][0], p["births"][0]);
    assert_eq!(reset["angles"][0], Value::Null);
    assert_eq!(reset["moved"][1], p["moved"][1]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(pins(&mut s)["moved"], p["moved"]);
    s.execute("object.puppetWarp.reset", &json!({"indices":[]})).unwrap();
    let all = pins(&mut s);
    assert_eq!(all["moved"], p["births"]);
    assert_eq!(all["births"], p["births"]);
    assert!(s.execute("object.puppetWarp.reset", &json!({"indices":[999]})).is_err());
}

#[test]
fn mesh_resolution_roundtrips_and_undo_restores_previous_mesh() {
    let mut s = fixture();
    let mut p = pins(&mut s);
    s.execute("object.puppetWarp", &p).unwrap();
    let before = s.active().unwrap().doc.clone();
    p["resolution"] = json!(32);
    s.execute("object.puppetWarp", &p).unwrap();
    assert_eq!(pins(&mut s)["resolution"], 32);
    assert_eq!(pins(&mut s)["births"], p["births"]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.puppet, before.puppet);
    assert_eq!(pins(&mut s)["resolution"], 20);
    assert!(s.execute("object.puppetWarp.pins", &json!({"resolution":49})).is_err());
}

#[test]
fn ctrl_is_owned_by_puppet_and_alt_preview_cancels_without_an_undo_edit() {
    let mut s = fixture();
    let mut p = pins(&mut s);
    p["moved"][0][0] = json!(p["moved"][0][0].as_f64().unwrap() + 12.0);
    s.execute("object.puppetWarp", &p).unwrap();
    s.select_tool("puppetWarp", ViewInfo::default()).unwrap();
    let at = Point::new(p["moved"][0][0].as_f64().unwrap(), p["moved"][0][1].as_f64().unwrap());
    let before = s.active().unwrap().doc.clone();
    s.pointer(&PointerEvent::new(PointerKind::Down, at.x, at.y).with_mods(Mods { alt: true, ..Default::default() }), ViewInfo::default()).unwrap();
    let peek = s.active().unwrap().doc.puppet.as_ref().unwrap().pins[0];
    assert_eq!(peek.at, peek.birth);
    s.pointer(&PointerEvent::new(PointerKind::Up, at.x, at.y), ViewInfo::default()).unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    let ctrl = Mods { ctrl: true, cmd: true, ..Default::default() };
    s.pointer(&PointerEvent::new(PointerKind::Down, at.x, at.y).with_mods(ctrl), ViewInfo::default()).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, at.x, at.y).with_mods(ctrl), ViewInfo::default()).unwrap();
    assert_eq!(s.tool_id(), "puppetWarp");
    assert_eq!(pins(&mut s)["moved"][0], p["births"][0]);
}
