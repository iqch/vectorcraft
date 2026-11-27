//! Commands for signed, source-linked contour metaballs.
use super::{CommandSpec, Result, Session, bad, cmd, has_doc, id_param};
use serde_json::{Value, json};
use std::sync::Arc;
use vectorcraft_color::{Color, Paint};
use vectorcraft_doc::{
    Appearance, Node, NodeId, NodeKind,
    sdf_meta::{Component, Composition, MAX_COMPONENTS, Method, source_path},
};
use vectorcraft_geom::Affine;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "sdf.meta.create",
            "Create SDF Meta Composition",
            ["Object", "NURBS"],
            None,
            "{name?: string, ids?:[id...],weights?:[number...],radius?:number,threshold?:number,detail?:integer,method?:pixar} -> {id}; compose selected closed contours; NURBS debris are ignored",
            has_doc,
            create
        ),
        cmd!(query "sdf.meta.get","Read SDF Meta Composition",[],None,"{id?} -> composition",has_doc,get),
        cmd!(
            "sdf.meta.set",
            "Edit SDF Meta Composition",
            [],
            None,
            "{id?,components?:[{source,weight,enabled}...],radius?:number,threshold?:number,detail?:integer,method?:pixar,strokeColor?:hex,strokeWidth?:number,name?:string,visible?:bool} -> composition",
            has_doc,
            set
        ),
        cmd!(
            "sdf.meta.components",
            "Edit SDF Meta Components",
            [],
            None,
            "{id?,add?:[id...],remove?:[id...]} -> composition; explicitly add closed contours or release sources from composition",
            has_doc,
            components
        ),
    ]
}

pub fn owner(s: &Session, p: &Value, c: &str) -> Result<NodeId> {
    let st = s.doc()?;
    if p.get("id").is_some() && id_param(p, "id").is_none() {
        return Err(bad(c, "Invalid composition id"));
    }
    let starts = id_param(p, "id").map(|id| vec![id]).unwrap_or_else(|| st.selection.objects.clone());
    for start in starts {
        let mut id = Some(start);
        for _ in 0..256 {
            let Some(current) = id else {
                break;
            };
            if st.doc.node(current).is_some_and(|n| n.extras().sdf_meta.is_some()) {
                return Ok(current);
            }
            id = st.doc.parent_of(current);
        }
    }
    Err(bad(c, "Select an SDF Meta composition"))
}
fn ids(p: &Value, key: &str, c: &str) -> Result<Vec<NodeId>> {
    let Some(v) = p.get(key) else {
        return Ok(vec![]);
    };
    let values = v.as_array().filter(|v| v.len() <= MAX_COMPONENTS).ok_or_else(|| bad(c, "Expected at most 64 source ids"))?;
    let mut seen = std::collections::BTreeSet::new();
    values
        .iter()
        .map(|v| v.as_u64().filter(|v| *v > 0).map(NodeId).filter(|v| seen.insert(*v)).ok_or_else(|| bad(c, "Source ids must be valid and distinct")))
        .collect()
}
fn recipe(s: &Session, id: NodeId, c: &str) -> Result<Composition> {
    s.doc()?.doc.node(id).and_then(|n| n.extras().sdf_meta.as_deref()).cloned().ok_or_else(|| bad(c, "Composition is missing"))
}
fn source_available(s: &Session, id: NodeId, c: &str) -> Result<()> {
    let st = s.doc()?;
    let n = st.doc.node(id).ok_or_else(|| bad(c, "Source is missing"))?;
    source_path(n).map_err(|e| bad(c, e))?;
    if !st.doc.is_editable(id) {
        return Err(bad(c, "Source is hidden or locked"));
    }
    if st.doc.ancestry(id).is_some_and(|v| {
        v.iter().any(|v| {
            *v != id
                && st
                    .doc
                    .node(*v)
                    .is_some_and(|n| n.extras().sdf_meta.is_some() || n.extras().nurbs_areas.is_some() || n.extras().nurbs_debris.is_some())
        })
    }) {
        return Err(bad(c, "Release the source from its current construction first"));
    }
    Ok(())
}
fn number(p: &Value, key: &str, default: f64, c: &str) -> Result<f64> {
    p.get(key).map_or(Ok(default), |v| v.as_f64().filter(|v| v.is_finite()).ok_or_else(|| bad(c, format!("{key} must be finite"))))
}
fn update(spec: &mut Composition, p: &Value, c: &str) -> Result<()> {
    spec.radius = number(p, "radius", spec.radius, c)?;
    spec.threshold = number(p, "threshold", spec.threshold, c)?;
    if let Some(v) = p.get("detail") {
        spec.detail = v.as_u64().and_then(|v| u16::try_from(v).ok()).ok_or_else(|| bad(c, "detail must be an integer"))?;
    }
    if let Some(v) = p.get("method") {
        spec.method = serde_json::from_value(v.clone()).map_err(|_| bad(c, "Unknown composition method; currently available: pixar"))?;
    }
    if let Some(v) = p.get("strokeColor") {
        let color = v.as_str().and_then(Color::from_hex).ok_or_else(|| bad(c, "Invalid stroke color"))?;
        spec.stroke.set_stroke(Paint::solid(color));
    }
    if p.get("strokeWidth").is_some() {
        let width = number(p, "strokeWidth", spec.stroke.stroke_width(), c)?;
        if !(0.0..=10000.0).contains(&width) {
            return Err(bad(c, "Invalid stroke width"));
        }
        if spec.stroke.stroke().is_none() {
            spec.stroke.set_stroke(Paint::solid(Color::BLACK));
        }
        if let Some(stroke) = spec.stroke.stroke_mut() {
            stroke.width = width;
        }
    }
    spec.validate().map_err(|e| bad(c, e))
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let name = crate::cmd::create::object_name(p, "name", "sdf.meta.create")?;
    let c = "sdf.meta.create";
    let selected = if p.get("ids").is_some() { ids(p, "ids", c)? } else { s.doc()?.selection.objects.clone() };
    if selected.is_empty() || selected.len() > MAX_COMPONENTS {
        return Err(bad(c, "Select 1..64 closed contours"));
    }
    for id in &selected {
        source_available(s, *id, c)?;
    }
    let weights: Vec<f64> = match p.get("weights") {
        None => vec![1.0; selected.len()],
        Some(v) => v
            .as_array()
            .filter(|v| v.len() == selected.len())
            .ok_or_else(|| bad(c, "One weight per source is required"))?
            .iter()
            .map(|v| v.as_f64().filter(|v| v.is_finite() && v.abs() <= 16.0).ok_or_else(|| bad(c, "Weights must be between -16 and 16")))
            .collect::<Result<_>>()?,
    };
    let first = *selected.first().ok_or_else(|| bad(c, "No source"))?;
    let st = s.doc()?;
    let parent = st.doc.parent_of(first);
    let mut stroke = (*st.doc.node(first).ok_or_else(|| bad(c, "Source is missing"))?.appearance).clone();
    stroke.items.retain(|i| !i.is_fill());
    stroke.effects.clear();
    let bounds = selected
        .iter()
        .filter_map(|id| st.doc.node(*id).and_then(|n| source_path(n).ok()).and_then(|p| p.bounds()))
        .reduce(|a, b| a.union(b))
        .ok_or_else(|| bad(c, "Empty contours"))?;
    let radius = (bounds.width().max(bounds.height()) * 0.12).clamp(0.01, 1e6);
    let id = s.edit("Create SDF Meta Composition", move |doc, sel| {
        let id = doc.alloc_id();
        let output = doc.alloc_id();
        let outline = doc.alloc_id();
        let sources = doc.alloc_id();
        let mut empty = Node::path(doc.alloc_id(), Default::default(), Appearance::default());
        if let NodeKind::Path { clipping, .. } = &mut empty.kind {
            *clipping = true;
        }
        let mut children = vec![Arc::new(empty)];
        for source in &selected {
            children.push(doc.remove(*source)?);
        }
        let source_group = Node::new(sources, NodeKind::Group { clip: true, children });
        let mut spec = Composition {
            method: Method::Pixar,
            components: selected.iter().zip(weights).map(|(source, weight)| Component { source: *source, weight, enabled: true }).collect(),
            radius,
            threshold: 0.5,
            detail: 128,
            frame: Affine::IDENTITY,
            stroke,
            output,
            outline,
            sources,
            problem: None,
        };
        update(&mut spec, p, c)?;
        let mut node = Node::group(
            id,
            vec![
                Arc::new(Node::group(output, vec![])),
                Arc::new(Node::path(outline, Default::default(), Appearance::default())),
                Arc::new(source_group),
            ],
        );
        node.name = Some(name.unwrap_or_else(|| "SDF Meta".into()));
        node.extras_mut().sdf_meta = Some(Box::new(spec));
        doc.insert(parent, usize::MAX, node)?;
        sel.set([id]);
        Ok(id)
    })?;
    get(s, &json!({"id":id.0}))
}
fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let id = owner(s, p, "sdf.meta.get")?;
    let spec = recipe(s, id, "sdf.meta.get")?;
    let mut value = serde_json::to_value(&spec).map_err(|e| bad("sdf.meta.get", e.to_string()))?;
    value["id"] = json!(id.0);
    value["name"] = json!(s.doc()?.doc.node(id).and_then(|n| n.name.clone()));
    Ok(value)
}
fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let c = "sdf.meta.set";
    let id = owner(s, p, c)?;
    if !s.doc()?.doc.is_editable(id) && p.get("visible") != Some(&Value::Bool(true)) {
        return Err(bad(c, "Composition is hidden or locked"));
    }
    let mut spec = recipe(s, id, c)?;
    if let Some(v) = p.get("components") {
        let components: Vec<Component> = serde_json::from_value(v.clone()).map_err(|e| bad(c, e.to_string()))?;
        if components.len() != spec.components.len() || components.iter().zip(&spec.components).any(|(a, b)| a.source != b.source) {
            return Err(bad(c, "Use sdf.meta.components to change membership"));
        }
        spec.components = components;
    }
    update(&mut spec, p, c)?;
    let name = p.get("name").map(|v| v.as_str().filter(|v| v.len() <= 256).map(str::to_string).ok_or_else(|| bad(c, "Invalid name"))).transpose()?;
    let visible = p.get("visible").map(|v| v.as_bool().ok_or_else(|| bad(c, "visible must be boolean"))).transpose()?;
    s.edit("Edit SDF Meta Composition", move |doc, _| {
        let n = doc.node_mut(id).ok_or_else(|| bad(c, "Composition is missing"))?;
        n.extras_mut().sdf_meta = Some(Box::new(spec));
        if let Some(name) = name {
            n.name = Some(name);
        }
        if let Some(visible) = visible {
            n.visible = visible;
        }
        Ok(())
    })?;
    get(s, &json!({"id":id.0}))
}
fn components(s: &mut Session, p: &Value) -> Result<Value> {
    let c = "sdf.meta.components";
    let id = owner(s, p, c)?;
    if !s.doc()?.doc.is_editable(id) {
        return Err(bad(c, "Composition is hidden or locked"));
    }
    let mut spec = recipe(s, id, c)?;
    let add = ids(p, "add", c)?;
    let remove = ids(p, "remove", c)?;
    if add.iter().any(|v| spec.components.iter().any(|a| a.source == *v) || remove.contains(v))
        || remove.iter().any(|v| !spec.components.iter().any(|a| a.source == *v))
        || spec.components.len().saturating_sub(remove.len()) + add.len() > MAX_COMPONENTS
        || spec.components.len() + add.len() <= remove.len()
    {
        return Err(bad(c, "Invalid component membership change"));
    }
    for source in &add {
        source_available(s, *source, c)?;
    }
    let parent = s.doc()?.doc.parent_of(id);
    s.edit("Edit SDF Meta Components", move |doc, _| {
        for source in remove {
            if doc.node(source).is_some() {
                let node = doc.remove(source)?;
                doc.insert(parent, usize::MAX, (*node).clone())?;
            }
            spec.components.retain(|v| v.source != source);
        }
        for source in add {
            let node = doc.remove(source)?;
            doc.insert(Some(spec.sources), usize::MAX, (*node).clone())?;
            spec.components.push(Component { source, weight: 1.0, enabled: true });
        }
        spec.validate().map_err(|e| bad(c, e))?;
        doc.node_mut(id).ok_or_else(|| bad(c, "Composition is missing"))?.extras_mut().sdf_meta = Some(Box::new(spec));
        Ok(())
    })?;
    get(s, &json!({"id":id.0}))
}
