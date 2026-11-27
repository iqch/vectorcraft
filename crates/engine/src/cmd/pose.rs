//! Pose commands; ordinary generated paths provide rendering and vector export.
use super::{CommandSpec, Result, Session, bad, cmd, has_doc, id_param};
use serde_json::{Value, json};
use std::sync::Arc;
use vectorcraft_color::{Color, Paint};
use vectorcraft_doc::{
    Appearance, Document, Node, NodeId, NodeKind,
    pose::{self, Pose},
};
use vectorcraft_geom::{Affine, BezPath, PathData, Point, Shape, kurbo::Circle};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "pose.create",
            "Create Pose",
            [],
            None,
            "{name?: string, schema?: COCO-18|BODY_25} create a neutral editable pose in the page centre",
            has_doc,
            create
        ),
        cmd!("pose.get", "Pose Data", [], None, "{id?} read editable Pose data", has_doc, get),
        cmd!(
            "pose.gesture",
            "Pose Hierarchy Gesture",
            [],
            None,
            "{id?,joints: [[part,index],...],mode: rotate|translate|axial,dx,dy} manipulate anatomical branches from the gesture snapshot",
            has_doc,
            gesture
        ),
        cmd!("pose.set", "Edit Pose", [], None, "{id?,pose: object} replace editable pose settings and joints", has_doc, set),
        cmd!(
            "pose.move",
            "Move Pose Joints",
            [],
            None,
            "{id?,joints: [[part,index],...],dx,dy} translate joints in document coordinates; part 0=body,1=face,2=left hand,3=right hand",
            has_doc,
            move_joints
        ),
        cmd!(
            "pose.hide",
            "Hide Pose Joints",
            [],
            None,
            "{id?,joints: [[part,index],...]} disable joints without deleting their positions",
            has_doc,
            hide
        ),
        cmd!("pose.mirror", "Mirror Pose", [], None, "{id?} mirror the pose and exchange anatomical left/right joints", has_doc, mirror),
        cmd!(
            "pose.import",
            "Import OpenPose",
            [],
            None,
            "{data: object,frame?:[a,b,c,d,e,f]} import OpenPose JSON in pixel coordinates as independent Pose objects (up to 64 people); frame maps image pixels into document space",
            has_doc,
            import
        ),
        cmd!(
            "pose.export",
            "Export OpenPose",
            [],
            None,
            "{ids?: array} export selected poses as OpenPose JSON relative to the first artboard origin",
            has_doc,
            export
        ),
    ]
}
fn selected(s: &Session, p: &Value) -> Result<NodeId> {
    let state = s.doc()?;
    id_param(p, "id")
        .or_else(|| state.selection.objects.first().copied())
        .and_then(|id| pose::owner(&state.doc, id))
        .ok_or_else(|| bad("pose", "select a Pose object"))
}
pub fn data(s: &Session, id: NodeId) -> Result<Pose> {
    s.doc()?.doc.node(id).and_then(|n| n.extras().pose.as_deref()).cloned().ok_or_else(|| bad("pose", "Pose object missing"))
}

fn render(doc: &mut Document, pose: &Pose) -> Vec<Arc<Node>> {
    let mut children = vec![];
    let mut path_node = |path: BezPath, rgb: [u8; 3], fill: bool| {
        let color = Paint::solid(Color::rgb8(rgb[0], rgb[1], rgb[2]));
        let mut appearance = Appearance::default();
        if fill {
            appearance.set_fill(color);
        } else {
            appearance.set_stroke(color);
            if let Some(stroke) = appearance.stroke_mut() {
                stroke.width = pose.line_width;
                stroke.cap = vectorcraft_doc::LineCap::Round;
            }
        }
        let node = Node::path(doc.alloc_id(), PathData::from_bezpath(&path).transformed(pose.frame), appearance);
        children.push(Arc::new(node));
    };
    for (part, a, b) in pose::connections(pose) {
        if !pose.visible(part, a) || !pose.visible(part, b) {
            continue;
        }
        if let Some(joints) = pose.joints(part)
            && let (Some(a), Some(b)) = (joints.get(a), joints.get(b))
        {
            let mut path = BezPath::new();
            path.move_to(a.p);
            path.line_to(b.p);
            let rgb = if part == 1 { [220, 220, 220] } else { pose::COLORS[children_color(part, a.p, pose)] };
            path_node(path, rgb, false);
        }
    }
    for part in 0..4 {
        if let Some(joints) = pose.joints(part) {
            for (i, joint) in joints.iter().enumerate() {
                if pose.visible(part, i) {
                    path_node(
                        Circle::new(joint.p, pose.joint_radius * if part == 0 { 1. } else { 0.5 }).to_path(0.05),
                        if part == 1 { [255, 255, 255] } else { pose::COLORS[i % 18] },
                        true,
                    );
                }
            }
        }
    }
    children
}
fn children_color(part: usize, p: Point, pose: &Pose) -> usize {
    pose.joints(part).and_then(|j| j.iter().position(|j| j.p == p)).unwrap_or(0) % 18
}
fn insert(doc: &mut Document, pose: Pose) -> Result<NodeId> {
    pose.validate().map_err(|e| bad("pose", e))?;
    let children = render(doc, &pose);
    let id = doc.alloc_id();
    let mut node = Node::group(id, children);
    node.name = Some("Pose".into());
    node.extras_mut().pose = Some(Box::new(pose));
    doc.insert(doc.default_layer(), usize::MAX, node)?;
    Ok(id)
}
fn replace(s: &mut Session, id: NodeId, pose: Pose) -> Result<Value> {
    pose.validate().map_err(|e| bad("pose.set", e))?;
    if !s.doc()?.doc.is_editable(id) {
        return Err(bad("pose", "Pose is hidden or locked"));
    }
    if data(s, id)? == pose {
        return Ok(json!({"id":id.0}));
    }
    s.edit("Edit Pose", move |doc, _| {
        let children = render(doc, &pose);
        let node = doc.node_mut(id).ok_or(crate::EngineError::NoNode(id))?;
        node.kind = NodeKind::Group { children, clip: false };
        node.extras_mut().pose = Some(Box::new(pose));
        Ok(())
    })?;
    Ok(json!({"id":id.0}))
}
fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let name = crate::cmd::create::object_name(p, "name", "pose.create")?;
    let center = s.doc()?.doc.artboards.first().map_or(Point::new(200., 200.), |a| a.rect.center());
    let mut pose = Pose::template(center);
    if let Some(value) = p.get("schema") {
        pose.schema = serde_json::from_value(value.clone()).map_err(|e| bad("pose.create", e.to_string()))?;
    }
    let id = s.edit("Create Pose", move |doc, sel| {
        let id = insert(doc, pose)?;
        if let Some(name) = name {
            doc.node_mut(id).ok_or(crate::EngineError::NoNode(id))?.name = Some(name);
        }
        sel.objects = vec![id];
        Ok(id)
    })?;
    s.doc_mut()?.isolation = None;
    Ok(json!({"id":id.0}))
}
fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let id = selected(s, p)?;
    Ok(json!({"id":id.0,"pose":data(s,id)?}))
}
fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let id = selected(s, p)?;
    let pose =
        serde_json::from_value(p.get("pose").cloned().ok_or_else(|| bad("pose.set", "missing pose"))?).map_err(|e| bad("pose.set", e.to_string()))?;
    replace(s, id, pose)
}
fn joint_list(p: &Value) -> Result<Vec<(usize, usize)>> {
    let joints =
        p.get("joints").and_then(Value::as_array).filter(|v| !v.is_empty() && v.len() <= 137).ok_or_else(|| bad("pose", "expected joints array"))?;
    let mut out = vec![];
    for value in joints {
        let a = value.as_array().filter(|a| a.len() == 2).ok_or_else(|| bad("pose", "invalid joint"))?;
        let part = a[0].as_u64().filter(|v| *v < 4).ok_or_else(|| bad("pose", "invalid part"))? as usize;
        let index = a[1].as_u64().filter(|v| *v < 70).ok_or_else(|| bad("pose", "invalid index"))? as usize;
        if !out.contains(&(part, index)) {
            out.push((part, index));
        }
    }
    Ok(out)
}
fn move_joints(s: &mut Session, p: &Value) -> Result<Value> {
    let id = selected(s, p)?;
    let mut pose = data(s, id)?;
    let joints = joint_list(p)?;
    let dx = p.get("dx").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad("pose.move", "invalid dx"))?;
    let dy = p.get("dy").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad("pose.move", "invalid dy"))?;
    if pose.frame.determinant().abs() < 1e-12 {
        return Err(bad("pose.move", "Pose transform is singular"));
    }
    let inverse = pose.frame.inverse();
    let delta = inverse * Point::new(dx, dy) - inverse * Point::ZERO;
    for (part, index) in joints {
        let joint = pose.joints_mut(part).and_then(|j| j.get_mut(index)).ok_or_else(|| bad("pose.move", "joint missing"))?;
        joint.p += delta;
    }
    replace(s, id, pose)
}
fn hide(s: &mut Session, p: &Value) -> Result<Value> {
    let id = selected(s, p)?;
    let mut pose = data(s, id)?;
    for (part, index) in joint_list(p)? {
        pose.joints_mut(part).and_then(|j| j.get_mut(index)).ok_or_else(|| bad("pose.hide", "joint missing"))?.enabled = false;
    }
    replace(s, id, pose)
}
fn gesture(s: &mut Session, p: &Value) -> Result<Value> {
    let id = selected(s, p)?;
    let mut pose = data(s, id)?;
    let joints = joint_list(p)?;
    let mode = p.get("mode").and_then(Value::as_str).ok_or_else(|| bad("pose.gesture", "missing mode"))?;
    let dx = p.get("dx").and_then(Value::as_f64).ok_or_else(|| bad("pose.gesture", "missing dx"))?;
    let dy = p.get("dy").and_then(Value::as_f64).ok_or_else(|| bad("pose.gesture", "missing dy"))?;
    pose.gesture(&joints, mode, vectorcraft_geom::Vec2::new(dx, dy)).map_err(|e| bad("pose.gesture", e))?;
    replace(s, id, pose)
}
fn mirror(s: &mut Session, p: &Value) -> Result<Value> {
    let id = selected(s, p)?;
    let mut pose = data(s, id)?;
    pose.mirror();
    replace(s, id, pose)
}
fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let mut poses = pose::json::import(p.get("data").ok_or_else(|| bad("pose.import", "missing data"))?).map_err(|e| bad("pose.import", e))?;
    let origin = s.doc()?.doc.artboards.first().map_or(Point::ZERO, |a| a.rect.origin());
    let frame = if let Some(value) = p.get("frame") {
        let values: [f64; 6] = serde_json::from_value(value.clone()).map_err(|e| bad("pose.import", e.to_string()))?;
        if !values.iter().all(|v| v.is_finite()) {
            return Err(bad("pose.import", "invalid frame"));
        }
        Affine::new(values)
    } else {
        Affine::translate(origin.to_vec2())
    };
    for pose in &mut poses {
        pose.frame = frame * pose.frame;
    }
    let ids = s.edit("Import OpenPose", move |doc, sel| {
        let mut ids = vec![];
        for pose in poses {
            ids.push(insert(doc, pose)?);
        }
        if ids.len() > 1 {
            let mut children = vec![];
            for id in &ids {
                children.push(doc.remove(*id)?);
            }
            let mut group = Node::group(doc.alloc_id(), children);
            group.name = Some("Poses".into());
            doc.insert(doc.default_layer(), usize::MAX, group)?;
        }
        sel.objects = ids.clone();
        Ok(ids)
    })?;
    s.doc_mut()?.isolation = None;
    Ok(json!({"ids":ids.iter().map(|id|id.0).collect::<Vec<_>>()}))
}
fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let state = s.doc()?;
    let ids = if let Some(ids) = p.get("ids") {
        serde_json::from_value::<Vec<NodeId>>(ids.clone()).map_err(|e| bad("pose.export", e.to_string()))?
    } else {
        state.selection.objects.clone()
    };
    let mut owners = std::collections::BTreeSet::new();
    let mut people = vec![];
    let rect = state.doc.artboards.first().map(|a| a.rect).unwrap_or_default();
    for id in ids {
        if let Some(owner) = pose::owner(&state.doc, id) {
            owners.insert(owner);
        } else if let Some(node) = state.doc.node(id) {
            node.walk(&mut |node| {
                if node.extras().pose.is_some() {
                    owners.insert(node.id);
                }
            });
        }
    }
    for id in owners {
        let mut pose = data(s, id)?;
        pose.frame = Affine::translate(-rect.origin().to_vec2()) * pose.frame;
        people.push(pose::json::person(&pose));
    }
    if people.is_empty() {
        return Err(bad("pose.export", "select Pose objects"));
    }
    Ok(json!({"version":1.3,"canvas_width":rect.width(),"canvas_height":rect.height(),"people":people}))
}
