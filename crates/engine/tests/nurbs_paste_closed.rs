#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_doc::{LiveShape, NodeId, NodeKind};
use vectorcraft_engine::Session;
use vectorcraft_geom::{FillRule, Point, Shape};

#[test]
fn closed_pastes_are_bound_holes_with_overlapping_ranges_and_native_roundtrip() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":1200,"height":1200})).unwrap();
    let base = s
        .execute(
            "nurbs.create",
            &json!({"controls":[{"x":0,"y":0},{"x":1000,"y":0},{"x":1000,"y":1000},{"x":0,"y":1000}],"corners":[0,1,2,3],"periodic":true}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let mut ids = vec![base];
    for (y, periodic) in [(20, true), (60, false)] {
        ids.push(s.execute("nurbs.create", &json!({"controls":[{"x":200,"y":y},{"x":300,"y":y},{"x":300,"y":y+20},{"x":200,"y":y+20}],"corners":[0,1,2,3],"periodic":periodic,"closed":true})).unwrap()["id"].as_u64().unwrap());
    }
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    s.execute("nurbs.paste", &json!({})).unwrap();
    let node = s.active().unwrap().doc.node(NodeId(base)).unwrap();
    let NodeKind::Path { path, rule, live: Some(live), .. } = &node.kind else {
        panic!("native path");
    };
    assert_eq!(*rule, FillRule::EvenOdd);
    assert_eq!(path.subpaths.len(), 3);
    let inside = |point| path.to_bezpath().winding(point).abs() % 2 == 1;
    assert!(!inside(Point::new(250.0, 30.0)));
    assert!(!inside(Point::new(250.0, 70.0)));
    assert!(inside(Point::new(500.0, 500.0)));
    let LiveShape::Nurbs { curve, .. } = &**live else {
        panic!("NURBS");
    };
    let model = curve.clone();
    assert!(model.pastes().iter().all(|p| p.curve.is_periodic()));
    // Projection retains every original control, including formerly clamped ends.
    for paste in model.pastes() {
        let posed = model.materialize_paste(&paste.name).unwrap();
        for (a, b) in posed.controls().iter().zip(paste.curve.controls()) {
            assert!(a.position.distance(b.position) < 1e-4);
        }
    }
    let name = model.pastes()[0].name.clone();
    let (range, _) = model.paste_ranges(&name).unwrap();
    let shifted = [range[0] + 0.02, range[1] + 0.02];
    s.execute("nurbs.paste.update", &json!({"id":base,"name":name,"u_range":shifted,"scale":1.5})).unwrap();
    let info = s.execute("nurbs.get", &json!({"id":base})).unwrap();
    assert_eq!(info["pasted"][0]["closed"], true);
    let saved = vectorcraft_format::save_file(&s.active().unwrap().doc);
    let loaded = vectorcraft_format::load(&saved).unwrap();
    assert_eq!(loaded.node(NodeId(base)).unwrap().kind, s.active().unwrap().doc.node(NodeId(base)).unwrap().kind);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("nurbs.get", &json!({"id":base})).unwrap()["curve"], serde_json::to_value(&model).unwrap());
    let disabled = model.set_paste_enabled(&name, false).unwrap();
    assert_eq!(disabled.to_bezpath(0.01).unwrap().elements().iter().filter(|el| matches!(el, vectorcraft_geom::kurbo::PathEl::MoveTo(_))).count(), 2);
}
