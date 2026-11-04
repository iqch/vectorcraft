#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::{Value, json};
use vectorcraft_doc::{LiveShape, NodeId, NodeKind, nurbs_areas::Material};
use vectorcraft_engine::Session;
use vectorcraft_geom::Affine;

fn new_session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}
fn id(value: Value) -> NodeId {
    NodeId(value["id"].as_u64().unwrap())
}
fn line(s: &mut Session, y: f64) -> NodeId {
    id(s.execute("nurbs.create", &json!({"controls":[{"x":-20,"y":y},{"x":200,"y":y}]})).unwrap())
}
fn placed(s: &mut Session, color: [u8; 4]) -> NodeId {
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(8, 4, image::Rgba(color)).write_to(&mut png, image::ImageFormat::Png).unwrap();
    NodeId(s.execute("file.place",&json!({"name":"raster.png","link":false,"dataBase64":vectorcraft_format::base64_encode(png.get_ref())})).unwrap()["ids"][0].as_u64().unwrap())
}
fn faces(s: &Session, owner: NodeId) -> Vec<vectorcraft_doc::nurbs_areas::Area> {
    s.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap().faces.clone()
}
fn raster_xf(s: &Session, face: NodeId) -> Affine {
    let image = &s.active().unwrap().doc.node(face).unwrap().children().unwrap()[1];
    let NodeKind::Image(image) = &image.kind else { panic!("raster") };
    image.xf
}

#[test]
fn first_selected_rectangle_or_ellipse_converts_atomically() {
    for command in ["shape.rectangle", "shape.ellipse"] {
        let mut s = new_session();
        let base = id(s.execute(command, &json!({"x":0,"y":0,"width":100,"height":100})).unwrap());
        let original = s.active().unwrap().doc.node(base).unwrap().clone();
        let divider = line(&mut s, 50.0);
        s.execute("select.set", &json!({"ids":[base.0,divider.0]})).unwrap();
        let owner = id(s.execute("nurbs.areas.create", &json!({})).unwrap());
        assert!(matches!(s.active().unwrap().doc.node(base).unwrap().live_shape(),Some(LiveShape::Nurbs{curve,..}) if curve.is_periodic()));
        assert_eq!(faces(&s, owner).len(), 2);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.node(base).unwrap(), &original);
    }
}

#[test]
fn transformed_raster_base_keeps_placement_in_every_part() {
    let mut s = new_session();
    let base = placed(&mut s, [220, 90, 30, 128]);
    s.execute("object.transform", &json!({"ids":[base.0],"matrix":[0,2,-3,0,150,20]})).unwrap();
    let NodeKind::Image(image) = &s.active().unwrap().doc.node(base).unwrap().kind else { panic!("image") };
    let expected = image.xf;
    let divider = line(&mut s, 28.0);
    let owner = id(s.execute("nurbs.areas.create", &json!({"base":base.0,"dividers":[divider.0]})).unwrap());
    let areas = faces(&s, owner);
    assert_eq!(areas.len(), 2);
    for face in areas {
        assert_eq!(raster_xf(&s, face.id), expected);
    }
}

#[test]
fn raster_history_and_pixel_placement_survive_reassignment_and_split() {
    let mut s = new_session();
    let base = id(s.execute("shape.rectangle", &json!({"x":0,"y":0,"width":100,"height":100})).unwrap());
    let owner = id(s.execute("nurbs.areas.create", &json!({"base":base.0,"dividers":[]})).unwrap());
    let face = faces(&s, owner)[0].id;
    let a = placed(&mut s, [255, 0, 0, 255]);
    let b = placed(&mut s, [0, 255, 0, 255]);
    let xf_a = [2.0, 0.0, 0.0, 3.0, 10.0, 20.0];
    let xf_b = [0.5, 0.0, 0.0, 0.5, -20.0, 15.0];
    for (image, matrix) in [(a, xf_a), (b, xf_b)] {
        s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"image":image.0})).unwrap();
        s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"imageTransform":matrix})).unwrap();
    }
    let expected_b = raster_xf(&s, face);
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"image":a.0})).unwrap();
    let original = faces(&s, owner)[0].clone();
    let mat = vectorcraft_engine::cmd::nurbs_areas::material(&s.active().unwrap().doc, original.material).unwrap();
    assert!(matches!(mat,Material::Raster{image,..} if image.xf==Affine::new(xf_a)));
    let expected_a = raster_xf(&s, face);
    let divider = line(&mut s, 50.0);
    s.execute("nurbs.areas.dividers", &json!({"id":owner.0,"add":[divider.0]})).unwrap();
    let parts = faces(&s, owner);
    assert_eq!(parts.len(), 2);
    for part in &parts {
        assert_eq!(part.rasters, original.rasters);
        assert_eq!(raster_xf(&s, part.id), expected_a);
    }
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":parts[1].id.0,"image":b.0})).unwrap();
    assert_eq!(raster_xf(&s, parts[1].id), expected_b);
    assert_eq!(raster_xf(&s, parts[0].id), expected_a);
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":parts[1].id.0,"removeRaster":true})).unwrap();
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":parts[1].id.0,"image":a.0})).unwrap();
    assert_eq!(raster_xf(&s, parts[1].id), expected_a);
    let pixels = s.active().unwrap().doc.node(parts[1].id).unwrap().children().unwrap()[1].id;
    let mut processed = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(8, 4, image::Rgba([30, 40, 50, 128])).write_to(&mut processed, image::ImageFormat::Png).unwrap();
    s.execute("image.replaceBytes", &json!({"id":pixels.0,"dataBase64":vectorcraft_format::base64_encode(processed.get_ref())})).unwrap();
    assert_eq!(raster_xf(&s, parts[1].id), expected_a);
    let saved = vectorcraft_format::save_file(&s.active().unwrap().doc);
    let loaded = vectorcraft_format::load(&saved).unwrap();
    assert_eq!(loaded.node(owner).unwrap().extras().nurbs_areas, s.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas);
}

#[test]
fn area_color_previews_update_before_commit() {
    let mut s = new_session();
    let base = id(s.execute("shape.rectangle", &json!({"x":0,"y":0,"width":100,"height":100})).unwrap());
    let owner = id(s.execute("nurbs.areas.create", &json!({"base":base.0,"dividers":[]})).unwrap());
    let face = faces(&s, owner)[0].id;
    s.begin_interaction("Area colour drag").unwrap();
    for color in ["#ff0000", "#00ff00", "#0000ff"] {
        s.preview("command.batch", &json!({"commands":[{"command":"nurbs.areas.fill","params":{"id":owner.0,"area":face.0,"color":color}}]}))
            .unwrap();
        assert_eq!(s.active().unwrap().doc.node(face).unwrap().appearance.fill_paint().color(), vectorcraft_color::Color::from_hex(color));
    }
    s.commit_interaction().unwrap();
}
