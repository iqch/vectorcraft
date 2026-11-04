#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_doc::{LiveShape, NodeId, NodeKind};
use vectorcraft_engine::{Session, ViewInfo};
use vectorcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};

#[test]
fn vertex_alt_drag_changes_weight_and_c_keeps_creation_active() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let view = ViewInfo { smart_guides: false, ..Default::default() };
    s.select_tool("nurbsCreate", view).unwrap();
    for (x, y) in [(20.0, 20.0), (100.0, 20.0), (100.0, 100.0)] {
        s.pointer(&PointerEvent::new(PointerKind::Down, x, y), view).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Up, x, y), view).unwrap();
    }
    s.tool_key(ToolKey::Letter('c'), Mods::default(), view).unwrap();
    assert_eq!(s.tool_id(), "nurbsCreate");
    s.pointer(&PointerEvent::new(PointerKind::Down, 20.0, 100.0), view).unwrap();
    let id = s.active().unwrap().selection.objects[0];
    s.select_tool("nurbs", view).unwrap();
    let before = s.execute("nurbs.get", &json!({"id":id.0})).unwrap();
    let alt = Mods { alt: true, ..Default::default() };
    for (kind, x, y) in [(PointerKind::Down, 100.0, 20.0), (PointerKind::Drag, 100.0, 0.0), (PointerKind::Up, 100.0, 0.0)] {
        s.pointer(&PointerEvent::new(kind, x, y).with_mods(alt), view).unwrap();
    }
    let after = s.execute("nurbs.get", &json!({"id":id.0})).unwrap();
    assert_eq!(before["transform"], after["transform"]);
    let curve: vectorcraft_geom::nurbs::NurbsPath = serde_json::from_value(after["curve"].clone()).unwrap();
    assert!(curve.controls()[1].weight > 1.0);
}

#[test]
fn hidden_dividers_transparency_and_retained_rasters_survive_replacement() {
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
    let divider = NodeId(s.execute("nurbs.create", &json!({"controls":[{"x":-20,"y":50},{"x":120,"y":50}]})).unwrap()["id"].as_u64().unwrap());
    let owner = s.execute("nurbs.areas.create", &json!({"base":base,"dividers":[divider.0]})).unwrap()["id"].as_u64().unwrap();
    let face = s.active().unwrap().doc.node(NodeId(owner)).unwrap().extras().nurbs_areas.as_ref().unwrap().faces[0].id;
    let node = s.active().unwrap().doc.node(divider).unwrap();
    assert!(node.path_data().unwrap().is_empty());
    assert!(matches!(node.live_shape(), Some(LiveShape::Nurbs { .. })));
    s.execute("nurbs.areas.appearance", &json!({"id":owner,"opacity":45})).unwrap();
    s.execute("nurbs.areas.appearance", &json!({"id":owner,"area":face.0,"opacity":60,"blend":"Multiply"})).unwrap();
    let mut bytes = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 80, 20, 255])).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    s.execute("nurbs.areas.fill", &json!({"id":owner,"area":face.0,"dataBase64":vectorcraft_format::base64_encode(bytes.get_ref())})).unwrap();
    let mut resource = None;
    s.active().unwrap().doc.walk(|n| {
        if n.name.as_deref().is_some_and(|s| s.starts_with("Fill raster: ")) {
            resource = Some(n.id)
        }
    });
    let resource = resource.unwrap();
    s.execute("nurbs.areas.fill", &json!({"id":owner,"area":face.0,"color":"#00ff00"})).unwrap();
    assert!(matches!(s.active().unwrap().doc.node(resource).unwrap().kind, NodeKind::Image(_)));
    s.execute("nurbs.areas.fill", &json!({"id":owner,"area":face.0,"image":resource.0})).unwrap();
    assert_eq!(
        s.active()
            .unwrap()
            .doc
            .node(NodeId(owner))
            .unwrap()
            .extras()
            .nurbs_areas
            .as_ref()
            .unwrap()
            .faces
            .iter()
            .find(|f| f.id == face)
            .unwrap()
            .fill_opacity,
        0.6
    );
    let saved = vectorcraft_format::save_file(&s.active().unwrap().doc);
    let loaded = vectorcraft_format::load(&saved).unwrap();
    assert!(loaded.node(resource).is_some());
    s.execute("nurbs.areas.dividers", &json!({"id":owner,"remove":[divider.0]})).unwrap();
    assert!(!s.active().unwrap().doc.node(divider).unwrap().path_data().unwrap().is_empty());
}
