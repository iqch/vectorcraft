#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_doc::NodeId;
use vectorcraft_engine::{DrawMode, Session};

fn setup() -> (Session, NodeId, NodeId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let base = NodeId(
        s.execute(
            "nurbs.create",
            &json!({"controls":[{"x":0,"y":0},{"x":100,"y":0},{"x":100,"y":100},{"x":0,"y":100}],"corners":[0,1,2,3],"periodic":true}),
        )
        .unwrap()["id"]
            .as_u64()
            .unwrap(),
    );
    let owner = NodeId(s.execute("nurbs.areas.create", &json!({"base":base.0,"dividers":[]})).unwrap()["id"].as_u64().unwrap());
    (s, owner, base)
}
fn line(s: &mut Session) -> NodeId {
    NodeId(s.execute("nurbs.create", &json!({"controls":[{"x":-20,"y":50},{"x":120,"y":50}]})).unwrap()["id"].as_u64().unwrap())
}
#[test]
fn isolated_area_creation_stays_independent_until_explicit_add() {
    for mode in [DrawMode::Normal, DrawMode::Behind, DrawMode::Inside] {
        let (mut s, owner, base) = setup();
        let parent = s.active().unwrap().doc.parent_of(owner);
        s.execute("object.isolate", &json!({"id":base.0})).unwrap();
        s.draw_mode = mode;
        s.draw_inside = Some(base);
        let new = line(&mut s);
        let st = s.active().unwrap();
        assert_eq!(st.doc.parent_of(new), parent);
        assert_eq!(st.isolation, parent);
        assert_eq!(st.selection.objects, [new]);
        let spec = st.doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap();
        assert!(spec.dividers.is_empty());
        assert_eq!(spec.faces.len(), 1);
        s.execute("nurbs.areas.dividers", &json!({"id":owner.0,"add":[new.0]})).unwrap();
        let spec = s.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap();
        assert_eq!(spec.dividers, [new]);
        assert_eq!(spec.faces.len(), 2);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.parent_of(new), parent);
    }
}
#[test]
fn previously_unregistered_area_child_can_be_added_explicitly() {
    let (mut s, owner, _) = setup();
    let new = line(&mut s);
    s.edit("Legacy unregistered child fixture", |doc, _| {
        let node = doc.remove(new)?;
        doc.insert(Some(owner), usize::MAX, (*node).clone())?;
        Ok(())
    })
    .unwrap();
    s.execute("nurbs.areas.dividers", &json!({"id":owner.0,"add":[new.0]})).unwrap();
    let spec = s.active().unwrap().doc.node(owner).unwrap().extras().nurbs_areas.as_ref().unwrap();
    assert_eq!(spec.dividers, [new]);
    assert_eq!(spec.faces.len(), 2);
}

#[test]
fn ordinary_group_isolation_still_accepts_new_nurbs() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let first = line(&mut s);
    let second = line(&mut s);
    s.execute("select.set", &json!({"ids":[first.0,second.0]})).unwrap();
    let group = NodeId(s.execute("object.group", &json!({})).unwrap()["id"].as_u64().unwrap());
    s.execute("object.isolate", &json!({"id":group.0})).unwrap();
    let new = line(&mut s);
    assert_eq!(s.active().unwrap().doc.parent_of(new), Some(group));
    assert_eq!(s.active().unwrap().isolation, Some(group));
}
