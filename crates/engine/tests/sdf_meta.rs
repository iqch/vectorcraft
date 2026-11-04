#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use vectorcraft_doc::{Document, NodeId, sdf_meta::Composition};
use vectorcraft_engine::Session;
use vectorcraft_geom::{Affine, PathData};

fn rect(s: &mut Session, x: f64) -> NodeId {
    s.execute("shape.rectangle", &json!({"x":x,"y":100.,"width":80.,"height":80.})).unwrap();
    s.active().unwrap().selection.objects[0]
}
fn fixture() -> (Session, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = rect(&mut s, 100.);
    let b = rect(&mut s, 190.);
    let result = s.execute("sdf.meta.create", &json!({"ids":[a.0,b.0],"radius":40.,"detail":64})).unwrap();
    (s, NodeId(result["id"].as_u64().unwrap()), a, b)
}
fn spec(s: &Session, id: NodeId) -> Composition {
    s.active().unwrap().doc.node(id).unwrap().extras().sdf_meta.as_deref().unwrap().clone()
}
fn contour(s: &Session, id: NodeId) -> PathData {
    s.active().unwrap().doc.node(spec(s, id).outline).unwrap().path_data().unwrap().clone()
}

#[test]
fn create_live_update_and_explicit_component_membership() {
    let (mut s, id, a, b) = fixture();
    assert!(spec(&s, id).problem.is_none());
    assert_eq!(contour(&s, id).subpaths.len(), 1, "nearby shapes merge into one contour");
    let output = s.active().unwrap().doc.node_arc(spec(&s, id).output).unwrap().clone();
    let new = rect(&mut s, 350.);
    assert_eq!(spec(&s, id).components.len(), 2, "new paths must not auto-join");
    assert!(std::sync::Arc::ptr_eq(&output, s.active().unwrap().doc.node_arc(spec(&s, id).output).unwrap()), "unrelated edits reuse generated art");
    s.execute("sdf.meta.components", &json!({"id":id.0,"add":[new.0]})).unwrap();
    assert_eq!(spec(&s, id).components.len(), 3);
    s.execute("sdf.meta.components", &json!({"id":id.0,"remove":[new.0]})).unwrap();
    assert!(s.active().unwrap().doc.parent_of(new) != Some(spec(&s, id).sources));
    let old = contour(&s, id);
    s.execute("object.move", &json!({"ids":[a.0],"dx":-30.,"dy":0.})).unwrap();
    assert_ne!(contour(&s, id), old, "editing original components refreshes the field");
    let mut components = spec(&s, id).components;
    components.iter_mut().find(|c| c.source == b).unwrap().weight = -1.;
    s.execute("sdf.meta.set", &json!({"id":id.0,"components":components})).unwrap();
    assert!(spec(&s, id).problem.is_none());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(spec(&s, id).components[1].weight, 1.);
}

#[test]
fn placement_stroke_roundtrip_and_duplicate_preserve_local_sources() {
    let (mut s, id, _, _) = fixture();
    let before = contour(&s, id);
    s.execute("object.move", &json!({"ids":[id.0],"dx":25.,"dy":10.})).unwrap();
    let expected = before.transformed(Affine::translate((25., 10.)));
    let actual = contour(&s, id);
    assert_eq!(actual, expected, "transforming the composition must preserve the field geometry");
    s.execute("sdf.meta.set", &json!({"id":id.0,"strokeColor":"#ff0000","strokeWidth":3.})).unwrap();
    assert_eq!(spec(&s, id).stroke.stroke_width(), 3.);
    let encoded = serde_json::to_string(&*s.active().unwrap().doc).unwrap();
    let back: Document = serde_json::from_str(&encoded).unwrap();
    assert_eq!(back.node(id).unwrap().extras().sdf_meta.as_deref(), Some(&spec(&s, id)));
    for c in &spec(&s, id).components {
        assert!(back.node(c.source).is_some());
    }
    let original = s.active().unwrap().doc.node(id).unwrap().clone();
    let copy = s
        .edit("Copy Meta", |doc, _| {
            let n = doc.reid(&original);
            let copy = n.id;
            doc.insert(doc.parent_of(id), usize::MAX, n)?;
            Ok(copy)
        })
        .unwrap();
    assert!(spec(&s, copy).problem.is_none());
    assert_ne!(spec(&s, id).components, spec(&s, copy).components);
    for c in spec(&s, copy).components {
        assert!(s.active().unwrap().doc.ancestry(c.source).unwrap().contains(&copy));
    }
}

#[test]
fn negative_only_is_empty_and_delete_removes_owned_components() {
    let (mut s, id, a, b) = fixture();
    let mut components = spec(&s, id).components;
    for c in &mut components {
        c.weight = -1.;
    }
    s.execute("sdf.meta.set", &json!({"id":id.0,"components":components})).unwrap();
    assert!(contour(&s, id).subpaths.is_empty());
    s.execute("edit.clear", &json!({"ids":[id.0]})).unwrap();
    for id in [id, a, b] {
        assert!(s.active().unwrap().doc.node(id).is_none());
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.active().unwrap().doc.node(a).is_some());
}
