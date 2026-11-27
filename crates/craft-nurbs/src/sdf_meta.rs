//! Native SDF Meta compositions, field preparation and contour extraction.
use crate::{NodeId, model::Appearance};
use serde::{Deserialize, Serialize};
use vectorcraft_geom::{Affine, PathData};
mod contours;
mod field;
pub use field::{Field, Input, Rendered, Source, render};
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
#[serde(try_from = "Wire<A>", into = "Wire<A>", bound(serialize = "A: Clone + Serialize", deserialize = "A: Deserialize<'de>"))]
pub struct Composition<A = Appearance> {
    pub method: Method,
    pub components: Vec<Component>,
    pub radius: f64,
    pub threshold: f64,
    pub detail: u16,
    pub frame: Affine,
    pub stroke: A,
    pub output: NodeId,
    pub outline: NodeId,
    pub sources: NodeId,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire<A> {
    method: Method,
    components: Vec<Component>,
    radius: f64,
    threshold: f64,
    detail: u16,
    frame: Affine,
    stroke: A,
    output: NodeId,
    outline: NodeId,
    sources: NodeId,
    #[serde(default)]
    problem: Option<String>,
}
impl<A> Composition<A> {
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
impl<A> TryFrom<Wire<A>> for Composition<A> {
    type Error = String;
    fn try_from(w: Wire<A>) -> Result<Self, String> {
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
impl<A> From<Composition<A>> for Wire<A> {
    fn from(v: Composition<A>) -> Self {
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
pub fn validate_path(mut path: PathData) -> Result<PathData, String> {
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
