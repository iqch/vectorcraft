//! Editable NURBS partitions. Ordinary child paths/clips carry the derived appearance.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use vectorcraft_color::Paint;
use vectorcraft_geom::{Affine, PathData, Point};

use crate::{ImageObject, NodeId};

pub const MAX_DIVIDERS: usize = 128;
pub const MAX_AREAS: usize = 512;
pub const MAX_MATERIALS: usize = 4096;

/// Raster fills reuse document image resources, so they share the ordinary
/// image decoder's RGBA budget rather than imposing a separate 16 MP limit.
pub fn raster_dimensions_valid(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && u64::from(width) * u64::from(height) <= crate::MAX_RASTER_ALLOC / 4
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Material {
    Paint {
        paint: Paint,
    },
    Raster {
        image: Box<ImageObject>,
        #[serde(default = "raster_paint_default")]
        paint: Paint,
        #[serde(default = "region_colors_default")]
        enabled: bool,
    },
}
fn raster_paint_default() -> Paint {
    Paint::solid(vectorcraft_color::Color::WHITE)
}
impl Material {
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
#[serde(try_from = "Wire", into = "Wire")]
pub struct Areas {
    pub common_appearance: crate::Appearance,
    pub region_colors: bool,
    pub base: NodeId,
    pub dividers: Vec<NodeId>,
    pub output: NodeId,
    pub faces: Vec<Area>,
    pub materials: BTreeMap<u64, Material>,
    pub frame: Affine,
    pub next_material: u64,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    #[serde(default = "crate::Appearance::default_art")]
    common_appearance: crate::Appearance,
    #[serde(default = "region_colors_default")]
    region_colors: bool,
    base: NodeId,
    dividers: Vec<NodeId>,
    output: NodeId,
    faces: Vec<Area>,
    materials: BTreeMap<u64, Material>,
    frame: Affine,
    next_material: u64,
    problem: Option<String>,
}

impl TryFrom<Wire> for Areas {
    type Error = String;
    fn try_from(w: Wire) -> Result<Self, String> {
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
                Material::Raster { image, .. } if !raster_dimensions_valid(image.width, image.height) || image.key.is_empty()
                    || !image.xf.as_coeffs().iter().all(|v| v.is_finite()))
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

impl From<Areas> for Wire {
    fn from(a: Areas) -> Self {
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

impl Areas {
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
            common_appearance: crate::Appearance::default_art(),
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

    pub fn add_material(&mut self, material: Material) -> Result<u64, String> {
        if let Material::Raster { image, .. } = &material
            && !raster_dimensions_valid(image.width, image.height)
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
