#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_color::Color;
use vectorcraft_doc::{NodeId, NodeKind, nurbs_areas::Material};
use vectorcraft_engine::Session;

#[test]
fn raster_toggle_preserves_paint_transform_and_saved_state() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let base = s
        .execute(
            "nurbs.create",
            &json!({"controls":[{"x":0,"y":0},{"x":100,"y":0},{"x":100,"y":100},{"x":0,"y":100}],"corners":[0,1,2,3],"periodic":true}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let owner = NodeId(s.execute("nurbs.areas.create", &json!({"base":base,"dividers":[]})).unwrap()["id"].as_u64().unwrap());
    let face = s.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap().faces[0].id;
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"color":"#123456"})).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 120, 30, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"dataBase64":vectorcraft_format::base64_encode(png.get_ref())})).unwrap();
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"imageTransform":[2,0,0,2,10,20]})).unwrap();
    let value = |s: &Session| {
        let st = s.active().unwrap();
        let spec = st.doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap();
        vectorcraft_engine::cmd::nurbs_areas::material(&st.doc, spec.faces[0].material).unwrap()
    };
    let original = value(&s);
    assert_eq!(original.color_paint().color(), Color::from_hex("#123456"));
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"rasterEnabled":false})).unwrap();
    assert!(matches!(s.active().unwrap().doc.node(face).unwrap().kind, NodeKind::Path { .. }));
    assert_eq!(s.active().unwrap().doc.node(face).unwrap().appearance.fill_paint().color(), Color::from_hex("#123456"));
    let saved = vectorcraft_format::save_file(&s.active().unwrap().doc);
    let loaded = vectorcraft_format::load(&saved).unwrap();
    let spec = loaded.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap();
    assert!(matches!(vectorcraft_engine::cmd::nurbs_areas::material(&loaded, spec.faces[0].material), Some(Material::Raster { enabled: false, .. })));
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"rasterEnabled":true})).unwrap();
    assert_eq!(value(&s), original);
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"color":"#abcdef"})).unwrap();
    let changed = value(&s);
    let Material::Raster { image: before, .. } = original else { panic!("raster") };
    let Material::Raster { image: after, enabled, .. } = &changed else { panic!("raster was lost") };
    assert_eq!(&before, after);
    assert!(*enabled);
    s.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"removeRaster":true})).unwrap();
    assert!(matches!(value(&s), Material::Paint { .. }));
    assert_eq!(value(&s).color_paint().color(), Color::from_hex("#abcdef"));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(value(&s), changed);
}

#[test]
fn legacy_raster_material_defaults_to_enabled_with_white_paint() {
    // Legacy records have neither paint nor enabled; derive the image record
    // from an actual document instead of maintaining a second image schema.
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let placed =
        s.execute("file.place", &json!({"name":"pixel.png","link":false,"dataBase64":vectorcraft_format::base64_encode(png.get_ref())})).unwrap();
    let id = NodeId(placed["ids"][0].as_u64().unwrap());
    let NodeKind::Image(image) = &s.active().unwrap().doc.node(id).unwrap().kind else { panic!("image") };
    let material: Material = serde_json::from_value(json!({"kind":"raster","image":image})).unwrap();
    assert!(matches!(&material, Material::Raster { enabled: true, .. }));
    assert_eq!(material.color_paint().color(), Some(Color::WHITE));
}
