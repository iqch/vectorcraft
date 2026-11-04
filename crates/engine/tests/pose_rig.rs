#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_doc::{NodeId, pose::Pose};
use vectorcraft_engine::Session;
use vectorcraft_geom::{Affine, Point, Vec2};

fn fixture() -> (Session, NodeId, Pose) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":800,"height":800})).unwrap();
    let id = NodeId(s.execute("pose.create", &json!({})).unwrap()["id"].as_u64().unwrap());
    let pose = data(&s, id);
    (s, id, pose)
}
fn data(s: &Session, id: NodeId) -> Pose {
    s.active().unwrap().doc.node(id).unwrap().extras().pose.as_deref().unwrap().clone()
}
fn at(p: &Pose, part: usize, index: usize) -> Point {
    p.frame * p.joints(part).unwrap()[index].p
}
fn near(a: Point, b: Point) {
    assert!(a.distance(b) < 1e-7, "{a:?} != {b:?}");
}

#[test]
fn pose_is_atomic_in_new_and_legacy_root_layouts() {
    let (mut s, id, p) = fixture();
    let doc = &s.active().unwrap().doc;
    assert!(doc.parent_of(id).and_then(|id| doc.node(id)).is_some_and(|n| n.is_layer()));
    let child = doc.node(id).unwrap().children().unwrap()[0].id;
    assert!(!doc.is_editable(child));
    assert!(doc.is_editable(id));
    s.execute("select.set", &json!({"ids":[child.0]})).unwrap();
    assert_eq!(s.active().unwrap().selection.objects, vec![id]);
    for legacy in [false, true] {
        if legacy {
            s.edit("Legacy root fixture", |doc, _| {
                let node = doc.remove(id)?;
                doc.insert(None, usize::MAX, (*node).clone())?;
                Ok(())
            })
            .unwrap();
        }
        let hit = vectorcraft_doc::hit::hit_test(&s.active().unwrap().doc, at(&p, 0, 4), Default::default()).unwrap();
        assert_eq!(hit.leaf, id);
        assert_eq!(hit.top_object(None), id);
    }
    s.execute("object.move", &json!({"ids":[id.0],"dx":20,"dy":30})).unwrap();
    let changed = data(&s, id);
    near(at(&changed, 0, 4), at(&p, 0, 4) + Vec2::new(20., 30.));
}

#[test]
fn elbow_rotation_preserves_bones_and_moves_fingers() {
    let (mut s, id, p) = fixture();
    let elbow = at(&p, 0, 3);
    let shoulder = at(&p, 0, 2);
    let bone = elbow - shoulder;
    let delta = Vec2::new(-bone.y, bone.x) - bone;
    s.execute("pose.gesture", &json!({"id":id.0,"joints":[[0,3]],"mode":"rotate","dx":delta.x,"dy":delta.y})).unwrap();
    let result = data(&s, id);
    let rotate = Affine::translate(shoulder.to_vec2()) * Affine::rotate(std::f64::consts::FRAC_PI_2) * Affine::translate(-shoulder.to_vec2());
    near(at(&result, 0, 3), rotate * elbow);
    near(at(&result, 0, 4), rotate * at(&p, 0, 4));
    near(at(&result, 3, 12), rotate * at(&p, 3, 12));
    near(at(&result, 0, 2), shoulder);
    near(at(&result, 0, 12), at(&p, 0, 12));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, id), p);
}

#[test]
fn ctrl_translation_alt_axial_and_root_move_follow_branches() {
    let (mut s, id, p) = fixture();
    let mut translated = p.clone();
    translated.gesture(&[(0, 3), (0, 4)], "translate", Vec2::new(13., 9.)).unwrap();
    near(at(&translated, 0, 3), at(&p, 0, 3) + Vec2::new(13., 9.));
    near(at(&translated, 3, 20), at(&p, 3, 20) + Vec2::new(13., 9.));
    near(at(&translated, 0, 2), at(&p, 0, 2));
    let mut axial = p.clone();
    axial.gesture(&[(0, 3)], "axial", Vec2::new(40., 20.)).unwrap();
    let old = at(&p, 0, 3) - at(&p, 0, 2);
    let new = at(&axial, 0, 3) - at(&p, 0, 2);
    assert!((old.x * new.y - old.y * new.x).abs() < 1e-7);
    near(at(&axial, 3, 8) - at(&p, 3, 8).to_vec2(), at(&axial, 0, 3) - at(&p, 0, 3).to_vec2());
    s.execute("pose.gesture", &json!({"id":id.0,"joints":[[0,8]],"mode":"rotate","dx":7,"dy":8})).unwrap();
    let moved = data(&s, id);
    for part in 0..4 {
        for index in 0..p.joints(part).unwrap().len() {
            near(at(&moved, part, index), at(&p, part, index) + Vec2::new(7., 8.));
        }
    }
}

#[test]
fn extracted_pixels_map_to_the_raster_frame() {
    let (mut s, _, pose) = fixture();
    let frame = Affine::translate((55., 90.)) * Affine::rotate(0.3) * Affine::scale_non_uniform(0.5, 0.8);
    let json = vectorcraft_doc::pose::json::person(&pose);
    let ids = s.execute("pose.import", &json!({"data":{"people":[json]},"frame":frame.as_coeffs()})).unwrap();
    let imported = data(&s, NodeId(ids["ids"][0].as_u64().unwrap()));
    near(at(&imported, 0, 4), frame * at(&pose, 0, 4));
    let bytes = vectorcraft_format::save_file(&s.active().unwrap().doc);
    assert!(vectorcraft_format::load(&bytes).is_ok());
}
