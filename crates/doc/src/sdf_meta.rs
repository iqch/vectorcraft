//! Editable 2D implicit compositions. The Pixar/RiBlobby compact kernel is applied
//! to signed distances from arbitrary closed contours, rather than ellipsoids.
//! Derived children are ordinary vector contours and a clipped gradient mesh.
use crate::{Appearance, Document, LiveShape, Node, NodeId, NodeKind};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use vectorcraft_geom::{Affine, PathData};

mod contours;
mod field;
pub use field::{Field, Input, Rendered, render};

pub const MAX_COMPONENTS: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Method {
    #[default]
    Pixar,
}

impl Method {
    pub fn label(self) -> &'static str {
        "Pixar / RiBlobby"
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub source: NodeId,
    pub weight: f64,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Wire", into = "Wire")]
pub struct Composition {
    pub method: Method,
    pub components: Vec<Component>,
    pub radius: f64,
    pub threshold: f64,
    pub detail: u16,
    pub frame: Affine,
    pub stroke: Appearance,
    pub output: NodeId,
    pub outline: NodeId,
    pub sources: NodeId,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    method: Method,
    components: Vec<Component>,
    radius: f64,
    threshold: f64,
    detail: u16,
    frame: Affine,
    stroke: Appearance,
    output: NodeId,
    outline: NodeId,
    sources: NodeId,
    #[serde(default)]
    problem: Option<String>,
}
impl Composition {
    pub fn validate(&self) -> Result<(), String> {
        if self.components.is_empty() || self.components.len() > MAX_COMPONENTS {
            return Err("Use 1..64 components".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        if self.components.iter().any(|c| c.source.0 == 0 || !seen.insert(c.source) || !c.weight.is_finite() || c.weight.abs() > 16.0) {
            return Err("Component ids must be distinct; weights must be finite and between -16 and 16".into());
        }
        if !self.radius.is_finite()
            || !(0.01..=1e6).contains(&self.radius)
            || !self.threshold.is_finite()
            || !(0.01..=16.0).contains(&self.threshold)
            || !(32..=256).contains(&self.detail)
        {
            return Err("Invalid influence radius, threshold or detail".into());
        }
        if !self.frame.as_coeffs().iter().all(|v| v.is_finite()) || !self.frame.inverse().as_coeffs().iter().all(|v| v.is_finite()) {
            return Err("Invalid composition placement".into());
        }
        if [self.output, self.outline, self.sources].iter().any(|id| id.0 == 0)
            || self.output == self.outline
            || self.output == self.sources
            || self.outline == self.sources
            || self.components.iter().any(|c| [self.output, self.outline, self.sources].contains(&c.source))
        {
            return Err("Invalid composition child references".into());
        }
        Ok(())
    }
    pub fn rename(&mut self, ids: &std::collections::HashMap<NodeId, NodeId>) {
        for id in [&mut self.output, &mut self.outline, &mut self.sources] {
            *id = ids.get(id).copied().unwrap_or(*id);
        }
        for c in &mut self.components {
            c.source = ids.get(&c.source).copied().unwrap_or(c.source);
        }
    }
}
impl TryFrom<Wire> for Composition {
    type Error = String;
    fn try_from(w: Wire) -> Result<Self, String> {
        let v = Self {
            method: w.method,
            components: w.components,
            radius: w.radius,
            threshold: w.threshold,
            detail: w.detail,
            frame: w.frame,
            stroke: w.stroke,
            output: w.output,
            outline: w.outline,
            sources: w.sources,
            problem: w.problem,
        };
        v.validate()?;
        Ok(v)
    }
}
impl From<Composition> for Wire {
    fn from(v: Composition) -> Self {
        Self {
            method: v.method,
            components: v.components,
            radius: v.radius,
            threshold: v.threshold,
            detail: v.detail,
            frame: v.frame,
            stroke: v.stroke,
            output: v.output,
            outline: v.outline,
            sources: v.sources,
            problem: v.problem,
        }
    }
}

/// Read the authored contour, deliberately excluding NURBS debris/render caches.
pub fn source_path(node: &Node) -> Result<PathData, String> {
    let mut path = match &node.kind {
        NodeKind::Path { live: Some(live), path, .. } => match &**live {
            LiveShape::Nurbs { curve, xf, preview, .. } => {
                if !curve.is_periodic() && !preview.is_closed() {
                    return Err("NURBS component must be closed".into());
                }
                let mut bp = curve.to_bezpath(0.025).map_err(|e| e.to_string())?;
                bp.close_path();
                bp.apply_affine(*xf);
                PathData::from_bezpath(&bp)
            }
            _ => path.clone(),
        },
        NodeKind::Path { path, .. } => path.clone(),
        _ => return Err("Components must be closed paths or native NURBS curves".into()),
    };
    if path.subpaths.is_empty() || path.subpaths.iter().any(|s| !s.closed || s.anchors.len() < 2) {
        return Err("Components must contain closed contours".into());
    }
    if path.subpaths.iter().map(|s| s.anchors.len()).sum::<usize>() > 8192 {
        return Err("Component contour is too complex".into());
    }
    // A malformed imported path must not turn field bounds into NaNs.
    let b = path.bounds().ok_or("Empty contour")?;
    if ![b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()) {
        return Err("Contour contains non-finite coordinates".into());
    }
    if b.width() <= 1e-12 || b.height() <= 1e-12 {
        return Err("Contour has zero area bounds".into());
    }
    path.subpaths.retain(|s| !s.anchors.is_empty());
    Ok(path)
}

fn same_path(a: &PathData, b: &PathData) -> bool {
    a.subpaths.len() == b.subpaths.len()
        && a.subpaths.iter().zip(&b.subpaths).all(|(a, b)| {
            a.closed == b.closed
                && a.anchors.len() == b.anchors.len()
                && a.anchors
                    .iter()
                    .zip(&b.anchors)
                    .all(|(a, b)| a.p.distance(b.p) < 1e-7 && a.h_in.distance(b.h_in) < 1e-7 && a.h_out.distance(b.h_out) < 1e-7)
        })
}

fn inputs_changed(before: &Document, doc: &Document, old: &Composition, new: &Composition) -> bool {
    for c in &new.components {
        if !c.enabled || c.weight == 0.0 {
            continue;
        }
        let (Some(a), Some(b)) = (before.node_arc(c.source), doc.node_arc(c.source)) else {
            return true;
        };
        if Arc::ptr_eq(a, b) && old.frame == new.frame {
            continue;
        }
        let even_odd = |n: &Node| matches!(&n.kind, NodeKind::Path { rule: vectorcraft_geom::FillRule::EvenOdd, .. });
        if even_odd(a) != even_odd(b) {
            return true;
        }
        if a.visible != b.visible || (c.weight > 0.0 && (a.opacity != b.opacity || a.appearance.fill() != b.appearance.fill())) {
            return true;
        }
        match (source_path(a), source_path(b)) {
            (Ok(a), Ok(b)) => {
                if !same_path(&a.transformed(old.frame.inverse()), &b.transformed(new.frame.inverse())) {
                    return true;
                }
            }
            (Err(a), Err(b)) if a == b => {}
            _ => return true,
        }
    }
    false
}

pub fn refresh(before: &Document, doc: &mut Document) -> Result<(), String> {
    let mut ids = Vec::new();
    doc.walk(|n| {
        if n.extras().sdf_meta.is_some() {
            ids.push(n.id);
        }
    });
    for id in ids {
        let Some(mut spec) = doc.node(id).and_then(|n| n.extras().sdf_meta.as_deref()).cloned() else {
            continue;
        };
        // Ordinary stroke commands on the container feed its one generated contour.
        if let Some(n) = doc.node(id).filter(|n| !n.appearance.items.is_empty()) {
            let strokes: Vec<_> = n.appearance.items.iter().filter(|i| !i.is_fill()).cloned().collect();
            if !strokes.is_empty() {
                spec.stroke.items = strokes;
            }
            if let Some(n) = doc.node_mut(id) {
                n.appearance.items.clear();
            }
        }
        let old = before.node(id).and_then(|n| n.extras().sdf_meta.as_deref());
        // Swatches and standard appearance commands may edit the generated
        // contour directly. Adopt those edits unless this command set its style.
        if let Some(old) = old.filter(|old| old.stroke == spec.stroke) {
            if let (Some(a), Some(b)) = (before.node(old.outline), doc.node(spec.outline)) {
                if a.appearance != b.appearance {
                    spec.stroke = (*b.appearance).clone();
                    spec.stroke.items.retain(|i| !i.is_fill());
                }
            }
        }
        let dirty = old.is_none_or(|old| {
            old.components != spec.components
                || old.method != spec.method
                || old.radius != spec.radius
                || old.threshold != spec.threshold
                || old.detail != spec.detail
                || inputs_changed(before, doc, old, &spec)
        });
        if dirty {
            match render(doc, &spec) {
                Ok(value) => {
                    write_output(doc, &spec, value)?;
                    spec.problem = None;
                }
                Err(error) => {
                    spec.problem = Some(error);
                    if let Some(n) = doc.node_mut(spec.output) {
                        n.kind = NodeKind::Group { clip: false, children: vec![] };
                    }
                    if let Some(n) = doc.node_mut(spec.outline) {
                        if let NodeKind::Path { path, .. } = &mut n.kind {
                            *path = PathData::default();
                        }
                    }
                }
            }
        }
        if let Some(n) = doc.node(spec.outline).filter(|n| *n.appearance != spec.stroke) {
            let target = n.id;
            if let Some(n) = doc.node_mut(target) {
                n.appearance = spec.stroke.clone().into();
            }
        }
        if doc.node(id).and_then(|n| n.extras().sdf_meta.as_deref()) != Some(&spec) {
            if let Some(n) = doc.node_mut(id) {
                n.extras_mut().sdf_meta = Some(Box::new(spec));
            }
        }
    }
    Ok(())
}

fn write_output(doc: &mut Document, spec: &Composition, mut value: Rendered) -> Result<(), String> {
    value.outline.transform(spec.frame);
    value.mesh.transform(spec.frame);
    let previous: Vec<_> = doc.node(spec.output).and_then(Node::children).into_iter().flatten().map(|n| n.id).collect();
    let clip_id = previous.first().copied().unwrap_or_else(|| doc.alloc_id());
    let mesh_id = previous.get(1).copied().unwrap_or_else(|| doc.alloc_id());
    let mut clip = Node::path(clip_id, value.outline.clone(), Appearance::default());
    if let NodeKind::Path { clipping, rule, .. } = &mut clip.kind {
        *clipping = true;
        *rule = vectorcraft_geom::FillRule::EvenOdd;
    }
    let mesh = Node::new(mesh_id, NodeKind::Mesh(value.mesh));
    let output = doc.node_mut(spec.output).ok_or("Composition output is missing")?;
    output.kind = NodeKind::Group { clip: true, children: vec![Arc::new(clip), Arc::new(mesh)] };
    let n = doc.node_mut(spec.outline).ok_or("Composition outline is missing")?;
    n.kind = NodeKind::Path { path: value.outline, live: None, rule: vectorcraft_geom::FillRule::EvenOdd, clipping: false, guide: false };
    n.appearance = spec.stroke.clone().into();
    Ok(())
}

#[cfg(test)]
mod tests;
