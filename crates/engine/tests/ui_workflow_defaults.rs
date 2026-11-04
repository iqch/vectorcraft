#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_color::Color;
use vectorcraft_doc::{LiveShape, NodeId};
use vectorcraft_engine::{Session, ViewInfo};
use vectorcraft_tools::{Mods, PointerEvent, PointerKind};

#[test]
fn new_document_canvas_color_and_nurbs_creation_modifiers() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"colorMode":"rgb","canvasColor":"#234567"})).unwrap();
    assert_eq!(s.active().unwrap().doc.artboards[0].color, Color::from_hex("#234567"));
    let view = ViewInfo::default();
    s.select_tool("nurbsCreate", view).unwrap();
    let mut manually_open = false;
    for (x, y, ctrl) in [(10.0, 10.0, false), (100.0, 20.0, false), (80.0, 100.0, false), (20.0, 80.0, true), (0.0, 40.0, false)] {
        let mods = Mods { ctrl, cmd: ctrl, ..Default::default() };
        manually_open |= ctrl;
        s.pointer(&PointerEvent::new(PointerKind::Down, x, y).with_mods(mods), view).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, x, y).with_mods(mods), view).unwrap();
        let doc = s.active().unwrap();
        if let Some(id) = doc.selection.objects.first() {
            let LiveShape::Nurbs { curve, .. } = doc.doc.node(*id).unwrap().live_shape().unwrap() else {
                panic!("NURBS");
            };
            assert_eq!(curve.is_periodic(), curve.controls().len() > 2 && !manually_open);
        }
    }
}

#[test]
fn manual_nurbs_closure_survives_added_vertices_and_modifiers() {
    use vectorcraft_tools::ToolKey;
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let view = ViewInfo { smart_guides: false, ..Default::default() };
    s.select_tool("nurbsCreate", view).unwrap();
    let click = |s: &mut Session, x, y, ctrl| {
        let mods = Mods { ctrl, ..Default::default() };
        for kind in [PointerKind::Down, PointerKind::Up] {
            s.pointer(&PointerEvent::new(kind, x, y).with_mods(mods), view).unwrap();
        }
    };
    let closed = |s: &Session| {
        let st = s.active().unwrap();
        let LiveShape::Nurbs { curve, .. } = st.doc.node(st.selection.objects[0]).unwrap().live_shape().unwrap() else { panic!("NURBS") };
        curve.is_periodic()
    };
    for (x, y) in [(10.0, 10.0), (100.0, 20.0), (80.0, 100.0)] {
        click(&mut s, x, y, false);
    }
    assert!(closed(&s));
    s.tool_key(ToolKey::Letter('c'), Mods::default(), view).unwrap();
    click(&mut s, 20.0, 80.0, false);
    assert!(!closed(&s));
    s.tool_key(ToolKey::Letter('c'), Mods::default(), view).unwrap();
    click(&mut s, 0.0, 40.0, false);
    assert!(closed(&s));
    click(&mut s, -10.0, 20.0, true);
    click(&mut s, -20.0, 0.0, false);
    assert!(!closed(&s));
    s.select_tool("nurbs", view).unwrap();
    s.select_tool("nurbsCreate", view).unwrap();
    for (x, y) in [(200.0, 10.0), (300.0, 20.0), (280.0, 100.0)] {
        click(&mut s, x, y, false);
    }
    assert!(closed(&s), "manual choice belongs only to the previous curve");
}

#[test]
fn common_area_style_keeps_materials_and_propagates_strokes() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":200,"height":200})).unwrap();
    let base = s
        .execute(
            "nurbs.create",
            &json!({"controls":[{"x":0,"y":0},{"x":100,"y":0},{"x":100,"y":100},{"x":0,"y":100}],"corners":[0,1,2,3],"periodic":true}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let divider = s.execute("nurbs.create", &json!({"controls":[{"x":0,"y":50},{"x":100,"y":50}]})).unwrap()["id"].as_u64().unwrap();
    let owner = NodeId(s.execute("nurbs.areas.create", &json!({"base":base,"dividers":[divider]})).unwrap()["id"].as_u64().unwrap());
    let spec = s.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap().as_ref().clone();
    let face = spec.faces[0].id;
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"color":"#ff0000"})).unwrap();
    let materials = s.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap().materials.clone();
    s.execute("nurbs.areas.appearance", &json!({"id":owner.0,"regionColors":false,"color":"#00ff00","strokeColor":"#112233","strokeWidth":3.5}))
        .unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.node(face).unwrap().appearance.fill_paint().color(), Color::from_hex("#00ff00"));
    for id in [base] {
        let stroke = doc.node(NodeId(id)).unwrap().appearance.stroke().unwrap();
        assert_eq!(stroke.width, 3.5);
        assert_eq!(stroke.paint.color(), Color::from_hex("#112233"));
    }
    s.execute("nurbs.areas.appearance", &json!({"id":owner.0,"regionColors":true})).unwrap();
    assert_eq!(s.active().unwrap().doc.node(face).unwrap().appearance.fill_paint().color(), Color::from_hex("#ff0000"));
    assert_eq!(s.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap().materials, materials);
    let added = s.execute("nurbs.create", &json!({"controls":[{"x":50,"y":0},{"x":50,"y":100}]})).unwrap()["id"].as_u64().unwrap();
    s.execute("nurbs.areas.dividers", &json!({"id":owner.0,"add":[added]})).unwrap();
    assert!(s.active().unwrap().doc.node(NodeId(added)).unwrap().appearance.stroke_paint().is_none());
    s.execute("nurbs.areas.appearance", &json!({"id":owner.0,"name":"Partitions","visible":false})).unwrap();
    assert!(!s.active().unwrap().doc.node(owner).unwrap().visible);
    s.execute("nurbs.areas.appearance", &json!({"id":owner.0,"visible":true})).unwrap();
    let data = vectorcraft_format::save_file(&s.active().unwrap().doc);
    let loaded = vectorcraft_format::load(&data).unwrap();
    assert_eq!(loaded.node(owner).unwrap().name.as_deref(), Some("Partitions"));
    assert_eq!(loaded.node(owner).unwrap().extras().nurbs_areas, s.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas);
}
