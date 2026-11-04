#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_doc::{Document, NodeId, NodeKind};
use vectorcraft_engine::{
    Session,
    cmd::hydra::{self, Spec},
};

fn setup() -> (Session, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":800,"height":600})).unwrap();
    let id =
        s.execute("hydra.create", &json!({"spec":{"scene":"example.usda","width":320,"height":240},"x":20,"y":30})).unwrap()["id"].as_u64().unwrap();
    (s, id)
}

#[test]
fn hydra_settings_roundtrip_validation_and_undo() {
    let (mut s, id) = setup();
    let before = s.execute("hydra.info", &json!({"id":id})).unwrap();
    assert_eq!(before["stale"], true);
    s.execute("hydra.set", &json!({"id":id,"values":{"frame":24,"camera":"/Camera","yaw":70}})).unwrap();
    let doc = &s.active().unwrap().doc;
    let decoded: Document = serde_json::from_slice(&serde_json::to_vec(doc).unwrap()).unwrap();
    let spec = hydra::spec(decoded.node(NodeId(id)).unwrap()).unwrap();
    assert_eq!(spec.frame, 24.0);
    assert_eq!(spec.camera, "/Camera");
    for values in [
        json!({"width":0}),
        json!({"width":16384,"height":16384}),
        json!({"pitch":91}),
        json!({"fov":180}),
        json!({"roll":181}),
        json!({"zoom":0}),
        json!({"complexity":2.1}),
        json!({"excludedPaths":["relative"]}),
        json!({"rendererSettings":{"bad":[]}}),
        json!({"unknown":1}),
        json!({"scene":""}),
    ] {
        assert!(s.execute("hydra.set", &json!({"id":id,"values":values})).is_err());
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("hydra.info", &json!({"id":id})).unwrap(), before);
    assert!(Spec { frame: f64::NAN, scene: "a.usd".into(), ..Default::default() }.validate().is_err());
}

#[test]
fn extended_hydra_settings_and_legacy_defaults() {
    let legacy: Spec = serde_json::from_value(json!({"scene":"legacy.usda","pitch":90,"fov":179.99})).unwrap();
    legacy.validate().unwrap();
    assert_eq!(legacy.roll, 0.0);
    assert_eq!(legacy.zoom, 1.0);
    let (mut s, id) = setup();
    let values = json!({"roll":-180,"zoom":2.0,"pitch":-90,"fov":179.9,"complexity":1.5,"drawMode":"wireframe","cullStyle":"back","excludedPaths":["/World/Left"],"rendererSettings":{"flag":true,"level":4,"gain":0.5,"mode":"fast"}});
    s.execute("hydra.set", &json!({"id":id,"values":values})).unwrap();
    let encoded = serde_json::to_vec(&s.active().unwrap().doc).unwrap();
    let decoded: Document = serde_json::from_slice(&encoded).unwrap();
    let spec = hydra::spec(decoded.node(NodeId(id)).unwrap()).unwrap();
    assert_eq!(spec.excluded_paths, ["/World/Left"]);
    assert_eq!(spec.draw_mode, "wireframe");
    assert_eq!(spec.renderer_settings["flag"], true);
}

#[test]
fn hydra_cache_keeps_bounds_alpha_and_is_atomic() {
    let (mut s, id) = setup();
    let nid = NodeId(id);
    let before = s.active().unwrap().doc.bounds_of(&[nid], false).unwrap();
    let signature = hydra::spec(s.active().unwrap().doc.node(nid).unwrap()).unwrap().signature().unwrap();
    let img = image::RgbaImage::from_pixel(13, 7, image::Rgba([20, 60, 110, 97]));
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let data = vectorcraft_format::base64_encode(png.get_ref());
    assert!(s.execute("hydra.cache", &json!({"id":id,"signature":"obsolete","dataBase64":data})).is_err());
    s.execute("hydra.cache", &json!({"id":id,"signature":signature,"dataBase64":data})).unwrap();
    assert_eq!(s.execute("hydra.info", &json!({"id":id})).unwrap()["stale"], false);
    let doc = &s.active().unwrap().doc;
    let after = doc.bounds_of(&[nid], false).unwrap();
    assert!((before.width() - after.width()).abs() < 1e-8 && (before.height() - after.height()).abs() < 1e-8);
    let NodeKind::Image(im) = &doc.node(nid).unwrap().kind else { panic!("image expected") };
    assert_eq!((im.width, im.height), (13, 7));
    let decoded = image::load_from_memory(&doc.images.get(&im.key).unwrap().bytes).unwrap().to_rgba8();
    assert_eq!(decoded.get_pixel(0, 0).0, [20, 60, 110, 97]);
    assert!(hydra::spec(doc.node(nid).unwrap()).is_some());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("hydra.info", &json!({"id":id})).unwrap()["cached"], false);
    let NodeKind::Image(im) = &s.active().unwrap().doc.node(nid).unwrap().kind else { panic!("image expected") };
    assert_eq!((im.width, im.height), (1, 1));
}
