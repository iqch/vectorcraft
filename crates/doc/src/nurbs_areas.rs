//! Editable NURBS partitions. Ordinary child paths/clips carry the derived appearance.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use vectorcraft_color::Paint;
use vectorcraft_geom::{Affine, PathData, Point};

use crate::nurbs_bridge::Bridge;
use crate::{Appearance, NodeId};

const MAX_RASTER_ALLOC: u64 = if cfg!(target_arch = "wasm32") { 512 << 20 } else { 2 << 30 };

pub use craft_nurbs::areas::{AreaAppearance, ImageResource, RasterResource};
impl AreaAppearance for Appearance {
    fn default_art() -> Self {
        Self::default_art()
    }
    fn transform_gradients(&mut self, xf: Affine) {
        Appearance::transform_gradients(self, xf);
    }
}
impl RasterResource for crate::ImageObject {
    fn key(&self) -> &str {
        &self.key
    }
    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    fn placement(&self) -> Affine {
        self.xf
    }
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
pub enum Material<I = crate::ImageObject> {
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

pub use craft_nurbs::areas::{MaterialRef, RasterAssignment};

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
#[serde(
    try_from = "Wire<A, I>",
    into = "Wire<A, I>",
    bound(
        serialize = "A: AreaAppearance + Serialize, I: RasterResource + Serialize",
        deserialize = "A: AreaAppearance + Deserialize<'de>, I: RasterResource + Deserialize<'de>"
    )
)]
pub struct Areas<A = Appearance, I = crate::ImageObject> {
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
            && !{
                let (w, h) = image.dimensions();
                raster_dimensions_valid(w, h)
            }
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

impl<I: Clone> Material<I> {
    pub fn to_shared(&self) -> craft_nurbs::areas::Material<I> {
        match self {
            Self::Paint { paint } => craft_nurbs::areas::Material::Paint { paint: paint.to_nurbs() },
            Self::Raster { image, paint, enabled } => {
                craft_nurbs::areas::Material::Raster { image: image.clone(), paint: paint.to_nurbs(), enabled: *enabled }
            }
        }
    }
    fn from_shared(value: &craft_nurbs::areas::Material<I>) -> Self {
        match value {
            craft_nurbs::areas::Material::Paint { paint } => Self::Paint { paint: Paint::from_nurbs(paint) },
            craft_nurbs::areas::Material::Raster { image, paint, enabled } => {
                Self::Raster { image: image.clone(), paint: Paint::from_nurbs(paint), enabled: *enabled }
            }
        }
    }
}
impl Area {
    fn to_shared(&self) -> craft_nurbs::areas::Area {
        craft_nurbs::areas::Area {
            rasters: self.rasters.clone(),
            fill_opacity: self.fill_opacity,
            fill_blend: self.fill_blend.to_nurbs(),
            id: self.id,
            seed: self.seed,
            outline: self.outline.to_nurbs(),
            material: self.material,
        }
    }
    fn from_shared(value: &craft_nurbs::areas::Area) -> Self {
        Self {
            rasters: value.rasters.clone(),
            fill_opacity: value.fill_opacity,
            fill_blend: Bridge::from_nurbs(&value.fill_blend),
            id: value.id,
            seed: value.seed,
            outline: PathData::from_nurbs(&value.outline),
            material: value.material,
        }
    }
}
impl<A: Clone, I: Clone> Areas<A, I> {
    fn to_shared(&self) -> craft_nurbs::areas::Areas<A, I> {
        craft_nurbs::areas::Areas {
            common_appearance: self.common_appearance.clone(),
            region_colors: self.region_colors,
            base: self.base,
            dividers: self.dividers.clone(),
            output: self.output,
            faces: self.faces.iter().map(Area::to_shared).collect(),
            materials: self.materials.iter().map(|(k, v)| (*k, v.to_shared())).collect(),
            frame: self.frame,
            next_material: self.next_material,
            problem: self.problem.clone(),
        }
    }
    fn from_shared(value: &craft_nurbs::areas::Areas<A, I>) -> Self {
        Self {
            common_appearance: value.common_appearance.clone(),
            region_colors: value.region_colors,
            base: value.base,
            dividers: value.dividers.clone(),
            output: value.output,
            faces: value.faces.iter().map(Area::from_shared).collect(),
            materials: value.materials.iter().map(|(k, v)| (*k, Material::from_shared(v))).collect(),
            frame: value.frame,
            next_material: value.next_material,
            problem: value.problem.clone(),
        }
    }
}
pub fn partition(
    host: &mut impl craft_nurbs::areas::AreaHost<crate::ImageObject>,
    owner: NodeId,
    target: &mut Areas,
    shapes: &[craft_nurbs::pathops::Shape],
) -> Result<(), String> {
    let mut shared = target.to_shared();
    craft_nurbs::areas::partition(host, owner, &mut shared, shapes)?;
    *target = Areas::from_shared(&shared);
    Ok(())
}
pub fn raster_cover(spec: &Areas, face: &Area, image: &crate::ImageObject) -> Result<Affine, String> {
    craft_nurbs::areas::raster_cover(&spec.to_shared(), &face.to_shared(), image)
}
