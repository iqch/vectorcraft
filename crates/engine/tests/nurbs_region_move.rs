#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;
use vectorcraft_doc::NodeId;
use vectorcraft_engine::Session;
use vectorcraft_geom::Affine;

#[test]
fn region_move_survives_preview_rebuild_save_and_undo() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":300,"height":300})).unwrap();
    let mut sources = vec![];
    for (x, size) in [(10.0, 100.0), (40.0, 40.0)] {
        sources.push(s.execute("nurbs.create", &json!({"controls":[{"x":x,"y":x},{"x":x+size,"y":x},{"x":x+size,"y":x+size},{"x":x,"y":x+size}],"corners":[0,1,2,3],"periodic":true})).unwrap()["id"].as_u64().unwrap());
    }
    let id = NodeId(s.execute("nurbs.region.create", &json!({"outer":sources[0],"inner":sources[1]})).unwrap()["id"].as_u64().unwrap());
    let original = s.active().unwrap().doc.node(id).unwrap().clone();
    let outer = s.active().unwrap().doc.node(NodeId(sources[0])).unwrap().clone();
    let image_blobs = s.active().unwrap().doc.images.clone();
    s.begin_interaction("Move").unwrap();
    for dx in [12.0, 25.0] {
        s.preview("object.move", &json!({"ids":[id.0],"dx":dx,"dy":15})).unwrap();
        let mut expected = original.clone();
        expected.transform(Affine::translate((dx, 15.0)), false);
        let actual = s.active().unwrap().doc.node(id).unwrap();
        assert_eq!(actual.kind, expected.kind);
        assert_eq!(actual.extras().mask, expected.extras().mask);
        assert_eq!(s.active().unwrap().doc.images, image_blobs);
    }
    s.commit_interaction().unwrap();
    let moved = s.active().unwrap().doc.node(id).unwrap().clone();
    assert_eq!(s.active().unwrap().doc.node(NodeId(sources[0])).unwrap(), &outer);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.node(id).unwrap(), &original);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.node(id).unwrap(), &moved);
    s.execute("nurbs.region.update", &json!({"id":id.0,"profile":{"points":[[0,1],[0.5,0.8],[1,0]]}})).unwrap();
    assert_eq!(s.active().unwrap().doc.node(id).unwrap().kind, moved.kind);
    let saved = vectorcraft_format::save_file(&s.active().unwrap().doc);
    let reopened = vectorcraft_format::load(&saved).unwrap();
    assert_eq!(reopened.node(id).unwrap().kind, moved.kind);
    assert_eq!(reopened.node(id).unwrap().extras().nurbs_region.as_ref().unwrap().frame, Affine::translate((25.0, 15.0)));
    let mut legacy = serde_json::to_value(vectorcraft_doc::nurbs_region::Region::new(NodeId(sources[0]), NodeId(sources[1]))).unwrap();
    legacy.as_object_mut().unwrap().remove("frame");
    let legacy: vectorcraft_doc::nurbs_region::Region = serde_json::from_value(legacy).unwrap();
    assert_eq!(legacy.frame, Affine::IDENTITY);
}
