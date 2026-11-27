//! Editable NURBS partitions. Ordinary child paths/clips carry the derived appearance.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use vectorcraft_color::Paint;
use vectorcraft_geom::{Affine, PathData, Point};

use crate::{NodeId, model::Appearance};

const MAX_RASTER_ALLOC: u64 = if cfg!(target_arch = "wasm32") { 512 << 20 } else { 2 << 30 };

/// Host-specific raster metadata; pixels are resolved by the host, not stored in the model.
pub trait RasterResource: Clone {
    fn key(&self) -> &str;
    fn dimensions(&self) -> (u32, u32);
    fn placement(&self) -> Affine;
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageResource { pub key: String, pub width: u32, pub height: u32, pub xf: Affine }
impl RasterResource for ImageResource {
    fn key(&self) -> &str { &self.key }
    fn dimensions(&self) -> (u32, u32) { (self.width, self.height) }
    fn placement(&self) -> Affine { self.xf }
}
/// Host appearance adapter. Full VectorCraft styling stays in its document crate.
pub trait AreaAppearance: Clone {
    fn default_art() -> Self;
    fn transform_gradients(&mut self, xf: Affine);
}
impl AreaAppearance for Appearance {
    fn default_art() -> Self { Self::default() }
    fn transform_gradients(&mut self, xf: Affine) { Appearance::transform_gradients(self, xf); }
}
fn valid_image<I: RasterResource>(image: &I) -> bool {
    let (w, h) = image.dimensions();
    raster_dimensions_valid(w, h) && !image.key().is_empty() && image.placement().as_coeffs().iter().all(|v| v.is_finite())
}

pub const MAX_DIVIDERS: usize = 128;
pub const MAX_AREAS: usize = 512;
pub const MAX_MATERIALS: usize = 4096;

/// Raster fills reuse document image resources, so they share the ordinary
/// image decoder's RGBA budget rather than imposing a separate 16 MP limit.
pub fn raster_dimensions_valid(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && u64::from(width) * u64::from(height) <= MAX_RASTER_ALLOC / 4
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Material<I = ImageResource> {
    Paint {
        paint: Paint,
    },
    Raster {
        image: Box<I>,
        #[serde(default = "raster_paint_default")]
        paint: Paint,
        #[serde(default = "region_colors_default")]
        enabled: bool,
    },
}
fn raster_paint_default() -> Paint {
    Paint::solid(vectorcraft_color::Color::WHITE)
}
impl<I> Material<I> {
    /// The ordinary fill retained beneath an optional raster.
    pub fn color_paint(&self) -> &Paint {
        match self {
            Self::Paint { paint } | Self::Raster { paint, .. } => paint,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialRef {
    pub owner: NodeId,
    pub key: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RasterAssignment {
    /// Placement of the raster's pixels in the owner's local space before its user transform.
    pub frame: Affine,
    pub transform: Affine,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    #[serde(default)]
    pub rasters: BTreeMap<String, RasterAssignment>,
    #[serde(default = "opaque")]
    pub fill_opacity: f32,
    #[serde(default)]
    pub fill_blend: vectorcraft_color::BlendMode,
    pub id: NodeId,
    pub seed: Point,
    pub outline: PathData,
    pub material: MaterialRef,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Wire<A, I>", into = "Wire<A, I>", bound(serialize = "A: AreaAppearance + Serialize, I: RasterResource + Serialize", deserialize = "A: AreaAppearance + Deserialize<'de>, I: RasterResource + Deserialize<'de>"))]
pub struct Areas<A = Appearance, I = ImageResource> {
    pub common_appearance: A,
    pub region_colors: bool,
    pub base: NodeId,
    pub dividers: Vec<NodeId>,
    pub output: NodeId,
    pub faces: Vec<Area>,
    pub materials: BTreeMap<u64, Material<I>>,
    pub frame: Affine,
    pub next_material: u64,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(serialize = "A: Serialize, I: Serialize", deserialize = "A: AreaAppearance + Deserialize<'de>, I: Deserialize<'de>"))]
struct Wire<A, I> {
    #[serde(default = "A::default_art")]
    common_appearance: A,
    #[serde(default = "region_colors_default")]
    region_colors: bool,
    base: NodeId,
    dividers: Vec<NodeId>,
    output: NodeId,
    faces: Vec<Area>,
    materials: BTreeMap<u64, Material<I>>,
    frame: Affine,
    next_material: u64,
    problem: Option<String>,
}

impl<A: AreaAppearance, I: RasterResource> TryFrom<Wire<A, I>> for Areas<A, I> {
    type Error = String;
    fn try_from(w: Wire<A, I>) -> Result<Self, String> {
        let finite = |p: Point| p.is_finite() && p.x.abs() <= 1e100 && p.y.abs() <= 1e100;
        let points = w.faces.iter().flat_map(|f| &f.outline.subpaths).fold(0usize, |n, s| n.saturating_add(s.anchors.len()));
        if w.base.0 == 0
            || w.output.0 == 0
            || w.base == w.output
            || w.dividers.len() > MAX_DIVIDERS
            || w.faces.len() > MAX_AREAS
            || w.next_material == 0
            || w.materials.len() > MAX_MATERIALS
            || points > 65536
            || !w.frame.as_coeffs().iter().all(|v| v.is_finite())
            || w.dividers.iter().any(|id| id.0 == 0 || *id == w.base || *id == w.output)
            || w.faces.iter().any(|f| {
                f.rasters.len() > MAX_MATERIALS
                    || f.rasters.values().any(|r| !r.frame.as_coeffs().iter().chain(r.transform.as_coeffs().iter()).all(|v| v.is_finite()))
                    || !f.fill_opacity.is_finite()
                    || !(0.0..=1.0).contains(&f.fill_opacity)
                    || f.id.0 == 0
                    || f.material.owner.0 == 0
                    || f.material.key == 0
                    || !finite(f.seed)
                    || f.outline.subpaths.iter().flat_map(|s| &s.anchors).any(|a| !finite(a.p) || !finite(a.h_in) || !finite(a.h_out))
            })
            || w.materials.iter().any(|(key, material)| {
                *key == 0
                    || *key >= w.next_material
                    || matches!(material,
                Material::Raster { image, .. } if !valid_image(image.as_ref()))
            })
        {
            return Err("invalid or excessively complex NURBS areas".into());
        }
        let mut ids = std::collections::BTreeSet::new();
        if !w.dividers.iter().all(|id| ids.insert(*id)) {
            return Err("duplicate NURBS divider".into());
        }
        ids.clear();
        if !w.faces.iter().all(|face| ids.insert(face.id)) {
            return Err("duplicate NURBS area".into());
        }
        Ok(Self {
            common_appearance: w.common_appearance,
            region_colors: w.region_colors,
            base: w.base,
            dividers: w.dividers,
            output: w.output,
            faces: w.faces,
            materials: w.materials,
            frame: w.frame,
            next_material: w.next_material,
            problem: w.problem,
        })
    }
}

impl<A, I> From<Areas<A, I>> for Wire<A, I> {
    fn from(a: Areas<A, I>) -> Self {
        Self {
            common_appearance: a.common_appearance,
            region_colors: a.region_colors,
            base: a.base,
            dividers: a.dividers,
            output: a.output,
            faces: a.faces,
            materials: a.materials,
            frame: a.frame,
            next_material: a.next_material,
            problem: a.problem,
        }
    }
}

impl<A: AreaAppearance, I: RasterResource> Areas<A, I> {
    /// Retarget internal links of a copied subtree and preserve external material links.
    pub fn rename(&mut self, ids: &std::collections::HashMap<NodeId, NodeId>) {
        let renamed = |id| ids.get(&id).copied().unwrap_or(id);
        self.base = renamed(self.base);
        self.output = renamed(self.output);
        for id in &mut self.dividers {
            *id = renamed(*id);
        }
        for face in &mut self.faces {
            face.id = renamed(face.id);
            face.material.owner = renamed(face.material.owner);
        }
    }
    pub fn new(base: NodeId, dividers: Vec<NodeId>, output: NodeId) -> Self {
        Self {
            common_appearance: A::default_art(),
            region_colors: true,
            base,
            dividers,
            output,
            faces: vec![],
            materials: BTreeMap::new(),
            frame: Affine::IDENTITY,
            next_material: 1,
            problem: None,
        }
    }

    pub fn add_material(&mut self, material: Material<I>) -> Result<u64, String> {
        if let Material::Raster { image, .. } = &material
            && !{ let (w, h) = image.dimensions(); raster_dimensions_valid(w, h) }
        {
            return Err("raster dimensions exceed the document image memory limit".into());
        }
        if self.materials.len() >= MAX_MATERIALS {
            return Err("too many NURBS area materials".into());
        }
        let key = self.next_material;
        self.next_material = key.checked_add(1).ok_or("NURBS material ids exhausted")?;
        self.materials.insert(key, material);
        Ok(key)
    }

    /// Object transforms move anchors and the common placement frame, preserving material links.
    pub fn transform(&mut self, a: Affine) {
        self.common_appearance.transform_gradients(a);
        self.frame = a * self.frame;
        for face in &mut self.faces {
            face.seed = a * face.seed;
            face.outline.transform(a);
        }
    }
}
fn region_colors_default() -> bool {
    true
}
fn opaque() -> f32 {
    1.0
}

use vectorcraft_geom::{FillRule, Shape};
use vectorcraft_pathops as po;

fn candidates(old: &[Area], region: &po::Region, comparisons: &mut usize) -> Result<Vec<(usize, f64)>, String> {
    let anchored: Vec<_> = old.iter().enumerate().filter(|(_, f)| region.contains(f.seed)).map(|(i, _)| (i, 1.0)).collect();
    if anchored.len() == 1 {
        return Ok(anchored);
    }
    let mut result = vec![];
    for (index, previous) in old.iter().enumerate() {
        let Some(bounds) = region.path.bounds().zip(previous.outline.bounds()) else { continue };
        let overlap = bounds.0.intersect(bounds.1);
        if overlap.width() <= 0.0 || overlap.height() <= 0.0 {
            continue;
        }
        *comparisons = comparisons.saturating_add(1);
        if *comparisons > 4096 {
            return Err("area correspondence exceeds complexity limit".into());
        }
        let intersection = po::try_boolean(&region.path, FillRule::NonZero, &previous.outline, FillRule::NonZero, po::BoolOp::Intersect, 0.025)
            .map_err(|e| e.to_string())?;
        let area = intersection.to_bezpath().area().abs();
        if area > 1e-9 {
            result.push((index, area));
        }
    }
    result.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(result)
}

pub fn match_faces(old: &[Area], shapes: &[po::Shape]) -> Result<Vec<(po::Region, Vec<(usize, f64)>)>, String> {
    let (regions, _) = po::live_paint(shapes);
    let regions: Vec<_> = regions.into_iter().filter(|r| r.sources.contains(&0)).collect();
    if regions.len() > MAX_AREAS {
        return Err("too many resulting areas".into());
    }
    if regions.is_empty() {
        return Err("boundaries are degenerate or too complex to partition".into());
    }
    let mut comparisons = 0usize;
    let mut matched = vec![];
    for region in regions {
        let choices = candidates(old, &region, &mut comparisons)?;
        matched.push((region, choices));
    }
    // Resolve constrained matches first so a moving boundary does not steal a
    // neighbour's identity. Within a merge prefer the largest unused overlap.
    matched.sort_by(|a, b| {
        let count = |n: usize| if n == 0 { usize::MAX } else { n };
        count(a.1.len()).cmp(&count(b.1.len())).then_with(|| b.0.path.to_bezpath().area().abs().total_cmp(&a.0.path.to_bezpath().area().abs()))
    });
    Ok(matched)
}

/// Host ID allocation and material-link resolution. No document or GUI required.
pub trait AreaHost<I: RasterResource> {
    fn allocate_id(&mut self) -> Result<NodeId, String>;
    fn is_shared(&self, reference: MaterialRef) -> bool;
    fn external_material(&self, reference: MaterialRef) -> Option<Material<I>>;
}
/// Repartition and preserve stable face identity and material semantics. Commit only on success.
pub fn partition<A: AreaAppearance, I: RasterResource>(host: &mut impl AreaHost<I>, owner: NodeId, target: &mut Areas<A, I>, shapes: &[po::Shape]) -> Result<(), String> {
    let mut staged = target.clone();
    let spec = &mut staged;
    let old = spec.faces.clone();
    let matched = match_faces(&old, shapes)?;
    let mut used = std::collections::BTreeSet::new();
    let mut faces = vec![];
    for (region, choices) in matched {
        let center = region.path.bounds().map(|b| b.center()).filter(|p| region.contains(*p));
        let seed = center.or_else(|| po::interior_point(&region.path)).ok_or_else(|| "cannot locate an interior area point".to_string())?;
        let predecessor = choices
            .iter()
            .find(|(index, _)| old.get(*index).is_some_and(|f| !used.contains(&f.id)))
            .or_else(|| choices.first())
            .and_then(|(index, _)| old.get(*index));
        let (id, material, seed) = if let Some(previous) = predecessor {
            if used.insert(previous.id) {
                (previous.id, previous.material, if region.contains(previous.seed) { previous.seed } else { seed })
            } else {
                let reference = if host.is_shared(previous.material) {
                    previous.material
                } else {
                    let value = (if previous.material.owner == owner { spec.materials.get(&previous.material.key).cloned() } else { host.external_material(previous.material) }).ok_or("split material is missing")?;
                    MaterialRef { owner, key: spec.add_material(value)? }
                };
                (host.allocate_id()?, reference, seed)
            }
        } else {
            let template = spec.materials.values().next().cloned().unwrap_or(Material::Paint { paint: Paint::solid(vectorcraft_color::Color::WHITE) });
            let key = spec.add_material(template)?;
            (host.allocate_id()?, MaterialRef { owner, key }, seed)
        };
        faces.push(Area {
            rasters: predecessor.map(|f| f.rasters.clone()).unwrap_or_default(),
            fill_opacity: predecessor.map_or(1.0, |f| f.fill_opacity),
            fill_blend: predecessor.map_or(Default::default(), |f| f.fill_blend),
            id,
            seed,
            outline: region.path,
            material,
        });
    }
    let points = faces.iter().flat_map(|f| &f.outline.subpaths).fold(0usize, |n, s| n.saturating_add(s.anchors.len()));
    if points > 65536 {
        return Err("resulting area outlines exceed 65536 anchors".into());
    }
    spec.faces = faces;
    *target = staged;
    Ok(())
}

pub fn raster_cover<A, I: RasterResource>(spec: &Areas<A, I>, face: &Area, image: &I) -> Result<Affine, String> {
    if let Some(assignment) = face.rasters.get(image.key()) {
        return Ok(assignment.frame);
    }
    let inverse = spec.frame.inverse();
    if !inverse.as_coeffs().iter().all(|v| v.is_finite()) { return Err("area placement is singular".into()); }
    let bounds = face.outline.transformed(inverse).bounds().ok_or("empty raster area")?;
    let (width, height) = image.dimensions();
    if !raster_dimensions_valid(width, height) { return Err("invalid raster dimensions".into()); }
    let scale = (bounds.width() / f64::from(width)).max(bounds.height() / f64::from(height));
    if !scale.is_finite() || scale <= 0.0 {
        return Err("invalid raster area placement".into());
    }
    Ok(Affine::translate((bounds.center().x - f64::from(width) * scale * 0.5, bounds.center().y - f64::from(height) * scale * 0.5))
        * Affine::scale(scale))
}

pub fn outline(input: &(crate::NurbsPath, Affine, bool)) -> Result<PathData, String> {
    let mut bp = input.0.to_bezpath(0.025).map_err(|e| e.to_string())?;
    if input.2 {
        bp.close_path();
    }
    bp.apply_affine(input.1);
    Ok(PathData::from_bezpath(&bp))
}
