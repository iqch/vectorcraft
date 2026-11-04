#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::{Value, json};
use vectorcraft_doc::{NodeId, NodeKind, nurbs_areas::Material};
use vectorcraft_engine::Session;
use vectorcraft_geom::{Point, Shape};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap()
}

#[test]
fn area_color_drag_previews_remain_live_and_commit_last_color() {
    let (mut session, _, _, owner) = setup();
    let face = faces(&session, owner)[0];
    let before = reference(&session, owner, face);
    let original = vectorcraft_engine::cmd::nurbs_areas::material(&session.active().unwrap().doc, before).unwrap();
    let undo = session.active().unwrap().history.undo.len();
    session.begin_interaction("NURBS Area Color").unwrap();
    for color in ["#ff2200", "#00ff33", "#1122ff"] {
        session.preview("nurbs.areas.fill", &json!({"id":owner,"areas":[face],"color":color,"opacity":65})).unwrap();
        assert!(session.in_interaction());
        let node = session.active().unwrap().doc.node(NodeId(face)).unwrap();
        assert_eq!(node.appearance.fill_paint().color().unwrap().to_hex(), color);
    }
    session.commit_interaction().unwrap();
    let node = session.active().unwrap().doc.node(NodeId(face)).unwrap();
    assert_eq!(node.appearance.fill_paint().color().unwrap().to_hex(), "#1122ff");
    assert_eq!(session.active().unwrap().history.undo.len(), undo + 1);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(vectorcraft_engine::cmd::nurbs_areas::material(&session.active().unwrap().doc, before).unwrap(), original);
}

#[test]
fn large_raster_areas_reopen() {
    use vectorcraft_doc::{Appearance, ImageBlob, ImageObject, Node};
    use vectorcraft_geom::{Affine, PathData};
    let mut session = Session::new();
    run(&mut session, "file.new", json!({"width":6000,"height":4000}));
    // A tiny encoded proxy avoids allocating 24 MP merely to test metadata loading.
    let mut bytes = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(1, 1, image::Rgba([12, 34, 56, 255])).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let image = session
        .edit("Raster fixture", |doc, _| {
            let blob = ImageBlob::png(bytes.into_inner());
            let key = blob.content_key();
            doc.images.insert(key.clone(), blob);
            let mut node = Node::path(doc.alloc_id(), PathData::default(), Appearance::default());
            node.kind = NodeKind::Image(Box::new(ImageObject {
                key,
                width: 6000,
                height: 4000,
                xf: Affine::translate((25.0, 40.0)),
                link: None,
                placement: Default::default(),
                pixels: None,
            }));
            let id = node.id;
            doc.insert(None, usize::MAX, node)?;
            Ok(id)
        })
        .unwrap();
    let owner = run(&mut session, "nurbs.areas.create", json!({"base":image.0}))["id"].as_u64().unwrap();
    let face = faces(&session, owner)[0];
    run(&mut session, "nurbs.areas.fill", json!({"id":owner,"area":face,"rasterEnabled":false}));
    let before = session.active().unwrap().doc.node(NodeId(owner)).unwrap().extras().nurbs_areas.clone();
    let saved = vectorcraft_format::save_file(&session.active().unwrap().doc);
    let loaded = vectorcraft_format::load(&saved).unwrap();
    assert_eq!(loaded.node(NodeId(owner)).unwrap().extras().nurbs_areas, before);
    let source = loaded.node(NodeId(owner)).unwrap().extras().nurbs_areas.as_ref().unwrap();
    assert!(!source.faces[0].rasters.is_empty(), "raster placements must survive reopening");
    assert!(source.materials.values().any(|m| matches!(m, Material::Raster { image, enabled: false, .. }
        if image.width == 6000 && image.height == 4000)));
    // Reassignment used to reject the same image that creation had accepted.
    let mut resource = None;
    loaded.walk(|node| {
        if matches!(node.kind, NodeKind::Image(_)) {
            resource = Some(node.id);
        }
    });
    run(&mut session, "nurbs.areas.fill", json!({"id":owner,"area":face,"image":resource.unwrap().0}));
    assert!(vectorcraft_format::load(&vectorcraft_format::save_file(&session.active().unwrap().doc)).is_ok());
}
fn square(s: &mut Session, x: f64) -> u64 {
    run(
        s,
        "nurbs.create",
        json!({"controls":[{"x":x,"y":0},{"x":x+100.0,"y":0},{"x":x+100.0,"y":100},{"x":x,"y":100}],"corners":[0,1,2,3],"periodic":true}),
    )["id"]
        .as_u64()
        .unwrap()
}
fn line(s: &mut Session, controls: Value) -> u64 {
    run(s, "nurbs.create", json!({"controls":controls}))["id"].as_u64().unwrap()
}
fn setup() -> (Session, u64, u64, u64) {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"width":400,"height":200}));
    let base = square(&mut s, 0.0);
    let divider = line(&mut s, json!([{"x":-20,"y":50},{"x":120,"y":50}]));
    let id = run(&mut s, "nurbs.areas.create", json!({"base":base,"dividers":[divider]}))["id"].as_u64().unwrap();
    (s, base, divider, id)
}
fn faces(s: &Session, id: u64) -> Vec<u64> {
    s.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas.as_ref().unwrap().faces.iter().map(|f| f.id.0).collect()
}
fn face_at(s: &Session, id: u64, x: f64, y: f64) -> u64 {
    s.active()
        .unwrap()
        .doc
        .node(NodeId(id))
        .unwrap()
        .extras()
        .nurbs_areas
        .as_ref()
        .unwrap()
        .faces
        .iter()
        .find(|f| f.outline.to_bezpath().winding(Point::new(x, y)) != 0)
        .unwrap()
        .id
        .0
}
fn reference(s: &Session, id: u64, face: u64) -> vectorcraft_doc::nurbs_areas::MaterialRef {
    s.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas.as_ref().unwrap().faces.iter().find(|f| f.id.0 == face).unwrap().material
}

#[test]
fn crossing_contours_partition_only_inside_base_and_default_materials_are_unique() {
    let (mut s, base, divider, id) = setup();
    assert_eq!(faces(&s, id).len(), 2);
    let f = faces(&s, id);
    assert_ne!(reference(&s, id, f[0]), reference(&s, id, f[1]));
    let vertical = line(&mut s, json!([{"x":50,"y":-20},{"x":50,"y":120}]));
    run(&mut s, "nurbs.areas.dividers", json!({"id":id,"add":[vertical]}));
    assert_eq!(faces(&s, id).len(), 4);
    let spec = s.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas.as_ref().unwrap();
    let area: f64 = spec.faces.iter().map(|f| f.outline.to_bezpath().area().abs()).sum();
    assert!((area - 10000.0).abs() < 1.0, "area {area}");
    assert!(s.execute("nurbs.areas.at", &json!({"id":id,"x":-5,"y":25})).is_err());
    assert!(s.active().unwrap().doc.node(NodeId(base)).unwrap().appearance.fill_paint().is_none());
    assert!(s.active().unwrap().doc.node(NodeId(divider)).unwrap().appearance.fill_paint().is_none());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(faces(&s, id).len(), 2);
    assert_eq!(s.active().unwrap().doc.parent_of(NodeId(vertical)), s.active().unwrap().doc.parent_of(NodeId(id)));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(faces(&s, id).len(), 4);
}

#[test]
fn independent_copy_link_unique_and_standard_fill_edit_propagation() {
    let (mut s, _, _, id) = setup();
    let f = faces(&s, id);
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":f[0],"color":"#ff0000"}));
    let original = s.active().unwrap().doc.node(NodeId(f[1])).unwrap().appearance.fill_paint();
    assert_ne!(s.active().unwrap().doc.node(NodeId(f[0])).unwrap().appearance.fill_paint(), original);
    run(&mut s, "nurbs.areas.sample", json!({"id":id,"area":f[1],"sourceArea":f[0],"mode":"copy"}));
    assert_ne!(reference(&s, id, f[0]), reference(&s, id, f[1]));
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":f[0],"color":"#00ff00"}));
    assert_ne!(
        s.active().unwrap().doc.node(NodeId(f[0])).unwrap().appearance.fill_paint(),
        s.active().unwrap().doc.node(NodeId(f[1])).unwrap().appearance.fill_paint()
    );
    run(&mut s, "nurbs.areas.sample", json!({"id":id,"area":f[1],"sourceArea":f[0],"mode":"link"}));
    assert_eq!(reference(&s, id, f[0]), reference(&s, id, f[1]));
    run(&mut s, "select.all", json!({}));
    run(&mut s, "nurbs.areas.select", json!({"id":id,"area":f[0]}));
    run(&mut s, "paint.setFill", json!({"color":"#0000ff"}));
    assert_eq!(
        s.active().unwrap().doc.node(NodeId(f[0])).unwrap().appearance.fill_paint(),
        s.active().unwrap().doc.node(NodeId(f[1])).unwrap().appearance.fill_paint()
    );
    run(&mut s, "nurbs.areas.unique", json!({"id":id,"area":f[1]}));
    assert_ne!(reference(&s, id, f[0]), reference(&s, id, f[1]));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(reference(&s, id, f[0]), reference(&s, id, f[1]));
}

#[test]
fn linked_fills_can_be_shared_between_partition_objects() {
    let (mut s, _, _, first) = setup();
    let second_base = square(&mut s, 150.0);
    let second = run(&mut s, "nurbs.areas.create", json!({"base":second_base,"dividers":[]}))["id"].as_u64().unwrap();
    let a = faces(&s, first)[0];
    let b = faces(&s, second)[0];
    run(&mut s, "nurbs.areas.sample", json!({"id":second,"area":b,"sourceOwner":first,"sourceArea":a,"mode":"link"}));
    run(&mut s, "nurbs.areas.fill", json!({"id":second,"area":b,"color":"#b04080"}));
    assert_eq!(
        s.active().unwrap().doc.node(NodeId(a)).unwrap().appearance.fill_paint(),
        s.active().unwrap().doc.node(NodeId(b)).unwrap().appearance.fill_paint()
    );
}

#[test]
fn source_edits_splits_merges_transforms_and_save_keep_materials() {
    let (mut s, base, divider, id) = setup();
    let face = face_at(&s, id, 25.0, 25.0);
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":face,"color":"#bd5913"}));
    let paint = s.active().unwrap().doc.node(NodeId(face)).unwrap().appearance.fill_paint();
    run(&mut s, "object.move", json!({"ids":[divider],"dx":0,"dy":10}));
    assert_eq!(s.active().unwrap().doc.node(NodeId(face_at(&s, id, 25.0, 25.0))).unwrap().appearance.fill_paint(), paint);
    run(&mut s, "object.move", json!({"ids":[id],"dx":20,"dy":5}));
    assert_eq!(s.active().unwrap().doc.node(NodeId(face_at(&s, id, 45.0, 30.0))).unwrap().appearance.fill_paint(), paint);
    let native = vectorcraft_format::save_file(&s.active().unwrap().doc);
    let reopened = vectorcraft_format::load(&native).unwrap();
    assert_eq!(reopened.node(NodeId(id)).unwrap().extras().nurbs_areas, s.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas);
    run(&mut s, "edit.clear", json!({"ids":[base]}));
    assert!(run(&mut s, "nurbs.areas.get", json!({"id":id}))["problem"].is_string());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(faces(&s, id).len(), 2);
}

#[test]
fn raster_is_a_standard_clip_with_independent_placement_and_exports() {
    use std::io::Cursor;
    let (mut s, _, _, id) = setup();
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 180, 90, 128]));
    let mut bytes = Cursor::new(vec![]);
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let image_id =
        run(&mut s, "file.place", json!({"name":"original.png","link":false,"dataBase64":vectorcraft_format::base64_encode(bytes.get_ref())}))["ids"]
            [0]
        .as_u64()
        .unwrap();
    let f = faces(&s, id);
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":f[0],"image":image_id}));
    assert!(matches!(s.active().unwrap().doc.node(NodeId(f[0])).unwrap().kind, NodeKind::Group { clip: true, .. }));
    run(&mut s, "nurbs.areas.sample", json!({"id":id,"area":f[1],"sourceArea":f[0],"mode":"copy"}));
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":f[1],"imageTransform":[2,0,0,2,20,30]}));
    let a = vectorcraft_engine::cmd::nurbs_areas::material(&s.active().unwrap().doc, reference(&s, id, f[0])).unwrap();
    let b = vectorcraft_engine::cmd::nurbs_areas::material(&s.active().unwrap().doc, reference(&s, id, f[1])).unwrap();
    assert_ne!(a, b);
    assert!(matches!(b, Material::Raster { .. }));
    let svg = vectorcraft_svg::export(&s.active().unwrap().doc, &Default::default());
    assert!(svg.contains("clipPath") && svg.contains("data:image/png"));
    let native = vectorcraft_format::save_file(&s.active().unwrap().doc);
    let loaded = vectorcraft_format::load(&native).unwrap();
    assert_eq!(loaded.node(NodeId(id)).unwrap().extras().nurbs_areas, s.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas);
}

#[test]
fn invalid_requests_roll_back_and_free_ends_do_not_make_fake_faces() {
    let (mut s, _, _, id) = setup();
    let stray = line(&mut s, json!([{"x":10,"y":10},{"x":30,"y":30}]));
    run(&mut s, "nurbs.areas.dividers", json!({"id":id,"add":[stray]}));
    assert_eq!(faces(&s, id).len(), 2);
    let before = vectorcraft_format::save_file(&s.active().unwrap().doc);
    assert!(s.execute("nurbs.areas.fill", &json!({"id":id,"area":999999,"color":"#ff0000"})).is_err());
    assert!(s.execute("nurbs.areas.dividers", &json!({"id":id,"add":[stray]})).is_err());
    assert_eq!(vectorcraft_format::save_file(&s.active().unwrap().doc), before);
}

#[test]
fn duplicate_retargets_sources_and_internal_material_links() {
    let (mut s, base, _, id) = setup();
    let f = faces(&s, id);
    run(&mut s, "nurbs.areas.sample", json!({"id":id,"area":f[1],"sourceArea":f[0],"mode":"link"}));
    run(&mut s, "select.set", json!({"ids":[id]}));
    let copy = run(&mut s, "edit.duplicate", json!({"dx":150,"dy":0}))["ids"][0].as_u64().unwrap();
    let spec = s.active().unwrap().doc.node(NodeId(copy)).unwrap().extras().nurbs_areas.as_ref().unwrap();
    assert_ne!(spec.base, NodeId(base));
    assert_eq!(spec.faces.len(), 2);
    assert_eq!(spec.faces[0].material, spec.faces[1].material);
    assert_eq!(spec.faces[0].material.owner, NodeId(copy));
    let copied_face = spec.faces[0].id.0;
    run(&mut s, "nurbs.areas.fill", json!({"id":copy,"area":copied_face,"color":"#ff3040"}));
    assert_ne!(
        s.active().unwrap().doc.node(NodeId(f[0])).unwrap().appearance.fill_paint(),
        s.active().unwrap().doc.node(NodeId(copied_face)).unwrap().appearance.fill_paint()
    );
}

#[test]
fn shared_material_survives_deletion_of_initial_owner() {
    let (mut s, _, _, first) = setup();
    let a = faces(&s, first)[0];
    run(&mut s, "nurbs.areas.fill", json!({"id":first,"area":a,"color":"#fa5738"}));
    let base = square(&mut s, 150.0);
    let second = run(&mut s, "nurbs.areas.create", json!({"base":base,"dividers":[]}))["id"].as_u64().unwrap();
    let b = faces(&s, second)[0];
    run(&mut s, "nurbs.areas.sample", json!({"id":second,"area":b,"sourceOwner":first,"sourceArea":a,"mode":"link"}));
    let paint = s.active().unwrap().doc.node(NodeId(b)).unwrap().appearance.fill_paint();
    run(&mut s, "edit.clear", json!({"ids":[first]}));
    assert_eq!(s.active().unwrap().doc.node(NodeId(b)).unwrap().appearance.fill_paint(), paint);
    assert_eq!(reference(&s, second, b).owner, NodeId(second));
}

#[test]
fn nested_closed_divider_produces_a_hole_and_keeps_total_area() {
    let (mut s, _, divider, id) = setup();
    run(&mut s, "nurbs.areas.dividers", json!({"id":id,"remove":[divider]}));
    let inner = run(
        &mut s,
        "nurbs.create",
        json!({"controls":[{"x":30,"y":30},{"x":70,"y":30},{"x":70,"y":70},{"x":30,"y":70}],"periodic":true,"corners":[0,1,2,3]}),
    )["id"]
        .as_u64()
        .unwrap();
    run(&mut s, "nurbs.areas.dividers", json!({"id":id,"add":[inner]}));
    assert_eq!(faces(&s, id).len(), 2);
    assert_ne!(face_at(&s, id, 10.0, 10.0), face_at(&s, id, 50.0, 50.0));
    let spec = s.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas.as_ref().unwrap();
    assert!((spec.faces.iter().map(|f| f.outline.to_bezpath().area().abs()).sum::<f64>() - 10000.0).abs() < 1.0);
}

#[test]
fn raster_bytes_are_embedded_directly_and_invalid_data_is_atomic() {
    use std::io::Cursor;
    let (mut s, _, _, id) = setup();
    let f = faces(&s, id);
    let mut png = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 8, image::Rgba([32, 64, 128, 90])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"areas":f,"dataBase64":vectorcraft_format::base64_encode(png.get_ref())}));
    for face in &f {
        assert!(matches!(s.active().unwrap().doc.node(NodeId(*face)).unwrap().kind, NodeKind::Group { clip: true, .. }));
    }
    let saved = vectorcraft_format::save_file(&s.active().unwrap().doc);
    for params in [
        json!({"id":id,"area":f[0],"dataBase64":"no image"}),
        json!({"id":id,"area":f[0],"imageTransform":[1e308,0,0,1e308,0,0]}),
        json!({"id":"bad","area":f[0],"color":"#ff0000"}),
        json!({"id":id,"area":"bad","none":true}),
    ] {
        assert!(s.execute("nurbs.areas.fill", &params).is_err());
        assert_eq!(vectorcraft_format::save_file(&s.active().unwrap().doc), saved);
    }
}

#[test]
fn pasted_geometry_is_retained_but_excluded_from_partition() {
    use vectorcraft_doc::LiveShape;
    use vectorcraft_geom::nurbs::PasteMode;
    let (mut s, base, divider, id) = setup();
    let before = s.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas.as_ref().unwrap().faces.clone();
    s.edit("Attach ignored pasted geometry", |doc, _| {
        let LiveShape::Nurbs { curve: displacement, .. } = doc.node(NodeId(divider)).unwrap().live_shape().unwrap() else {
            panic!("NURBS");
        };
        let displacement = displacement.clone();
        for source in [base, divider] {
            let NodeKind::Path { live: Some(live), .. } = &mut doc.node_mut(NodeId(source)).unwrap().kind else {
                panic!("NURBS");
            };
            let LiveShape::Nurbs { curve, .. } = &mut **live else {
                panic!("NURBS");
            };
            *curve = curve.paste_curve(displacement.clone(), "ignored".into(), PasteMode::Normalized, 1.0).unwrap();
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(s.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas.as_ref().unwrap().faces, before);
    for source in [base, divider] {
        let LiveShape::Nurbs { curve, .. } = s.active().unwrap().doc.node(NodeId(source)).unwrap().live_shape().unwrap() else {
            panic!("NURBS");
        };
        assert_eq!(curve.pastes().len(), 1);
    }
}

#[test]
fn raster_alpha_and_source_strokes_are_clipped_to_base() {
    use vectorcraft_geom::Affine;
    use vectorcraft_render::{RenderOptions, Renderer};
    let (mut s, _, _, id) = setup();
    let top = face_at(&s, id, 25.0, 25.0);
    let bottom = face_at(&s, id, 25.0, 75.0);
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":top,"color":"#ff0000"}));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 8, image::Rgba([32, 64, 220, 90])).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":bottom,"dataBase64":vectorcraft_format::base64_encode(bytes.get_ref())}));
    let doc = &s.active().unwrap().doc;
    let rendered = Renderer::new().render(
        doc,
        120,
        120,
        Affine::translate((10.0, 10.0)),
        &RenderOptions { background: None, artboards: false, ..Default::default() },
    );
    assert!(rendered.pixel(35, 35)[0] > 250);
    assert!(rendered.pixel(35, 85)[3].abs_diff(90) <= 2);
    assert_eq!(rendered.pixel(5, 60)[3], 0);
    assert_eq!(rendered.pixel(115, 60)[3], 0);
    if let Ok(path) = std::env::var("VECTORCRAFT_AREAS_ART_PNG") {
        let opts = vectorcraft_render::encode::RasterExportOptions::default();
        std::fs::write(path, opts.encode(&rendered, vectorcraft_render::encode::RasterFormat::Png).unwrap()).unwrap();
    }
}

#[test]
fn large_divider_motion_preserves_both_materials_when_anchors_cross() {
    let (mut s, _, divider, id) = setup();
    let top = face_at(&s, id, 25.0, 25.0);
    let bottom = face_at(&s, id, 25.0, 75.0);
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":top,"color":"#ff0000"}));
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":bottom,"color":"#0000ff"}));
    for (dy, y) in [(30.0, 80.0), (-60.0, 20.0)] {
        run(&mut s, "select.set", json!({"ids":[divider]}));
        run(&mut s, "object.move", json!({"dx":0,"dy":dy}));
        assert_eq!(face_at(&s, id, 25.0, y * 0.5), top);
        assert_eq!(face_at(&s, id, 25.0, (100.0 + y) * 0.5), bottom);
        assert_ne!(
            s.active().unwrap().doc.node(NodeId(top)).unwrap().appearance.fill_paint(),
            s.active().unwrap().doc.node(NodeId(bottom)).unwrap().appearance.fill_paint()
        );
    }
}

#[test]
fn serialized_area_metadata_rejects_duplicate_faces_and_invalid_counters() {
    let (s, _, _, id) = setup();
    let spec = s.active().unwrap().doc.node(NodeId(id)).unwrap().extras().nurbs_areas.as_ref().unwrap();
    let value = serde_json::to_value(spec).unwrap();
    let mut duplicate = value.clone();
    duplicate["faces"][1] = duplicate["faces"][0].clone();
    assert!(serde_json::from_value::<vectorcraft_doc::nurbs_areas::Areas>(duplicate).is_err());
    let mut invalid = value;
    invalid["next_material"] = json!(0);
    assert!(serde_json::from_value::<vectorcraft_doc::nurbs_areas::Areas>(invalid).is_err());
}

#[test]
fn shared_and_copied_rasters_cover_each_area_even_in_distant_objects() {
    use vectorcraft_geom::Affine;
    use vectorcraft_render::{RenderOptions, Renderer};
    let (mut s, _, _, id) = setup();
    let top = face_at(&s, id, 25.0, 25.0);
    let bottom = face_at(&s, id, 25.0, 75.0);
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 4, image::Rgba([20, 90, 210, 128])).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    run(&mut s, "nurbs.areas.fill", json!({"id":id,"area":top,"dataBase64":vectorcraft_format::base64_encode(bytes.get_ref())}));
    let base = square(&mut s, 150.0);
    let other = run(&mut s, "nurbs.areas.create", json!({"base":base,"dividers":[]}))["id"].as_u64().unwrap();
    let distant = faces(&s, other)[0];
    let options = RenderOptions { background: None, artboards: false, ..Default::default() };
    for mode in ["copy", "link"] {
        run(&mut s, "nurbs.areas.sample", json!({"id":id,"area":bottom,"sourceArea":top,"mode":mode}));
        run(&mut s, "nurbs.areas.sample", json!({"id":other,"area":distant,"sourceOwner":id,"sourceArea":top,"mode":mode}));
        let rendered = Renderer::new().render(&s.active().unwrap().doc, 280, 120, Affine::translate((10.0, 10.0)), &options);
        for (x, y) in [(35, 35), (35, 85), (185, 35), (235, 85)] {
            assert!(rendered.pixel(x, y)[3].abs_diff(128) <= 2, "{mode} at {x},{y}: {:?}", rendered.pixel(x, y));
        }
        assert_eq!(reference(&s, id, top) == reference(&s, other, distant), mode == "link");
    }
}
