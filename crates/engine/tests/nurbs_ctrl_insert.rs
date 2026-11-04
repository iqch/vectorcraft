#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;
use vectorcraft_doc::{LiveShape, NodeId};
use vectorcraft_engine::{Session, ViewInfo};
use vectorcraft_geom::{Affine, nurbs::NurbsPath};
use vectorcraft_tools::{Mods, PointerEvent, PointerKind};

fn source(session: &Session, id: NodeId) -> (NurbsPath, Affine) {
    let LiveShape::Nurbs { curve, xf, .. } = session.active().unwrap().doc.node(id).unwrap().live_shape().unwrap() else {
        panic!("the editable NURBS was expanded");
    };
    (curve.clone(), *xf)
}

#[test]
fn ctrl_click_refines_nurbs_instead_of_borrowing_selection_tool() {
    for selection_tool in ["selection", "directSelection"] {
        let mut session = Session::new();
        session.execute("file.new", &json!({"width":300,"height":200})).unwrap();
        let id = NodeId(
            session
                .execute(
                    "nurbs.create",
                    &json!({"controls":[
                        {"x":20,"y":30},{"x":50,"y":110},{"x":90,"y":10},{"x":140,"y":90},{"x":190,"y":40}
                    ]}),
                )
                .unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        let view = ViewInfo { smart_guides: false, ..Default::default() };
        session.select_tool(selection_tool, view).unwrap();
        session.select_tool("nurbs", view).unwrap();
        let (before, placement) = source(&session, id);
        let point = placement * before.evaluate(0.37).unwrap();
        // Windows maps Ctrl into both the physical ctrl flag and platform command flag.
        let modifiers = Mods { ctrl: true, cmd: true, ..Default::default() };
        session.pointer(&PointerEvent::new(PointerKind::Down, point.x, point.y).with_mods(modifiers), view).unwrap();
        assert_eq!(session.tool_id(), "nurbs", "last selection tool: {selection_tool}");
        let (inserted, after_placement) = source(&session, id);
        assert_eq!(inserted.controls().len(), before.controls().len() + 1);
        assert_eq!(after_placement, placement);
        // Slight mouse movement after the insertion must not start moving the object.
        for kind in [PointerKind::Drag, PointerKind::Up] {
            session.pointer(&PointerEvent::new(kind, point.x + 12.0, point.y + 9.0).with_mods(modifiers), view).unwrap();
        }
        let (after, after_placement) = source(&session, id);
        assert_eq!(after, inserted);
        assert_eq!(after_placement, placement);
        for sample in 0..=32 {
            let u = f64::from(sample) / 32.0;
            assert!(before.evaluate(u).unwrap().distance(after.evaluate(u).unwrap()) < 1e-7);
        }
        session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(source(&session, id).0, before);
    }
}

#[test]
fn editing_debris_base_keeps_nurbs_selection_and_drag() {
    let mut session = Session::new();
    session.execute("file.new", &json!({"width":300,"height":200})).unwrap();
    let base = NodeId(
        session
            .execute(
                "nurbs.create",
                &json!({"controls":[{"x":20,"y":30},{"x":80,"y":120},{"x":180,"y":40}]}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap(),
    );
    let source_id = NodeId(session.execute("shape.rectangle", &json!({"x":60,"y":60,"width":20,"height":12})).unwrap()["id"].as_u64().unwrap());
    session.execute("nurbs.debris.create", &json!({"base":base.0,"source":source_id.0})).unwrap();
    session.execute("nurbs.debris.source", &json!({"id":session.active().unwrap().selection.objects[0].0})).unwrap();
    let view = ViewInfo { smart_guides: false, ..Default::default() };
    session.select_tool("nurbs", view).unwrap();
    let (before, placement) = source(&session, base);
    let control = placement * before.controls()[1].position;
    session.pointer(&PointerEvent::new(PointerKind::Down, control.x, control.y), view).unwrap();
    session.pointer(&PointerEvent::new(PointerKind::Drag, control.x + 15.0, control.y - 10.0), view).unwrap();
    assert_eq!(session.active().unwrap().selection.objects, vec![base]);
    assert_eq!(session.tool_id(), "nurbs");
    assert_ne!(source(&session, base).0, before);
    session.pointer(&PointerEvent::new(PointerKind::Up, control.x + 15.0, control.y - 10.0), view).unwrap();
}
