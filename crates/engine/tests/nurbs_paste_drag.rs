#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_engine::{Session, ViewInfo};
use vectorcraft_geom::{
    Point,
    nurbs::{ControlPoint, NurbsPath, PasteMode},
};
use vectorcraft_tools::{PointerEvent, PointerKind};

#[test]
fn pasted_canvas_drag_crosses_occupied_interval_and_resumes() {
    let line = |a, b, height| {
        NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(a, 0.0), 1.0),
            ControlPoint::new(Point::new((a + b) * 0.5, height), 1.0),
            ControlPoint::new(Point::new(b, 0.0), 1.0),
        ])
        .unwrap()
    };
    let root = line(0.0, 100.0, 0.0)
        .paste_curve(line(10.0, 20.0, 20.0), "Moving".into(), PasteMode::Normalized, 1.0)
        .unwrap()
        .paste_curve(line(40.0, 60.0, 90.0), "Blocker".into(), PasteMode::Normalized, 1.0)
        .unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":200,"height":200})).unwrap();
    let id = s.execute("nurbs.create", &json!({"curve":root})).unwrap()["id"].as_u64().unwrap();
    let view = ViewInfo { smart_guides: false, ..Default::default() };
    s.select_tool("nurbs", view).unwrap();
    let uid = s.active().unwrap().uid;
    s.set_tool_option("pastedDocument", &json!(uid));
    s.set_tool_option("pastedTarget", &json!(id));
    s.set_tool_option("pastedPath", &json!(["Moving"]));
    s.set_tool_option("pastedMode", &json!(true));
    let start = root.materialize_paste("Moving").unwrap().evaluate(0.5).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Down, start.x, start.y), view).unwrap();
    for (delta, expected) in [(10.0, 0.2), (30.0, 0.2), (60.0, 0.7), (65.0, 0.75)] {
        s.pointer(&PointerEvent::new(PointerKind::Drag, start.x + delta, start.y), view).unwrap();
        let info = s.execute("nurbs.get", &json!({"id":id})).unwrap();
        let a = info["pasted"][0]["u_range"][0].as_f64().unwrap();
        let b = info["pasted"][0]["u_range"][1].as_f64().unwrap();
        assert!((a - expected).abs() < 1e-5 && (b - a - 0.1).abs() < 1e-5, "{a}..{b}");
    }
    s.pointer(&PointerEvent::new(PointerKind::Up, start.x + 65.0, start.y), view).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("nurbs.get", &json!({"id":id})).unwrap()["curve"], serde_json::to_value(root).unwrap());
}
