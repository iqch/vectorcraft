#![allow(clippy::unwrap_used, clippy::expect_used)]
use serde_json::json;
use vectorcraft_engine::Session;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":100,"height":80})).unwrap();
    s
}

#[test]
fn metadata_survives_native_roundtrip_and_undo() {
    let mut s = session();
    let value = json!({"pipeline":{"task":42,"ready":true,"notes":[null,"Привет",2.5]}});
    s.execute("document.userMetadata", &json!({"value":value})).unwrap();
    assert_eq!(s.execute("document.userMetadata", &json!({})).unwrap(), value);
    let doc = &s.active().unwrap().doc;
    let encoded = serde_json::to_vec(doc).unwrap();
    let decoded: vectorcraft_doc::Document = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded.extra["vectorcraft.userMetadata"], value);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("document.userMetadata", &json!({})).unwrap(), json!({}));
    assert!(s.execute("document.userMetadata", &json!({"value":[]})).is_err());
}

#[test]
fn named_region_exact_size_exclusion_and_validation() {
    let mut s = session();
    s.execute("shape.rectangle", &json!({"x":10,"y":10,"width":60,"height":20})).unwrap();
    s.execute("object.setProps", &json!({"name":"AREA"})).unwrap();
    let render = |s: &mut Session, exclude| {
        let result = s.execute("document.rasterRegion", &json!({"name":"AREA","width":37,"height":19,"exclude":exclude})).unwrap();
        let bytes = vectorcraft_format::base64_decode(result["dataBase64"].as_str().unwrap()).unwrap();
        image::load_from_memory(&bytes).unwrap().to_rgba8()
    };
    let before = s.active().unwrap().revision;
    let full = render(&mut s, false);
    let empty = render(&mut s, true);
    assert_eq!(full.dimensions(), (37, 19));
    assert!(full.pixels().any(|p| p[3] > 0));
    assert!(empty.pixels().all(|p| p[3] == 0));
    assert_eq!(s.active().unwrap().revision, before);
    assert!(s.execute("document.rasterRegion", &json!({"name":"missing","width":37,"height":19})).is_err());
    assert!(s.execute("document.rasterRegion", &json!({"name":"AREA","width":0,"height":19})).is_err());
    assert!(s.execute("document.rasterRegion", &json!({"name":"AREA","width":16384,"height":16384})).is_err());
}

#[test]
fn replace_raster_keeps_object_and_document_bounds() {
    use std::io::Cursor;
    let png = |w, h, color| {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba(color));
        let mut bytes = Cursor::new(Vec::new());
        img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        vectorcraft_format::base64_encode(bytes.get_ref())
    };
    let mut s = session();
    let placed = s.execute("file.place", &json!({"dataBase64":png(8,4,[255,0,0,128]),"name":"test.png","link":false})).unwrap();
    let id = placed["ids"][0].as_u64().unwrap();
    let idn = vectorcraft_doc::NodeId(id);
    let old = s.active().unwrap().doc.bounds_of(&[idn], false).unwrap();
    s.execute("image.replaceBytes", &json!({"id":id,"dataBase64":png(3,7,[0,255,0,64])})).unwrap();
    let new = s.active().unwrap().doc.bounds_of(&[idn], false).unwrap();
    assert!((old.width() - new.width()).abs() < 1e-8 && (old.height() - new.height()).abs() < 1e-8);
    let vectorcraft_doc::NodeKind::Image(img) = &s.active().unwrap().doc.node(idn).unwrap().kind else { panic!("image expected") };
    assert_eq!((img.width, img.height), (3, 7));
    s.execute("edit.undo", &json!({})).unwrap();
    let vectorcraft_doc::NodeKind::Image(img) = &s.active().unwrap().doc.node(idn).unwrap().kind else { panic!("image expected") };
    assert_eq!((img.width, img.height), (8, 4));
}
