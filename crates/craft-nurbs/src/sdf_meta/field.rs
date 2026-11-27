use super::{Composition, Method, contours, validate_path};
use crate::{NodeId, raster::GradientGrid};
use vectorcraft_color::{Color, GradientKind, Paint, freeform::ModelField};
use vectorcraft_geom::{PathData, PathEl, Point, Rect};

/// Prepared component: one polygon distance scan gives both sign and distance.
pub struct Input {
    edges: Vec<(Point, Point)>,
    bounds: Rect,
    paint: Paint,
    freeform: Option<ModelField>,
    opacity: f32,
    weight: f64,
    even_odd: bool,
}

impl Input {
    pub fn new(path: &PathData, paint: Paint, opacity: f32, weight: f64, tolerance: f64) -> Result<Self, String> {
        let bounds = path.bounds().ok_or("Empty component contour")?;
        let freeform = match &paint {
            Paint::Gradient(g) if g.gradient.kind == GradientKind::Freeform => Some(g.freeform_on(bounds).model_field(1.0)),
            Paint::Pattern { .. } if weight > 0.0 => {
                return Err("Meta composition currently blends solid and gradient fills; expand pattern-filled sources first".into());
            }
            _ => None,
        };
        let mut edges = Vec::new();
        let (mut start, mut last) = (None, None);
        vectorcraft_geom::kurbo::flatten(path.to_bezpath().iter(), tolerance.max(0.001), |el| match el {
            PathEl::MoveTo(p) => {
                start = Some(p);
                last = Some(p);
            }
            PathEl::LineTo(p) => {
                if let Some(a) = last {
                    if a != p {
                        edges.push((a, p));
                    }
                }
                last = Some(p);
            }
            PathEl::ClosePath => {
                if let (Some(a), Some(b)) = (last, start) {
                    if a != b {
                        edges.push((a, b));
                    }
                }
                last = start;
            }
            _ => {}
        });
        if edges.len() < 3 || edges.len() > 8192 {
            return Err("Invalid or excessively detailed component contour".into());
        }
        Ok(Self { edges, bounds, paint, freeform, opacity: opacity.clamp(0.0, 1.0), weight, even_odd: false })
    }

    fn sdf(&self, p: Point) -> f64 {
        let mut nearest = f64::INFINITY;
        let mut winding = 0_i32;
        for &(a, b) in &self.edges {
            let e = b - a;
            let projection = a + e * ((p - a).dot(e) / e.hypot2()).clamp(0.0, 1.0);
            nearest = nearest.min(projection.distance_squared(p));
            let cross = e.cross(p - a);
            if a.y <= p.y && b.y > p.y && cross > 0.0 {
                winding += 1;
            }
            if a.y > p.y && b.y <= p.y && cross < 0.0 {
                winding -= 1;
            }
        }
        let inside = if self.even_odd { winding.unsigned_abs() % 2 != 0 } else { winding != 0 };
        nearest.sqrt() * if inside { -1.0 } else { 1.0 }
    }
    fn color(&self, p: Point) -> [f32; 4] {
        let (color, alpha) = match &self.paint {
            Paint::Solid { color, .. } => (*color, 1.0),
            Paint::Gradient(g) => match &self.freeform {
                Some(field) => field.sample(p),
                None => g.gradient.sample(g.resolve(self.bounds).param_at(g.gradient.kind, p) as f32),
            },
            _ => return [0.0; 4],
        };
        let rgb = color.to_rgb();
        [rgb[0], rgb[1], rgb[2], alpha * self.opacity]
    }
}

pub struct Field {
    pub inputs: Vec<Input>,
    pub method: Method,
    pub radius: f64,
    pub threshold: f64,
}
impl Field {
    /// RiBlobby's compact polynomial, reparameterized by signed distance so a
    /// single unit-weight contour is unchanged at the default level 0.5.
    pub fn kernel(distance: f64, radius: f64) -> f64 {
        let iso_radius = (1.0 - 0.5_f64.cbrt()).sqrt();
        let r = (iso_radius + distance / radius).clamp(0.0, 1.0);
        (1.0 - r * r).powi(3)
    }
    pub fn value(&self, p: Point) -> f64 {
        self.inputs.iter().filter(|c| c.bounds.inflate(self.radius, self.radius).contains(p)).map(|c| c.weight * self.contribution(c.sdf(p))).sum()
    }
    pub fn color(&self, p: Point) -> (Color, f32) {
        let (mut rgb, mut alpha, mut total) = ([0.0_f64; 3], 0.0, 0.0);
        for c in &self.inputs {
            if c.weight <= 0.0 || !c.bounds.inflate(self.radius, self.radius).contains(p) {
                continue;
            }
            let w = c.weight * self.contribution(c.sdf(p));
            if w <= 0.0 {
                continue;
            }
            let color = c.color(p);
            total += w;
            alpha += w * f64::from(color[3]);
            for k in 0..3 {
                rgb[k] += w * f64::from(color[3]) * linear(f64::from(color[k]));
            }
        }
        if total <= 1e-15 {
            // Extend colours outside support; the vector clip supplies coverage.
            // Transparent mesh samples outside a blob would otherwise fade its edge.
            if let Some(c) = self
                .inputs
                .iter()
                .filter(|c| c.weight > 0.0)
                .min_by(|a, b| a.bounds.center().distance_squared(p).total_cmp(&b.bounds.center().distance_squared(p)))
            {
                let c = c.color(p);
                let rgb = vectorcraft_color::cms::active().srgb_to_rgb([c[0], c[1], c[2]]);
                return (Color::rgb(rgb[0], rgb[1], rgb[2]), c[3]);
            }
            return (Color::BLACK, 0.0);
        }
        if alpha <= 1e-15 {
            return (Color::BLACK, 0.0);
        }
        let rgb = rgb.map(|v| srgb(v / alpha) as f32);
        let rgb = vectorcraft_color::cms::active().srgb_to_rgb(rgb);
        (Color::rgb(rgb[0], rgb[1], rgb[2]), (alpha / total).clamp(0.0, 1.0) as f32)
    }
}
impl Field {
    fn contribution(&self, distance: f64) -> f64 {
        match self.method {
            Method::Pixar => Self::kernel(distance, self.radius),
        }
    }
}
fn linear(v: f64) -> f64 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn srgb(v: f64) -> f64 {
    if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

pub struct Rendered {
    pub outline: PathData,
    pub mesh: GradientGrid,
}

/// Host-resolved contour and fill in source coordinates. None means hidden.
pub struct Source { pub path: PathData, pub paint: Paint, pub opacity: f32, pub even_odd: bool }

pub fn render<A>(spec: &Composition<A>, mut resolve: impl FnMut(NodeId) -> Result<Option<Source>, String>) -> Result<Rendered, String> {
    spec.validate()?;
    let inverse = spec.frame.inverse();
    let mut paths = Vec::new();
    let mut bounds: Option<Rect> = None;
    for c in &spec.components {
        if !c.enabled || c.weight == 0.0 {
            continue;
        }
        let Some(input) = resolve(c.source)? else { continue };
        let source = validate_path(input.path)?;
        let source_bounds = source.bounds().ok_or("Empty source")?;
        let path = source.transformed(inverse);
        let b = path.bounds().ok_or("Empty component")?;
        if c.weight > 0.0 {
            bounds = Some(bounds.map_or(b, |a| a.union(b)));
        }
        let (paint, opacity) = if c.weight > 0.0 {
            let mut paint = input.paint;
            // Prepare only the participating fill, not unrelated stroke/effect layers.
            if let Paint::Gradient(g) = &mut paint {
                g.pin(source_bounds);
                g.transform(inverse);
            }
            (paint, input.opacity)
        } else {
            (Paint::None, 0.0)
        };
        let even_odd = input.even_odd;
        paths.push((path, paint, opacity, c.weight, even_odd));
    }
    let Some(bounds) = bounds else {
        return Ok(empty());
    };
    let bounds = bounds.inflate(spec.radius * 1.01, spec.radius * 1.01);
    let longest = bounds.width().max(bounds.height());
    if !longest.is_finite() || longest <= 0.0 {
        return Err("Invalid field extent".into());
    }
    let tolerance = (longest / f64::from(spec.detail) * 0.1).max(0.001);
    let inputs = paths
        .into_iter()
        .map(|(p, c, a, w, even_odd)| {
            let mut input = Input::new(&p, c, a, w, tolerance)?;
            input.even_odd = even_odd;
            Ok(input)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let segments: usize = inputs.iter().map(|i| i.edges.len()).sum();
    if segments > 8192 {
        return Err("Combined contours exceed 8192 flattened edges; lower detail".into());
    }
    let field = Field { inputs, method: spec.method, radius: spec.radius, threshold: spec.threshold };
    let cols = ((bounds.width() / longest * f64::from(spec.detail)).ceil() as usize).clamp(2, 256);
    let rows = ((bounds.height() / longest * f64::from(spec.detail)).ceil() as usize).clamp(2, 256);
    // Estimate only overlapping component boxes, so distant components do not
    // multiply the cost of the whole sampling grid.
    let work: f64 = field
        .inputs
        .iter()
        .map(|c| {
            let b = c.bounds.inflate(spec.radius, spec.radius).intersect(bounds);
            (b.width().max(0.0) / bounds.width() * cols as f64 + 2.0)
                * (b.height().max(0.0) / bounds.height() * rows as f64 + 2.0)
                * c.edges.len() as f64
        })
        .sum();
    if work > 96_000_000.0 {
        return Err("Field is too detailed; lower the detail slider or simplify components".into());
    }
    let stride = cols + 1;
    let mut samples = vec![0.0; (rows + 1) * stride];
    let workers = crate::raster_parallel::workers(work.min(usize::MAX as f64) as usize, crate::raster_parallel::default_threads());
    crate::raster_parallel::for_each_band(&mut samples, stride, workers, |start, band| {
        for (j, row) in band.chunks_mut(stride).enumerate() {
            for (i, v) in row.iter_mut().enumerate() {
                let p =
                    Point::new(bounds.x0 + bounds.width() * i as f64 / cols as f64, bounds.y0 + bounds.height() * (start + j) as f64 / rows as f64);
                *v = field.value(p);
                if (*v - field.threshold).abs() < 1e-12 {
                    *v = field.threshold + 1e-12;
                }
            }
        }
    });
    let outline = contours::extract(&samples, cols, rows, bounds, field.threshold)?;
    let color_cols = cols.min(24).max(2);
    let color_rows = rows.min(24).max(2);
    let us: Vec<_> = (0..=color_cols).map(|i| i as f64 / color_cols as f64).collect();
    let vs: Vec<_> = (0..=color_rows).map(|i| i as f64 / color_rows as f64).collect();
    let mesh = GradientGrid::from_grid(&us, &vs, &|u, v| Point::new(bounds.x0 + u * bounds.width(), bounds.y0 + v * bounds.height()), &|_, _, p| {
        field.color(p)
    });
    Ok(Rendered { outline, mesh })
}

fn empty() -> Rendered {
    let mut mesh = GradientGrid::from_grid(&[0.0, 1.0], &[0.0, 1.0], &Point::new, &|_, _, _| (Color::BLACK, 1.0));
    for p in &mut mesh.points {
        p.opacity = 0.0;
    }
    Rendered { outline: PathData::default(), mesh }
}
