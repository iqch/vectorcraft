//! Editable 2D implicit compositions. The Pixar/RiBlobby compact kernel is applied
//! to signed distances from arbitrary closed contours, rather than ellipsoids.
//! Derived children are ordinary vector contours and a clipped gradient mesh.
use crate::nurbs_bridge::{self, Bridge};
use crate::{Appearance, Document, LiveShape, Node, NodeKind};
use std::sync::Arc;
use vectorcraft_geom::PathData;

pub use craft_nurbs::sdf_meta::{Component, Field, Input, MAX_COMPONENTS, Method};
pub type Composition = craft_nurbs::sdf_meta::Composition<Appearance>;
pub struct Rendered {
    pub outline: PathData,
    pub mesh: crate::GradientMesh,
}
pub fn render(doc: &Document, spec: &Composition) -> Result<Rendered, String> {
    let result = nurbs_bridge::with_cms(|| {
        craft_nurbs::sdf_meta::render(spec, |id| {
            let node = doc.node(id).ok_or_else(|| format!("Component {id} is missing"))?;
            if !node.visible {
                return Ok(None);
            }
            // Negative components do not contribute paint (resolved by the shared renderer).
            Ok(Some(craft_nurbs::sdf_meta::Source {
                path: source_path(node)?.to_nurbs(),
                paint: node.appearance.fill_paint().to_nurbs(),
                opacity: node.opacity * node.appearance.fill().map_or(1.0, |f| f.opacity),
                even_odd: matches!(&node.kind, NodeKind::Path { rule: vectorcraft_geom::FillRule::EvenOdd, .. }),
            }))
        })
    })?;
    let mesh = crate::GradientMesh {
        rows: result.mesh.rows,
        cols: result.mesh.cols,
        points: result
            .mesh
            .points
            .into_iter()
            .map(|p| crate::live::MeshPoint { p: p.p, color: vectorcraft_color::Color::from_nurbs(&p.color), opacity: p.opacity, handles: p.handles })
            .collect(),
    };
    Ok(Rendered { outline: PathData::from_nurbs(&result.outline), mesh })
}

pub fn source_path(node: &Node) -> Result<PathData, String> {
    let path = match &node.kind {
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
    craft_nurbs::sdf_meta::validate_path(path.to_nurbs()).map(|p| PathData::from_nurbs(&p))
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
