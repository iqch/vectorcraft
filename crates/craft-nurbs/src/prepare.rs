//! Standalone preparation. Host effects and layer blending are intentionally outside this API.
use crate::{colored::Strip, model::{Curve, LineCap, LineJoin, StrokeStyle}, raster::{self, Raster, Request}};
use vectorcraft_color::Paint;
use vectorcraft_geom::{Affine, BezPath, PathData, Shape};
use vectorcraft_pathops::{Cap, Join};

pub struct PreparedCurve {
    pub outline: BezPath,
    pub fill: Paint,
    pub stroke: Option<PreparedStroke>,
    pub opacity: f32,
    pub visible: bool,
}
pub enum PreparedStroke {
    Plain { outline: BezPath, paint: Paint },
    Colored(Strip),
}
fn plain_outline(path: &BezPath, stroke: &StrokeStyle) -> BezPath {
    let cap = match stroke.cap { LineCap::Butt => Cap::Butt, LineCap::Round => Cap::Round, LineCap::Square => Cap::Square };
    let join = match stroke.join { LineJoin::Miter => Join::Miter, LineJoin::Round => Join::Round, LineJoin::Bevel => Join::Bevel };
    vectorcraft_pathops::outline_stroke(&PathData::from_bezpath(path), stroke.width, cap, join, stroke.miter_limit).to_bezpath()
}
impl PreparedCurve {
    pub fn new(curve: &Curve, tolerance: f64, steps: usize) -> Result<Self, String> {
        if !curve.opacity.is_finite() || !tolerance.is_finite() || tolerance <= 0.0 || !curve.xf.as_coeffs().iter().all(|v| v.is_finite()) { return Err("invalid curve preparation".into()); }
        let mut outline = curve.path.to_bezpath(tolerance).map_err(|e| e.to_string())?;
        outline.apply_affine(curve.xf);
        let style = &curve.appearance.stroke;
        let stroke = if !style.width.is_finite() || style.width < 0.0 { return Err("invalid stroke width".into()); }
        else if style.width == 0.0 || style.paint.is_none() { None }
        else if let Some(colored) = &curve.colored { Some(PreparedStroke::Colored(colored.strip(&curve.path, curve.xf, style, steps)?)) }
        else { Some(PreparedStroke::Plain { outline: plain_outline(&outline, style), paint: style.paint.clone() }) };
        Ok(Self { outline, fill: curve.appearance.fill.clone(), stroke, opacity: curve.opacity.clamp(0.0, 1.0), visible: curve.visible })
    }
    pub fn rasterize(&self, request: Request) -> Result<Raster, String> {
        if !self.visible { return raster::transparent(request); }
        let mut target = raster::rasterize_fill(&self.outline, request, false, raster::paint_sampler(&self.fill, self.outline.bounding_box())?)?;
        if let Some(stroke) = &self.stroke {
            let layer = match stroke {
                PreparedStroke::Plain { outline, paint } => raster::rasterize_fill(outline, request, false, raster::paint_sampler(paint, outline.bounding_box())?)?,
                PreparedStroke::Colored(strip) => raster::rasterize_quads(&strip.outline, &strip.quads, request, 1.0, true, false)?,
            };
            raster::over(&mut target, &layer)?;
        }
        for v in &mut target.pixels { *v = (f32::from(*v) * self.opacity).round() as u8; }
        Ok(target)
    }
}

pub struct PreparedRegion {
    pub outline: BezPath,
    pub field: crate::region::Field,
    pub frame: Affine,
}
impl PreparedRegion {
    pub fn new(spec: &crate::region::Region, sources: &impl crate::region::Sources, tolerance: f64) -> Result<Self, String> {
        let (outer, inner) = spec.outlines(sources)?;
        if !spec.frame.inverse().as_coeffs().iter().all(|v| v.is_finite()) { return Err("invalid region placement".into()); }
        let field = crate::region::Field::new(&outer, &inner, spec.profile.clone(), tolerance)?;
        Ok(Self { outline: outer, field, frame: spec.frame })
    }
    /// Direct alpha-field rasterization; unlike VectorCraft's cached PNG adapter, does not
    /// quantize the field to a fixed 1024-pixel texture. Paint is in the source/local frame.
    pub fn rasterize(&self, mut request: Request, paint: &Paint) -> Result<Raster, String> {
        request.view = request.view * self.frame;
        let sample = raster::paint_sampler(paint, self.outline.bounding_box())?;
        raster::rasterize_fill(&self.outline, request, false, |p| {
            let mut c = sample(p);
            c[3] *= self.field.alpha(p) as f32;
            c
        })
    }
}

/// A prepared area face in the host's document coordinates. Render independently so the host
/// can preserve its own layer blend semantics. The sampler can resolve an external raster.
pub struct PreparedArea {
    pub outline: BezPath,
    pub opacity: f32,
    pub blend: vectorcraft_color::BlendMode,
}
impl PreparedArea {
    pub fn new(face: &crate::areas::Area) -> Self { Self { outline: face.outline.to_bezpath(), opacity: face.fill_opacity, blend: face.fill_blend } }
    pub fn rasterize(&self, request: Request, paint: &Paint) -> Result<Raster, String> {
        self.rasterize_with(request, raster::paint_sampler(paint, self.outline.bounding_box())?)
    }
    pub fn rasterize_with(&self, request: Request, mut sample: impl FnMut(vectorcraft_geom::Point) -> [f32; 4]) -> Result<Raster, String> {
        raster::rasterize_fill(&self.outline, request, false, |p| { let mut c = sample(p); c[3] *= self.opacity; c })
    }
}

/// Prepare the actual fill of a portable Areas object, respecting raster placement and regionColors.
/// The image callback receives pixel coordinates and returns straight-alpha display-sRGB samples.
/// It is the host's job to choose interpolation and report missing resources before rasterization.
pub fn rasterize_area_material(
    spec: &crate::areas::Areas, face: &crate::areas::Area, material: &crate::areas::Material,
    request: Request, mut image: impl FnMut(&str, vectorcraft_geom::Point) -> [f32; 4],
) -> Result<Raster, String> {
    use crate::areas::Material;
    let prepared = PreparedArea::new(face);
    if spec.region_colors {
        if let Material::Raster { image: resource, enabled: true, .. } = material {
            let xf = spec.frame * crate::areas::raster_cover(spec, face, resource.as_ref())? * resource.xf;
            let inverse = xf.inverse();
            if !inverse.as_coeffs().iter().all(|v| v.is_finite()) { return Err("invalid area raster placement".into()); }
            return prepared.rasterize_with(request, |p| {
                let p = inverse * p;
                if p.x < 0.0 || p.y < 0.0 || p.x >= f64::from(resource.width) || p.y >= f64::from(resource.height) { [0.0; 4] }
                else { image(&resource.key, p) }
            });
        }
        let mut paint = material.color_paint().clone();
        if let Paint::Gradient(g) = &mut paint { g.transform(spec.frame); }
        return prepared.rasterize(request, &paint);
    }
    prepared.rasterize(request, &spec.common_appearance.fill)
}
