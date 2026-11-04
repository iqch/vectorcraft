#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::{Value, json};
use vectorcraft_doc::{NodeId, NodeKind};
use vectorcraft_engine::{Session, ViewInfo};
use vectorcraft_tools::{PointerEvent, PointerKind};
fn new() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":200,"height":100})).unwrap();
    s
}
fn id(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}
fn square(s: &mut Session, x: f64) -> NodeId {
    id(s.execute(
        "nurbs.create",
        &json!({"controls":[{"x":x,"y":0},{"x":x+100.0,"y":0},{"x":x+100.0,"y":100},{"x":x,"y":100}],"corners":[0,1,2,3],"periodic":true}),
    )
    .unwrap())
}
fn png() -> String {
    let mut bytes = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(8, 4, image::Rgba([255, 30, 50, 128])).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    vectorcraft_format::base64_encode(bytes.get_ref())
}
#[test]
fn whole_area_selection_leaves_isolation_and_drag_moves_the_base() {
    let mut s = new();
    let base = square(&mut s, 0.0);
    let area = id(s.execute("nurbs.areas.create", &json!({"base":base.0,"dividers":[]})).unwrap());
    s.execute("object.isolate", &json!({"id":area.0})).unwrap();
    s.execute("select.set", &json!({"ids":[base.0]})).unwrap();
    s.execute("select.set", &json!({"ids":[area.0]})).unwrap();
    assert_eq!(s.active().unwrap().isolation, None);
    let before = s.active().unwrap().doc.node(base).unwrap().geometric_bounds().unwrap();
    let view = ViewInfo { smart_guides: false, ..Default::default() };
    s.select_tool("selection", view).unwrap();
    for (kind, x, y) in [(PointerKind::Down, 40.0, 40.0), (PointerKind::Drag, 60.0, 55.0), (PointerKind::Up, 60.0, 55.0)] {
        s.pointer(&PointerEvent::new(kind, x, y), view).unwrap();
    }
    let after = s.active().unwrap().doc.node(base).unwrap().geometric_bounds().unwrap();
    assert!((after.x0 - before.x0 - 20.0).abs() < 1e-6 && (after.y0 - before.y0 - 15.0).abs() < 1e-6);
}
#[test]
fn deleting_region_removes_unused_sources_but_keeps_shared_curve() {
    let mut s = new();
    let outer = square(&mut s, 0.0);
    let inner = square(&mut s, 15.0);
    let other = square(&mut s, 25.0);
    let a = id(s.execute("nurbs.region.create", &json!({"outer":outer.0,"inner":inner.0})).unwrap());
    let b = id(s.execute("nurbs.region.create", &json!({"outer":outer.0,"inner":other.0})).unwrap());
    s.execute("edit.clear", &json!({"ids":[a.0]})).unwrap();
    assert!(s.active().unwrap().doc.node(a).is_none());
    assert!(s.active().unwrap().doc.node(inner).is_none());
    assert!(s.active().unwrap().doc.node(outer).is_some());
    assert!(s.active().unwrap().doc.node(b).is_some());
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.active().unwrap().doc.node(inner).is_some());
}
#[test]
fn deleting_area_preserves_source_used_by_another_region() {
    let mut s = new();
    let base = square(&mut s, 0.0);
    let inner = square(&mut s, 20.0);
    let region = id(s.execute("nurbs.region.create", &json!({"outer":base.0,"inner":inner.0})).unwrap());
    let area = id(s.execute("nurbs.areas.create", &json!({"base":base.0,"dividers":[]})).unwrap());
    s.execute("edit.clear", &json!({"ids":[area.0]})).unwrap();
    assert!(s.active().unwrap().doc.node(area).is_none());
    assert!(s.active().unwrap().doc.node(base).is_some());
    assert!(s.execute("nurbs.region.get", &json!({"id":region.0})).unwrap()["problem"].is_null());
}
#[test]
fn place_fit_width_and_clip_compose_and_clipped_raster_becomes_areas() {
    let mut s = new();
    let mask = id(s.execute("shape.ellipse", &json!({"x":20,"y":10,"width":80,"height":70})).unwrap());
    let placed = s.execute("file.place", &json!({"name":"pixel.png","dataBase64":png(),"link":false,"fit":true,"clip":true})).unwrap();
    let group = NodeId(placed["ids"][0].as_u64().unwrap());
    let children = s.active().unwrap().doc.node(group).unwrap().children().unwrap();
    assert_eq!(children[0].id, mask);
    assert!(s.active().unwrap().doc.node(group).unwrap().clips());
    let bounds = children[1].geometric_bounds().unwrap();
    assert!((bounds.width() - 80.0).abs() < 1e-6);
    assert!((bounds.height() - 40.0).abs() < 1e-6);
    assert_eq!(bounds.center(), vectorcraft_geom::Point::new(60.0, 45.0));
    let NodeKind::Image(image) = &children[1].kind else { panic!("raster") };
    let transform = image.xf;
    let area = id(s.execute("nurbs.areas.create", &json!({})).unwrap());
    assert!(s.active().unwrap().doc.node(group).is_none());
    let face = s.active().unwrap().doc.node(area).unwrap().extras().nurbs_areas.as_ref().unwrap().faces[0].id;
    let raster = &s.active().unwrap().doc.node(face).unwrap().children().unwrap()[1];
    assert!(matches!(&raster.kind,NodeKind::Image(image) if image.xf==transform));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.active().unwrap().doc.node(group).is_some());
}
#[test]
fn place_fit_without_selection_uses_page_width_and_centre() {
    let mut s = new();
    let result = s.execute("file.place", &json!({"name":"pixel.png","dataBase64":png(),"link":false,"fit":true,"clip":true})).unwrap();
    let raster = NodeId(result["ids"][0].as_u64().unwrap());
    let bounds = s.active().unwrap().doc.node(raster).unwrap().geometric_bounds().unwrap();
    assert_eq!(bounds.width(), 200.0);
    assert_eq!(bounds.height(), 100.0);
    assert_eq!(bounds.center(), vectorcraft_geom::Point::new(100.0, 50.0));
}
