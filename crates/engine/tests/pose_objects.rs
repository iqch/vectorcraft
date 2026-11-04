#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::{Value, json};
use vectorcraft_doc::{
    NodeId,
    pose::{Pose, Schema},
};
use vectorcraft_engine::{Session, ViewInfo};
use vectorcraft_geom::{Affine, Point};
use vectorcraft_tools::{PointerEvent, PointerKind};

fn fixture() -> (Session, NodeId) {
    let mut session = Session::new();
    session.execute("file.new", &json!({"width":800,"height":800})).unwrap();
    let id = session.execute("pose.create", &json!({})).unwrap()["id"].as_u64().unwrap();
    (session, NodeId(id))
}
fn pose(session: &mut Session, id: NodeId) -> Pose {
    serde_json::from_value(session.execute("pose.get", &json!({"id":id.0})).unwrap()["pose"].clone()).unwrap()
}

#[test]
fn native_pose_and_disabled_parts_survive_save_and_schema_switches() {
    let (mut session, id) = fixture();
    let mut value = pose(&mut session, id);
    value.parts.face = true;
    value.parts.left_hand = true;
    value.body[4].enabled = false;
    value.left_hand[8].p = Point::new(120., 80.);
    session.execute("pose.set", &json!({"id":id.0,"pose":value})).unwrap();
    value.schema = Schema::Body25;
    session.execute("pose.set", &json!({"id":id.0,"pose":value})).unwrap();
    value.schema = Schema::Coco18;
    session.execute("pose.set", &json!({"id":id.0,"pose":value})).unwrap();
    let bytes = vectorcraft_format::save_file(&session.active().unwrap().doc);
    let doc = vectorcraft_format::load(&bytes).unwrap();
    assert_eq!(doc.node(id).unwrap().extras().pose.as_deref(), Some(&value));
}

#[test]
fn point_drag_respects_object_transform_and_undo_is_one_step() {
    let (mut session, id) = fixture();
    session
        .edit("Transform Pose", |doc, _| {
            doc.node_mut(id).unwrap().transform(Affine::rotate(0.4) * Affine::scale(1.5), false);
            Ok(())
        })
        .unwrap();
    let original = pose(&mut session, id);
    let start = original.frame * original.body[4].p;
    let view = ViewInfo::default();
    session.select_tool("poseEdit", view).unwrap();
    let mods = vectorcraft_tools::Mods { ctrl: true, ..Default::default() };
    session.pointer(&PointerEvent::new(PointerKind::Down, start.x, start.y).with_mods(mods), view).unwrap();
    session.pointer(&PointerEvent::new(PointerKind::Drag, start.x + 30., start.y - 20.).with_mods(mods), view).unwrap();
    session.pointer(&PointerEvent::new(PointerKind::Up, start.x + 30., start.y - 20.).with_mods(mods), view).unwrap();
    let changed = pose(&mut session, id);
    let end = changed.frame * changed.body[4].p;
    assert!(end.distance(start + vectorcraft_geom::Vec2::new(30., -20.)) < 1e-8);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(pose(&mut session, id), original);
}

#[test]
fn openpose_coco_body25_hands_and_faces_round_trip() {
    let (mut session, id) = fixture();
    let mut value = pose(&mut session, id);
    value.parts.face = true;
    value.parts.left_hand = true;
    value.parts.right_hand = true;
    for schema in [Schema::Coco18, Schema::Body25] {
        value.schema = schema;
        session.execute("pose.set", &json!({"id":id.0,"pose":value})).unwrap();
        let export = session.execute("pose.export", &json!({"ids":[id.0]})).unwrap();
        assert_eq!(export["people"][0]["pose_keypoints_2d"].as_array().unwrap().len(), if schema == Schema::Coco18 { 54 } else { 75 });
        let imported = session.execute("pose.import", &json!({"data":export})).unwrap()["ids"][0].as_u64().unwrap();
        let again = session.execute("pose.export", &json!({"ids":[imported]})).unwrap();
        assert_eq!(again, export);
    }
}

#[test]
fn mirror_is_reversible_and_malformed_import_is_atomic() {
    let (mut session, id) = fixture();
    let original = pose(&mut session, id);
    session.execute("pose.mirror", &json!({"id":id.0})).unwrap();
    session.execute("pose.mirror", &json!({"id":id.0})).unwrap();
    let mirrored = pose(&mut session, id);
    for part in 0..4 {
        for (a, b) in original.joints(part).unwrap().iter().zip(mirrored.joints(part).unwrap()) {
            assert!(a.p.distance(b.p) < 1e-10);
        }
    }
    let before = vectorcraft_format::save_file(&session.active().unwrap().doc);
    let invalid: Value = json!({"people":[{"pose_keypoints_2d":[1,2,1]}]});
    assert!(session.execute("pose.import", &json!({"data":invalid})).is_err());
    assert_eq!(before, vectorcraft_format::save_file(&session.active().unwrap().doc));
}
