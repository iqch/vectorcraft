//! Explicit, lossless host/neutral type boundary. No wire-format or raster conversion.
use craft_nurbs::{color as ncolor, geom as ngeom};
use vectorcraft_color as hcolor;
use vectorcraft_geom as hgeom;

pub trait Bridge: Sized {
    type Neutral;
    fn to_nurbs(&self) -> Self::Neutral;
    fn from_nurbs(value: &Self::Neutral) -> Self;
}

impl Bridge for hgeom::AnchorKind {
    type Neutral = ngeom::AnchorKind;
    fn to_nurbs(&self) -> ngeom::AnchorKind {
        match self {
            Self::Corner => ngeom::AnchorKind::Corner,
            Self::Smooth => ngeom::AnchorKind::Smooth,
        }
    }
    fn from_nurbs(value: &ngeom::AnchorKind) -> Self {
        match value {
            ngeom::AnchorKind::Corner => Self::Corner,
            ngeom::AnchorKind::Smooth => Self::Smooth,
        }
    }
}

impl Bridge for hgeom::FillRule {
    type Neutral = ngeom::FillRule;
    fn to_nurbs(&self) -> ngeom::FillRule {
        match self {
            Self::NonZero => ngeom::FillRule::NonZero,
            Self::EvenOdd => ngeom::FillRule::EvenOdd,
        }
    }
    fn from_nurbs(value: &ngeom::FillRule) -> Self {
        match value {
            ngeom::FillRule::NonZero => Self::NonZero,
            ngeom::FillRule::EvenOdd => Self::EvenOdd,
        }
    }
}

impl Bridge for hcolor::BlendMode {
    type Neutral = ncolor::BlendMode;
    fn to_nurbs(&self) -> ncolor::BlendMode {
        match self {
            Self::Normal => ncolor::BlendMode::Normal,
            Self::Darken => ncolor::BlendMode::Darken,
            Self::Multiply => ncolor::BlendMode::Multiply,
            Self::ColorBurn => ncolor::BlendMode::ColorBurn,
            Self::Lighten => ncolor::BlendMode::Lighten,
            Self::Screen => ncolor::BlendMode::Screen,
            Self::ColorDodge => ncolor::BlendMode::ColorDodge,
            Self::Overlay => ncolor::BlendMode::Overlay,
            Self::SoftLight => ncolor::BlendMode::SoftLight,
            Self::HardLight => ncolor::BlendMode::HardLight,
            Self::Difference => ncolor::BlendMode::Difference,
            Self::Exclusion => ncolor::BlendMode::Exclusion,
            Self::Hue => ncolor::BlendMode::Hue,
            Self::Saturation => ncolor::BlendMode::Saturation,
            Self::Color => ncolor::BlendMode::Color,
            Self::Luminosity => ncolor::BlendMode::Luminosity,
        }
    }
    fn from_nurbs(value: &ncolor::BlendMode) -> Self {
        match value {
            ncolor::BlendMode::Normal => Self::Normal,
            ncolor::BlendMode::Darken => Self::Darken,
            ncolor::BlendMode::Multiply => Self::Multiply,
            ncolor::BlendMode::ColorBurn => Self::ColorBurn,
            ncolor::BlendMode::Lighten => Self::Lighten,
            ncolor::BlendMode::Screen => Self::Screen,
            ncolor::BlendMode::ColorDodge => Self::ColorDodge,
            ncolor::BlendMode::Overlay => Self::Overlay,
            ncolor::BlendMode::SoftLight => Self::SoftLight,
            ncolor::BlendMode::HardLight => Self::HardLight,
            ncolor::BlendMode::Difference => Self::Difference,
            ncolor::BlendMode::Exclusion => Self::Exclusion,
            ncolor::BlendMode::Hue => Self::Hue,
            ncolor::BlendMode::Saturation => Self::Saturation,
            ncolor::BlendMode::Color => Self::Color,
            ncolor::BlendMode::Luminosity => Self::Luminosity,
        }
    }
}

impl Bridge for hcolor::GradientKind {
    type Neutral = ncolor::GradientKind;
    fn to_nurbs(&self) -> ncolor::GradientKind {
        match self {
            Self::Linear => ncolor::GradientKind::Linear,
            Self::Radial => ncolor::GradientKind::Radial,
            Self::Freeform => ncolor::GradientKind::Freeform,
            Self::Conic => ncolor::GradientKind::Conic,
            Self::Diamond => ncolor::GradientKind::Diamond,
        }
    }
    fn from_nurbs(value: &ncolor::GradientKind) -> Self {
        match value {
            ncolor::GradientKind::Linear => Self::Linear,
            ncolor::GradientKind::Radial => Self::Radial,
            ncolor::GradientKind::Freeform => Self::Freeform,
            ncolor::GradientKind::Conic => Self::Conic,
            ncolor::GradientKind::Diamond => Self::Diamond,
        }
    }
}

impl Bridge for hcolor::GradientMethod {
    type Neutral = ncolor::GradientMethod;
    fn to_nurbs(&self) -> ncolor::GradientMethod {
        match self {
            Self::Classic => ncolor::GradientMethod::Classic,
            Self::Perceptual => ncolor::GradientMethod::Perceptual,
            Self::HueClockwise => ncolor::GradientMethod::HueClockwise,
            Self::HueCounterclockwise => ncolor::GradientMethod::HueCounterclockwise,
        }
    }
    fn from_nurbs(value: &ncolor::GradientMethod) -> Self {
        match value {
            ncolor::GradientMethod::Classic => Self::Classic,
            ncolor::GradientMethod::Perceptual => Self::Perceptual,
            ncolor::GradientMethod::HueClockwise => Self::HueClockwise,
            ncolor::GradientMethod::HueCounterclockwise => Self::HueCounterclockwise,
        }
    }
}

impl Bridge for hcolor::GradientSpread {
    type Neutral = ncolor::GradientSpread;
    fn to_nurbs(&self) -> ncolor::GradientSpread {
        match self {
            Self::Pad => ncolor::GradientSpread::Pad,
            Self::Repeat => ncolor::GradientSpread::Repeat,
            Self::Reflect => ncolor::GradientSpread::Reflect,
        }
    }
    fn from_nurbs(value: &ncolor::GradientSpread) -> Self {
        match value {
            ncolor::GradientSpread::Pad => Self::Pad,
            ncolor::GradientSpread::Repeat => Self::Repeat,
            ncolor::GradientSpread::Reflect => Self::Reflect,
        }
    }
}

impl Bridge for hcolor::FreeformMode {
    type Neutral = ncolor::FreeformMode;
    fn to_nurbs(&self) -> ncolor::FreeformMode {
        match self {
            Self::Points => ncolor::FreeformMode::Points,
            Self::Lines => ncolor::FreeformMode::Lines,
        }
    }
    fn from_nurbs(value: &ncolor::FreeformMode) -> Self {
        match value {
            ncolor::FreeformMode::Points => Self::Points,
            ncolor::FreeformMode::Lines => Self::Lines,
        }
    }
}

impl Bridge for hcolor::cms::Intent {
    type Neutral = ncolor::cms::Intent;
    fn to_nurbs(&self) -> ncolor::cms::Intent {
        match self {
            Self::Perceptual => ncolor::cms::Intent::Perceptual,
            Self::RelativeColorimetric => ncolor::cms::Intent::RelativeColorimetric,
            Self::Saturation => ncolor::cms::Intent::Saturation,
            Self::AbsoluteColorimetric => ncolor::cms::Intent::AbsoluteColorimetric,
        }
    }
    fn from_nurbs(value: &ncolor::cms::Intent) -> Self {
        match value {
            ncolor::cms::Intent::Perceptual => Self::Perceptual,
            ncolor::cms::Intent::RelativeColorimetric => Self::RelativeColorimetric,
            ncolor::cms::Intent::Saturation => Self::Saturation,
            ncolor::cms::Intent::AbsoluteColorimetric => Self::AbsoluteColorimetric,
        }
    }
}

impl Bridge for hcolor::cms::Policy {
    type Neutral = ncolor::cms::Policy;
    fn to_nurbs(&self) -> ncolor::cms::Policy {
        match self {
            Self::Off => ncolor::cms::Policy::Off,
            Self::PreserveEmbedded => ncolor::cms::Policy::PreserveEmbedded,
            Self::Convert => ncolor::cms::Policy::Convert,
            Self::PreserveNumbers => ncolor::cms::Policy::PreserveNumbers,
        }
    }
    fn from_nurbs(value: &ncolor::cms::Policy) -> Self {
        match value {
            ncolor::cms::Policy::Off => Self::Off,
            ncolor::cms::Policy::PreserveEmbedded => Self::PreserveEmbedded,
            ncolor::cms::Policy::Convert => Self::Convert,
            ncolor::cms::Policy::PreserveNumbers => Self::PreserveNumbers,
        }
    }
}

impl Bridge for hcolor::Color {
    type Neutral = ncolor::Color;
    fn to_nurbs(&self) -> ncolor::Color {
        match *self {
            Self::Rgb { r, g, b } => ncolor::Color::Rgb { r, g, b },
            Self::Cmyk { c, m, y, k } => ncolor::Color::Cmyk { c, m, y, k },
            Self::Gray { k } => ncolor::Color::Gray { k },
            Self::Lab { l, a, b } => ncolor::Color::Lab { l, a, b },
        }
    }
    fn from_nurbs(value: &ncolor::Color) -> Self {
        match *value {
            ncolor::Color::Rgb { r, g, b } => Self::Rgb { r, g, b },
            ncolor::Color::Cmyk { c, m, y, k } => Self::Cmyk { c, m, y, k },
            ncolor::Color::Gray { k } => Self::Gray { k },
            ncolor::Color::Lab { l, a, b } => Self::Lab { l, a, b },
        }
    }
}

impl Bridge for hgeom::Anchor {
    type Neutral = ngeom::Anchor;
    fn to_nurbs(&self) -> ngeom::Anchor {
        ngeom::Anchor { p: self.p, h_in: self.h_in, h_out: self.h_out, kind: self.kind.to_nurbs() }
    }
    fn from_nurbs(value: &ngeom::Anchor) -> Self {
        Self { p: value.p, h_in: value.h_in, h_out: value.h_out, kind: Bridge::from_nurbs(&value.kind) }
    }
}

impl Bridge for hgeom::SubPath {
    type Neutral = ngeom::SubPath;
    fn to_nurbs(&self) -> ngeom::SubPath {
        ngeom::SubPath { closed: self.closed, anchors: self.anchors.iter().map(Bridge::to_nurbs).collect::<Vec<_>>().into() }
    }
    fn from_nurbs(value: &ngeom::SubPath) -> Self {
        Self { closed: value.closed, anchors: value.anchors.iter().map(Bridge::from_nurbs).collect::<Vec<_>>().into() }
    }
}

impl Bridge for hgeom::PathData {
    type Neutral = ngeom::PathData;
    fn to_nurbs(&self) -> ngeom::PathData {
        ngeom::PathData { subpaths: self.subpaths.iter().map(Bridge::to_nurbs).collect() }
    }
    fn from_nurbs(value: &ngeom::PathData) -> Self {
        Self { subpaths: value.subpaths.iter().map(Bridge::from_nurbs).collect() }
    }
}

impl Bridge for hcolor::GradientStop {
    type Neutral = ncolor::GradientStop;
    fn to_nurbs(&self) -> ncolor::GradientStop {
        ncolor::GradientStop {
            offset: self.offset,
            color: self.color.to_nurbs(),
            opacity: self.opacity,
            midpoint: self.midpoint,
            swatch: self.swatch.clone(),
            tint: self.tint,
            plates: self.plates,
        }
    }
    fn from_nurbs(value: &ncolor::GradientStop) -> Self {
        Self {
            offset: value.offset,
            color: Bridge::from_nurbs(&value.color),
            opacity: value.opacity,
            midpoint: value.midpoint,
            swatch: value.swatch.clone(),
            tint: value.tint,
            plates: value.plates,
        }
    }
}

impl Bridge for hcolor::Gradient {
    type Neutral = ncolor::Gradient;
    fn to_nurbs(&self) -> ncolor::Gradient {
        ncolor::Gradient {
            kind: self.kind.to_nurbs(),
            stops: self.stops.iter().map(Bridge::to_nurbs).collect(),
            dither: self.dither,
            method: self.method.to_nurbs(),
            spread: self.spread.to_nurbs(),
            repeats: self.repeats,
        }
    }
    fn from_nurbs(value: &ncolor::Gradient) -> Self {
        Self {
            kind: Bridge::from_nurbs(&value.kind),
            stops: value.stops.iter().map(Bridge::from_nurbs).collect(),
            dither: value.dither,
            method: Bridge::from_nurbs(&value.method),
            spread: Bridge::from_nurbs(&value.spread),
            repeats: value.repeats,
        }
    }
}

impl Bridge for hcolor::GradientGeom {
    type Neutral = ncolor::GradientGeom;
    fn to_nurbs(&self) -> ncolor::GradientGeom {
        ncolor::GradientGeom { start: self.start, end: self.end, aspect: self.aspect, focal: self.focal }
    }
    fn from_nurbs(value: &ncolor::GradientGeom) -> Self {
        Self { start: value.start, end: value.end, aspect: value.aspect, focal: value.focal }
    }
}

impl Bridge for hcolor::FreeformPoint {
    type Neutral = ncolor::FreeformPoint;
    fn to_nurbs(&self) -> ncolor::FreeformPoint {
        ncolor::FreeformPoint { at: self.at, color: self.color.to_nurbs(), opacity: self.opacity, spread: self.spread }
    }
    fn from_nurbs(value: &ncolor::FreeformPoint) -> Self {
        Self { at: value.at, color: Bridge::from_nurbs(&value.color), opacity: value.opacity, spread: value.spread }
    }
}

impl Bridge for hcolor::Freeform {
    type Neutral = ncolor::Freeform;
    fn to_nurbs(&self) -> ncolor::Freeform {
        ncolor::Freeform { points: self.points.iter().map(Bridge::to_nurbs).collect(), lines: self.lines.clone(), mode: self.mode.to_nurbs() }
    }
    fn from_nurbs(value: &ncolor::Freeform) -> Self {
        Self { points: value.points.iter().map(Bridge::from_nurbs).collect(), lines: value.lines.clone(), mode: Bridge::from_nurbs(&value.mode) }
    }
}

impl Bridge for hcolor::GradientPaint {
    type Neutral = ncolor::GradientPaint;
    fn to_nurbs(&self) -> ncolor::GradientPaint {
        ncolor::GradientPaint {
            gradient: self.gradient.to_nurbs(),
            geom: self.geom.as_ref().map(Bridge::to_nurbs),
            angle: self.angle,
            swatch: self.swatch.clone(),
            freeform: self.freeform.as_ref().map(Bridge::to_nurbs),
        }
    }
    fn from_nurbs(value: &ncolor::GradientPaint) -> Self {
        Self {
            gradient: Bridge::from_nurbs(&value.gradient),
            geom: value.geom.as_ref().map(Bridge::from_nurbs),
            angle: value.angle,
            swatch: value.swatch.clone(),
            freeform: value.freeform.as_ref().map(Bridge::from_nurbs),
        }
    }
}

impl Bridge for hcolor::Paint {
    type Neutral = ncolor::Paint;
    fn to_nurbs(&self) -> ncolor::Paint {
        match self {
            Self::None => ncolor::Paint::None,
            Self::Solid { color, swatch, tint } => ncolor::Paint::Solid { color: color.to_nurbs(), swatch: swatch.clone(), tint: *tint },
            Self::Gradient(g) => ncolor::Paint::Gradient(Box::new(g.to_nurbs())),
            Self::Pattern { pattern, xf } => ncolor::Paint::Pattern { pattern: pattern.clone(), xf: *xf },
        }
    }
    fn from_nurbs(value: &ncolor::Paint) -> Self {
        match value {
            ncolor::Paint::None => Self::None,
            ncolor::Paint::Solid { color, swatch, tint } => Self::Solid { color: Bridge::from_nurbs(color), swatch: swatch.clone(), tint: *tint },
            ncolor::Paint::Gradient(g) => Self::Gradient(Box::new(Bridge::from_nurbs(g.as_ref()))),
            ncolor::Paint::Pattern { pattern, xf } => Self::Pattern { pattern: pattern.clone(), xf: *xf },
        }
    }
}
impl Bridge for crate::live::MeshQuad {
    type Neutral = craft_nurbs::MeshQuad;
    fn to_nurbs(&self) -> craft_nurbs::MeshQuad {
        craft_nurbs::MeshQuad {
            pts: self.pts,
            color: self.color.to_nurbs(),
            opacity: self.opacity,
            corners: self.corners.map(|(c, a)| (c.to_nurbs(), a)),
        }
    }
    fn from_nurbs(q: &craft_nurbs::MeshQuad) -> Self {
        Self { pts: q.pts, color: Bridge::from_nurbs(&q.color), opacity: q.opacity, corners: q.corners.map(|(c, a)| (Bridge::from_nurbs(&c), a)) }
    }
}

/// Install the host's profile/intent context only for this preparation call.
/// Profiles absent in CN.006 (including measured FOGRA spaces) are supplied as ICC data.
/// Failure is explicit; no default-profile fallback is allowed at this boundary.
pub fn with_cms<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    crate::raster_parallel::sync_shared_policy();
    use std::sync::{Arc, Mutex};
    type Entry = (hcolor::cms::ColorSettings, u64, Arc<ncolor::cms::Cms>);
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let settings = hcolor::cms::active_settings();
    let generation = hcolor::cms::profiles_generation();
    let mut cache = CACHE.lock().map_err(|_| "NURBS CMS cache unavailable".to_string())?;
    let cms = if let Some((_, _, cms)) = cache.iter().find(|(s, g, _)| *s == settings && *g == generation) {
        cms.clone()
    } else {
        let mut neutral = ncolor::cms::ColorSettings {
            rgb: settings.rgb.clone(),
            cmyk: settings.cmyk.clone(),
            intent: settings.intent.to_nurbs(),
            bpc: settings.bpc,
            rgb_policy: settings.rgb_policy.to_nurbs(),
            cmyk_policy: settings.cmyk_policy.to_nurbs(),
            ask_mismatch_open: settings.ask_mismatch_open,
            ask_mismatch_paste: settings.ask_mismatch_paste,
            ask_missing_open: settings.ask_missing_open,
        };
        for name in [&mut neutral.rgb, &mut neutral.cmyk] {
            let host = hcolor::cms::profile(name).ok_or_else(|| format!("Unknown host profile: {name}"))?;
            if !host.builtin || ncolor::cms::profile(name).is_none() {
                let bytes = hcolor::cms::icc_bytes(name).map_err(|e| e.to_string())?;
                let label = format!("VectorCraft NURBS bridge {generation}: {name}");
                let info = ncolor::cms::register_icc(&bytes, Some(label)).map_err(|e| e.to_string())?;
                *name = info.name;
            }
        }
        let cms = Arc::new(ncolor::cms::Cms::new(&neutral).map_err(|e| e.to_string())?);
        if cache.len() >= 16 {
            cache.remove(0);
        }
        cache.push((settings, generation, cms.clone()));
        cms
    };
    drop(cache);
    ncolor::cms::with_active(cms, f)
}

#[cfg(test)]
mod tests;
