#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::{Value, json};
use vectorcraft_engine::Session;
use vectorcraft_geom::Point;
use vectorcraft_tools::distort::{PinSet, puppet_solver::Method};

fn fixture() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("shape.rectangle", &json!({"x":100,"y":100,"width":100,"height":100})).unwrap();
    s
}
fn pins(s: &mut Session) -> Value {
    s.execute("object.puppetWarp.pins", &json!({})).unwrap()
}

#[test]
fn method_change_recalculates_without_moving_pins_or_accumulating_deformation() {
    let mut s = fixture();
    let mut p = pins(&mut s);
    p["moved"][0][0] = json!(p["moved"][0][0].as_f64().unwrap() + 24.0);
    s.execute("object.puppetWarp", &p).unwrap();
    let id = s.active().unwrap().selection.objects[0];
    let basic = s.active().unwrap().doc.node(id).unwrap().clone();
    let rest = s.active().unwrap().doc.puppet.as_ref().unwrap().rest.clone();
    s.execute("object.puppetWarp.method", &json!({"method":"ARAP"})).unwrap();
    assert_ne!(s.active().unwrap().doc.node(id).unwrap(), &basic);
    assert_eq!(pins(&mut s)["moved"], p["moved"]);
    assert_eq!(pins(&mut s)["births"], p["births"]);
    assert_eq!(s.active().unwrap().doc.puppet.as_ref().unwrap().rest, rest);
    let current = s.active().unwrap().doc.clone();
    s.execute("object.puppetWarp.method", &json!({"method":"ARAP"})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&current, &s.active().unwrap().doc));
    s.execute("object.puppetWarp.method", &json!({"method":"Basic"})).unwrap();
    assert_eq!(s.active().unwrap().doc.node(id).unwrap(), &basic);
}

#[test]
fn reset_restores_exact_original_even_for_pins_created_on_deformed_art() {
    let mut s = fixture();
    let id = s.active().unwrap().selection.objects[0];
    let original = s.active().unwrap().doc.node(id).unwrap().clone();
    let mut p = pins(&mut s);
    p["moved"][0][0] = json!(p["moved"][0][0].as_f64().unwrap() + 25.0);
    s.execute("object.puppetWarp", &p).unwrap();
    let state = s.active().unwrap();
    let set = PinSet::of_method(&state.doc, &[id], 3.0, Method::Basic).unwrap();
    let rest = Point::new(143.0, 163.0);
    let birth = set.mesh.map(&set.deformed, rest);
    assert!(rest.distance(birth) > 0.1);
    p["pins"].as_array_mut().unwrap().push(json!([rest.x, rest.y]));
    p["moved"].as_array_mut().unwrap().push(json!([birth.x, birth.y]));
    p["births"].as_array_mut().unwrap().push(json!([birth.x, birth.y]));
    p["angles"].as_array_mut().unwrap().push(Value::Null);
    s.execute("object.puppetWarp", &p).unwrap();
    let last = p["pins"].as_array().unwrap().len() - 1;
    s.execute("object.puppetWarp.reset", &json!({"indices":[last]})).unwrap();
    let selected_reset = pins(&mut s);
    assert_eq!(selected_reset["moved"][last], p["pins"][last]);
    assert_eq!(selected_reset["moved"][0], p["moved"][0]);
    s.execute("object.puppetWarp.reset", &json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.node(id).unwrap(), &original);
    let reset = pins(&mut s);
    assert_eq!(reset["moved"], reset["pins"]);
    assert_eq!(reset["births"][last], p["births"][last], "Ctrl/Alt retain the creation location");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(pins(&mut s)["moved"], selected_reset["moved"]);
}
