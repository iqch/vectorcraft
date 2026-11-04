#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_doc::{LiveShape, NodeId, NodeKind};
use vectorcraft_engine::{Session, ViewInfo};
use vectorcraft_geom::{Affine, Point};
use vectorcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};

fn placement(s: &Session, id: NodeId) -> Affine {
    let LiveShape::Nurbs { xf, .. } = s.active().unwrap().doc.node(id).unwrap().live_shape().unwrap() else {
        panic!("NURBS");
    };
    *xf
}

#[test]
fn double_click_selects_and_alt_rotation_waits_for_fifteen_pixels() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":300,"height":300})).unwrap();
    let id = NodeId(s.execute("nurbs.create", &json!({"controls":[{"x":20,"y":20},{"x":120,"y":20}]})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids":[]})).unwrap();
    let view = ViewInfo { zoom: 2.0, smart_guides: false, ..Default::default() };
    s.select_tool("nurbs", view).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::DoubleClick, 70.0, 20.0), view).unwrap();
    assert_eq!(s.active().unwrap().selection.objects, vec![id]);
    for (kind, x, y) in [(PointerKind::Down, 70.0, 50.0), (PointerKind::Drag, 80.0, 55.0), (PointerKind::Up, 80.0, 55.0)] {
        s.pointer(&PointerEvent::new(kind, x, y), view).unwrap();
    }
    let translated = placement(&s, id);
    assert_eq!(translated, Affine::translate((10.0, 5.0)));
    let alt = Mods { alt: true, ..Default::default() };
    let pivot = Point::new(40.0, 40.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, pivot.x, pivot.y).with_mods(alt), view).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 47.0, 40.0).with_mods(alt), view).unwrap();
    assert_eq!(placement(&s, id), translated);
    s.pointer(&PointerEvent::new(PointerKind::Drag, 47.5, 40.0).with_mods(alt), view).unwrap();
    assert_eq!(placement(&s, id), translated, "reference direction must not rotate the curve");
    s.pointer(&PointerEvent::new(PointerKind::Drag, 40.0, 50.0).with_mods(alt), view).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, 40.0, 50.0).with_mods(alt), view).unwrap();
    let expected =
        Affine::translate(pivot.to_vec2()) * Affine::rotate(std::f64::consts::FRAC_PI_2) * Affine::translate(-pivot.to_vec2()) * translated;
    for p in [Point::ZERO, Point::new(20.0, 20.0)] {
        assert!((placement(&s, id) * p).distance(expected * p) < 1e-8);
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(placement(&s, id), translated);
    s.pointer(&PointerEvent::new(PointerKind::Down, 70.0, 50.0), view).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 80.0, 70.0), view).unwrap();
    s.tool_key(ToolKey::Escape, Mods::default(), view).unwrap();
    assert_eq!(placement(&s, id), translated);
}

#[test]
fn area_base_stroke_is_outside_divider_clip_and_legacy_layout_migrates() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":200,"height":200})).unwrap();
    let base = NodeId(
        s.execute(
            "nurbs.create",
            &json!({"controls":[{"x":20,"y":20},{"x":120,"y":20},{"x":120,"y":120},{"x":20,"y":120}],"corners":[0,1,2,3],"periodic":true}),
        )
        .unwrap()["id"]
            .as_u64()
            .unwrap(),
    );
    let divider = NodeId(s.execute("nurbs.create", &json!({"controls":[{"x":0,"y":70},{"x":150,"y":70}]})).unwrap()["id"].as_u64().unwrap());
    let owner = NodeId(s.execute("nurbs.areas.create", &json!({"base":base.0,"dividers":[divider.0]})).unwrap()["id"].as_u64().unwrap());
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.parent_of(base), Some(owner));
    let group = doc.parent_of(divider).unwrap();
    assert!(matches!(doc.node(group).unwrap().kind, NodeKind::Group { clip: true, .. }));
    s.edit("Legacy layout", |doc, _| {
        let node = doc.remove(base)?;
        doc.insert(Some(group), usize::MAX, (*node).clone())?;
        Ok(())
    })
    .unwrap();
    assert_eq!(s.active().unwrap().doc.parent_of(base), Some(owner));
}
