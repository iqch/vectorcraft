#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_doc::{NodeId, NodeKind};
use vectorcraft_engine::Session;

#[test]
fn replaced_area_pixels_survive_refresh_and_undo() {
    let mut session = Session::new();
    session.execute("file.new", &json!({})).unwrap();
    let base = session
        .execute(
            "nurbs.create",
            &json!({"controls":[{"x":0,"y":0},{"x":100,"y":0},{"x":100,"y":100},{"x":0,"y":100}],"corners":[0,1,2,3],"periodic":true}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let owner = NodeId(session.execute("nurbs.areas.create", &json!({"base":base,"dividers":[]})).unwrap()["id"].as_u64().unwrap());
    let face = session.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap().faces[0].id;
    let png = |alpha| {
        let mut data = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 80, 20, alpha])).write_to(&mut data, image::ImageFormat::Png).unwrap();
        vectorcraft_format::base64_encode(data.get_ref())
    };
    session.execute("nurbs.areas.fill", &json!({"id":owner.0,"area":face.0,"dataBase64":png(255)})).unwrap();
    let raster = session.active().unwrap().doc.node(face).unwrap().children().unwrap()[1].id;
    let key = |s: &Session| {
        let NodeKind::Image(image) = &s.active().unwrap().doc.node(raster).unwrap().kind else { panic!("not a raster") };
        image.key.clone()
    };
    let original = key(&session);
    session.execute("image.replaceBytes", &json!({"id":raster.0,"dataBase64":png(64)})).unwrap();
    let replaced = key(&session);
    assert_ne!(original, replaced);
    session.execute("nurbs.areas.appearance", &json!({"id":owner.0,"strokeWidth":3})).unwrap();
    assert_eq!(key(&session), replaced);
    session.execute("edit.undo", &json!({})).unwrap();
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(key(&session), original);
}
