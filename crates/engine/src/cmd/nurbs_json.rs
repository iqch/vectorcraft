//! Standard CurveFile import/export through registered, undoable engine commands.
use super::{NodeId, Result, Session, Value, bad, id_param, json};
use std::collections::BTreeMap;

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "nurbs.exportJSON";
    let state = s.doc()?;
    let id = if p.get("id").is_some() {
        id_param(p, "id").ok_or_else(|| bad(cmd, "invalid NURBS id"))?
    } else {
        if state.selection.objects.len() != 1 {
            return Err(bad(cmd, "Select one native NURBS curve"));
        }
        *state.selection.objects.first().ok_or_else(|| bad(cmd, "Select one native NURBS curve"))?
    };
    let text = vectorcraft_doc::nurbs_json::encode(&state.doc, id).map_err(|e| bad(cmd, e))?;
    Ok(json!({"json":text}))
}

pub(super) fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "nurbs.importJSON";
    let text = p.get("json").and_then(Value::as_str).ok_or_else(|| bad(cmd, "missing JSON text"))?;
    let (root, mut nodes) = vectorcraft_doc::nurbs_json::decode(text).map_err(|e| bad(cmd, e))?;
    let parent = s.doc()?.target_parent()?;
    let count = nodes.len();
    let root = s.edit("Load NURBS from JSON", move |doc, selection| {
        let ids: BTreeMap<_, _> = nodes.iter().map(|node| (node.id, doc.alloc_id())).collect();
        let mapped = |id: NodeId| ids.get(&id).copied().ok_or_else(|| bad(cmd, "Missing file-local NURBS reference"));
        let imported_root = mapped(root)?;
        for node in &mut nodes {
            node.id = mapped(node.id)?;
            if let Some(debris) = node.extras_mut().nurbs_debris.as_deref_mut() {
                debris.base = debris.base.map(mapped).transpose()?;
                for phase in &mut debris.phases {
                    phase.source = mapped(phase.source)?;
                }
            }
        }
        for node in nodes {
            doc.insert(parent, usize::MAX, node)?;
        }
        selection.set([imported_root]);
        Ok(imported_root)
    })?;
    Ok(json!({"id":root.0,"objects":count}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_curve_file_preserves_native_curve_and_import_is_atomic_undo() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width":800,"height":600})).unwrap();
        let created = s
            .execute(
                "nurbs.create",
                &json!({"name":"Exchange curve","controls":[{"x":10,"y":10},{"x":50,"y":80,"weight":0.5,"color":[1,0,0,0.6]},{"x":100,"y":10}]}),
            )
            .unwrap();
        let original = NodeId(created["id"].as_u64().unwrap());
        let encoded = s.execute("nurbs.exportJSON", &json!({"id":original.0})).unwrap();
        let text = encoded["json"].as_str().unwrap();
        assert!(text.contains("craft-nurbs-curve"));
        let imported = s.execute("nurbs.importJSON", &json!({"json":text})).unwrap();
        let id = NodeId(imported["id"].as_u64().unwrap());
        assert_ne!(original, id);
        assert_eq!(s.doc().unwrap().doc.node(id).unwrap().live_shape(), s.doc().unwrap().doc.node(original).unwrap().live_shape());
        let before = vectorcraft_format::save_file(&s.doc().unwrap().doc);
        assert!(s.execute("nurbs.importJSON", &json!({"json":"{invalid"})).is_err());
        assert_eq!(before, vectorcraft_format::save_file(&s.doc().unwrap().doc));
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.node(id).is_none());
        assert!(s.doc().unwrap().doc.node(original).is_some());
        s.execute("edit.redo", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.node(id).is_some());
    }
}
