//! Shared IDs and rendering data. NodeId is an opaque host-assigned u64, not a document dependency.
use serde::{Deserialize, Serialize};
use vectorcraft_color::{Color, Paint};
use vectorcraft_geom::{Affine, Point, PathData};

/// Stable per-document object id. Never reused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u64);

impl std::fmt::Display for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// One tessellated piece of a mesh: a small quad, its colour at the centre, and its colour and
/// opacity at each corner (in `pts` order), which a renderer shades between so neighbouring quads
/// meet without a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshQuad {
    pub pts: [Point; 4],
    pub color: Color,
    pub opacity: f32,
    pub corners: [(Color, f32); 4],
}

/// Minimal stroke geometry needed by the shared strip builder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StrokeStyle {
    pub paint: Paint,
    pub width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f64,
}
impl StrokeStyle {
    pub fn new(paint: Paint, width: f64) -> Self {
        Self { paint, width, cap: LineCap::Butt, join: LineJoin::Miter, miter_limit: 10.0 }
    }
}
/// Borrow the relevant stroke parameters without requiring a host appearance type.
pub trait StrokeSource {
    fn stroke_style(&self) -> StrokeStyle;
}
impl StrokeSource for StrokeStyle {
    fn stroke_style(&self) -> StrokeStyle { self.clone() }
}

/// Minimal standalone appearance; hosts can keep their richer appearance through AreaAppearance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Appearance {
    pub fill: Paint,
    pub stroke: StrokeStyle,
}
impl Default for Appearance {
    fn default() -> Self { Self { fill: Paint::solid(Color::WHITE), stroke: StrokeStyle::new(Paint::None, 0.0) } }
}
impl Appearance {
    pub fn transform_gradients(&mut self, xf: Affine) {
        for p in [&mut self.fill, &mut self.stroke.paint] {
            if let Paint::Gradient(g) = p { g.transform(xf); }
        }
    }
}

/// Native curve including placement and optional colored stroke; no derived preview is persisted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub path: crate::NurbsPath,
    pub xf: Affine,
    pub appearance: Appearance,
    #[serde(default)]
    pub colored: Option<crate::colored::ColorStroke>,
    #[serde(default = "opaque")]
    pub opacity: f32,
    #[serde(default = "visible")]
    pub visible: bool,
}
fn opaque() -> f32 { 1.0 }
fn visible() -> bool { true }
/// Arbitrary vector source for SDF Meta (not necessarily a NURBS contour).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathSource {
    pub path: PathData,
    pub xf: Affine,
    pub paint: Paint,
    pub even_odd: bool,
    #[serde(default = "opaque")]
    pub opacity: f32,
    #[serde(default = "visible")]
    pub visible: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegionObject {
    pub region: crate::region::Region,
    pub paint: Paint,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "camelCase")]
pub enum Object {
    Curve(Curve),
    Region(RegionObject),
    Path(PathSource),
    Areas(crate::areas::Areas),
    SdfMeta(crate::sdf_meta::Composition),
}
/// The envelope version is separate from the host document version.
pub const SCHEMA_VERSION: u32 = 1;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ObjectSetWire", into = "ObjectSetWire")]
pub struct ObjectSet {
    pub objects: std::collections::BTreeMap<NodeId, Object>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectSetWire {
    version: u32,
    objects: std::collections::BTreeMap<NodeId, Object>,
}
impl TryFrom<ObjectSetWire> for ObjectSet {
    type Error = String;
    fn try_from(w: ObjectSetWire) -> Result<Self, String> {
        if w.version != SCHEMA_VERSION { return Err("unsupported NURBS object schema".into()); }
        if w.objects.keys().any(|id| id.0 == 0) { return Err("invalid object ID".into()); }
        Ok(Self { objects: w.objects })
    }
}
impl From<ObjectSet> for ObjectSetWire {
    fn from(value: ObjectSet) -> Self { Self { version: SCHEMA_VERSION, objects: value.objects } }
}
impl crate::region::Sources for ObjectSet {
    fn periodic_curve(&self, id: NodeId) -> Option<(&crate::NurbsPath, Affine)> {
        let Object::Curve(c) = self.objects.get(&id)? else { return None; };
        (c.path.is_periodic() && c.xf.as_coeffs().iter().all(|v| v.is_finite())).then_some((&c.path, c.xf))
    }
}

impl ObjectSet {
    /// Resolve a closed native NURBS or arbitrary path for SDF Meta. Other object kinds
    /// require an explicit host conversion to a closed vector contour.
    pub fn meta_source(&self, id: NodeId) -> Result<Option<crate::sdf_meta::Source>, String> {
        use crate::sdf_meta::Source;
        match self.objects.get(&id).ok_or_else(|| format!("missing source {id}"))? {
            Object::Curve(c) => {
                if !c.visible { return Ok(None); }
                if !c.path.is_periodic() { return Err("SDF Meta NURBS source must be periodic".into()); }
                let mut path = c.path.to_bezpath(0.025).map_err(|e| e.to_string())?;
                path.close_path();
                path.apply_affine(c.xf);
                Ok(Some(Source { path: PathData::from_bezpath(&path), paint: c.appearance.fill.clone(), opacity: c.opacity, even_odd: false }))
            }
            Object::Path(p) => {
                if !p.visible { return Ok(None); }
                Ok(Some(Source { path: p.path.transformed(p.xf), paint: p.paint.clone(), opacity: p.opacity, even_odd: p.even_odd }))
            }
            _ => Err("SDF Meta source is not a native curve or closed vector path".into()),
        }
    }
    /// Resolve base and divider curves to the exact pathops input used by VectorCraft.
    pub fn area_inputs(&self, spec: &crate::areas::Areas) -> Result<Vec<vectorcraft_pathops::Shape>, String> {
        let mut shapes = Vec::new();
        for (index, id) in std::iter::once(spec.base).chain(spec.dividers.iter().copied()).enumerate() {
            let Some(Object::Curve(c)) = self.objects.get(&id) else { return Err(format!("missing native area curve {id}")); };
            if index == 0 && !c.path.is_periodic() { return Err("area base must be closed".into()); }
            if index != 0 && !c.visible { continue; }
            let bare = c.path.clone().with_pastes(vec![]).map_err(|e| e.to_string())?;
            let path = crate::areas::outline(&(bare, c.xf, c.path.is_periodic()))?;
            shapes.push(vectorcraft_pathops::Shape::new(path, vectorcraft_geom::FillRule::NonZero, id.0));
        }
        Ok(shapes)
    }
}
