//! VectorCraft colored-stroke data and preparation adapter.
use crate::nurbs_bridge::{self, Bridge};
pub use craft_nurbs::colored::{ColorMode, Domain, Profile};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StrokeWire", into = "StrokeWire")]
pub struct ColorStroke {
    pub interpolation: ColorMode,
    pub width_domain: Domain,
    pub offset_domain: Domain,
    pub gradient_domain: Domain,
    pub width: Profile,
    pub offset: Profile,
    pub offset_amount: f64,
    pub opacity: Profile,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct StrokeWire {
    interpolation: ColorMode,
    width_domain: Domain,
    offset_domain: Domain,
    gradient_domain: Domain,
    width: Profile,
    offset: Profile,
    offset_amount: f64,
    opacity: Profile,
}
impl Default for StrokeWire {
    fn default() -> Self {
        Self {
            interpolation: ColorMode::Rgb,
            width_domain: Domain::Parameter,
            offset_domain: Domain::Parameter,
            gradient_domain: Domain::Length,
            width: Profile::constant(1.0),
            offset: Profile::constant(0.0),
            offset_amount: 0.0,
            opacity: Profile::constant(1.0),
        }
    }
}
impl Default for ColorStroke {
    fn default() -> Self {
        StrokeWire::default().into_unchecked()
    }
}
impl StrokeWire {
    fn into_unchecked(self) -> ColorStroke {
        ColorStroke {
            interpolation: self.interpolation,
            width_domain: self.width_domain,
            offset_domain: self.offset_domain,
            gradient_domain: self.gradient_domain,
            width: self.width,
            offset: self.offset,
            offset_amount: self.offset_amount,
            opacity: self.opacity,
        }
    }
}
impl TryFrom<StrokeWire> for ColorStroke {
    type Error = String;
    fn try_from(w: StrokeWire) -> Result<Self, String> {
        if !w.width.valid(0.0, 2.0)
            || !w.offset.valid(-1.0, 1.0)
            || !w.opacity.valid(0.0, 1.0)
            || !w.offset_amount.is_finite()
            || w.offset_amount.abs() > 1e6
        {
            return Err("invalid colored NURBS profiles: ordered x in [0,1], width [0,2], offset [-1,1], opacity [0,1], at most 128 points".into());
        }
        Ok(w.into_unchecked())
    }
}
impl From<ColorStroke> for StrokeWire {
    fn from(s: ColorStroke) -> Self {
        Self {
            interpolation: s.interpolation,
            width_domain: s.width_domain,
            offset_domain: s.offset_domain,
            gradient_domain: s.gradient_domain,
            width: s.width,
            offset: s.offset,
            offset_amount: s.offset_amount,
            opacity: s.opacity,
        }
    }
}
pub struct Strip {
    pub outline: vectorcraft_geom::BezPath,
    pub quads: Vec<crate::live::MeshQuad>,
}
impl ColorStroke {
    fn neutral(&self) -> craft_nurbs::colored::ColorStroke {
        craft_nurbs::colored::ColorStroke {
            interpolation: self.interpolation,
            width_domain: self.width_domain,
            offset_domain: self.offset_domain,
            gradient_domain: self.gradient_domain,
            width: self.width.clone(),
            offset: self.offset.clone(),
            offset_amount: self.offset_amount,
            opacity: self.opacity.clone(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        self.neutral().validate()
    }
    pub fn outset(&self, width: f64) -> f64 {
        self.neutral().outset(width)
    }
    pub fn strip(
        &self,
        curve: &vectorcraft_geom::nurbs::NurbsPath,
        xf: vectorcraft_geom::Affine,
        stroke: &crate::StrokeLayer,
        steps: usize,
    ) -> Result<Strip, String> {
        nurbs_bridge::with_cms(|| self.neutral().strip(curve, xf, stroke, steps)).map(|strip| {
            // Colored strip samples are display-sRGB, unlike authored mesh working-RGB.
            let cms = vectorcraft_color::cms::active();
            let color = |c: craft_nurbs::color::Color| {
                let craft_nurbs::color::Color::Rgb { r, g, b } = c else { return vectorcraft_color::Color::from_nurbs(&c) };
                let [r, g, b] = cms.srgb_to_rgb([r, g, b]);
                vectorcraft_color::Color::rgb(r, g, b)
            };
            Strip {
                outline: strip.outline,
                quads: strip
                    .quads
                    .into_iter()
                    .map(|q| crate::live::MeshQuad {
                        pts: q.pts,
                        color: color(q.color),
                        opacity: q.opacity,
                        corners: q.corners.map(|(c, a)| (color(c), a)),
                    })
                    .collect(),
            }
        })
    }
}
