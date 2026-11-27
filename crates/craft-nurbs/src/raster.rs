//! Shared CPU quad rasterizer. The host supplies its display/ink color conversion.
use std::sync::Arc;
use crate::MeshQuad;
use vectorcraft_color::Color;
use vectorcraft_geom::{Affine, BezPath, CubicBez, ParamCurve, Point, Shape, Vec2};
use vello_cpu::{RenderContext, peniko};
const MESH_RASTER_MAX_PIXELS: usize = 4 << 20;

#[derive(Clone, Copy)]
pub struct QuadOptions {
    pub alpha: f32,
    pub grow: f64,
    pub strip_pixels: bool,
    pub threads: u16,
}
struct ShadedQuad {
    points: [Point; 4],
    colors: [[f32; 4]; 4],
}
pub fn draw_colored_quads(ctx: &mut RenderContext, view: Affine, outline: &BezPath, quads: &[MeshQuad], options: QuadOptions, ink: &impl Fn(&Color, f32) -> peniko::Color) -> bool {
    let strip_pixels = options.strip_pixels;
    let dev = view.transform_rect_bbox(vectorcraft_geom::Shape::bounding_box(outline));
    if ![dev.x0, dev.y0, dev.x1, dev.y1].iter().all(|v| v.is_finite()) {
        return false;
    }
    let (cw, ch) = (f64::from(ctx.width()), f64::from(ctx.height()));
    let (x0, y0) = ((dev.x0.floor() - 2.0).max(0.0), (dev.y0.floor() - 2.0).max(0.0));
    let (x1, y1) = ((dev.x1.ceil() + 2.0).min(cw), (dev.y1.ceil() + 2.0).min(ch));
    if x1 <= x0 || y1 <= y0 {
        // Off the context: nothing to draw.
        return true;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    if strip_pixels && w * h > (1 << 20) {
        // Bounded strip raster tiles, with a two-pixel halo for edge sampling at seams.
        for y in (y0 as usize..y1 as usize).step_by(512) {
            for x in (x0 as usize..x1 as usize).step_by(512) {
                let right = (x as f64 + 512.0).min(x1);
                let bottom = (y as f64 + 512.0).min(y1);
                ctx.set_transform(Affine::IDENTITY);
                ctx.push_clip_layer(&vectorcraft_geom::Rect::new(x as f64, y as f64, right, bottom).to_path(0.1));
                quad_region(
                    ctx,
                    view,
                    outline,
                    quads,
                    options,
                    [(x as f64 - 2.0).max(0.0), (y as f64 - 2.0).max(0.0), (right + 2.0).min(cw), (bottom + 2.0).min(ch)],
                    ink,
                );
                ctx.pop_layer();
            }
        }
        return true;
    }
    if w * h > MESH_RASTER_MAX_PIXELS || w > usize::from(u16::MAX) || h > usize::from(u16::MAX) {
        return false;
    }
    quad_region(ctx, view, outline, quads, options, [x0, y0, x1, y1], ink);
    true
}
fn quad_region(ctx: &mut RenderContext, view: Affine, outline: &BezPath, quads: &[MeshQuad], options: QuadOptions, bounds: [f64; 4], ink: &impl Fn(&Color, f32) -> peniko::Color) {
    let [x0, y0, x1, y1] = bounds;
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let clear = vello_cpu::color::PremulRgba8 { r: 0, g: 0, b: 0, a: 0 };
    let mut px = vec![clear; w * h];
    let mut filled = vec![false; w * h];
    let to_buffer = Affine::translate((-x0, -y0)) * view;
    let QuadOptions { alpha, grow, strip_pixels, threads } = options;
    // Convert paints on the calling thread; workers see only immutable numeric samples.
    let prepared: Vec<_> = quads
        .iter()
        .map(|q| {
            let colors = q.corners.map(|(color, opacity)| {
                let c = if opacity > 0.0 {
                    ink(&color, opacity * if strip_pixels { 1.0 } else { alpha }).premultiply().to_rgba8()
                } else {
                    clear
                };
                [c.r, c.g, c.b, c.a].map(f32::from)
            });
            ShadedQuad { points: q.pts.map(|p| to_buffer * p), colors }
        })
        .collect();
    let work = prepared
        .iter()
        .map(|q| {
            let [a, b, c, d] = q.points;
            let area = ((b - a).cross(c - a).abs() + (c - a).cross(d - a).abs()) * 0.5;
            let minx = a.x.min(b.x).min(c.x).min(d.x).clamp(0.0, w as f64);
            let maxx = a.x.max(b.x).max(c.x).max(d.x).clamp(0.0, w as f64);
            let miny = a.y.min(b.y).min(c.y).min(d.y).clamp(0.0, h as f64);
            let maxy = a.y.max(b.y).max(c.y).max(d.y).clamp(0.0, h as f64);
            area.min((maxx - minx) * (maxy - miny))
        })
        .sum::<f64>()
        .ceil() as usize;
    let rasterize = |row: usize, px: &mut [vello_cpu::color::PremulRgba8], filled: &mut [bool]| {
        let offset = row * w;
        let rows = row..row + px.len() / w;
        // Every band retains curve order, including overlapping translucent sections.
        for q in &prepared {
            let mut draw = |i: usize, c| {
                let i = i - offset;
                if strip_pixels {
                    px[i] = source_over(c, px[i]);
                } else {
                    px[i] = c;
                }
                filled[i] = true;
            };
            if strip_pixels {
                for idx in [[0, 1, 2, 0], [0, 2, 3, 0]] {
                    visit_quad_rows(w, h, idx.map(|i| q.points[i]), idx.map(|i| q.colors[i]), rows.clone(), &mut draw);
                }
            } else {
                visit_quad_rows(w, h, q.points, q.colors, rows.clone(), &mut draw);
            }
        }
        if strip_pixels && alpha < 1.0 {
            for c in px {
                let scale = |v: u8| (f32::from(v) * alpha.clamp(0.0, 1.0)).round() as u8;
                *c = vello_cpu::color::PremulRgba8 { r: scale(c.r), g: scale(c.g), b: scale(c.b), a: scale(c.a) };
            }
        }
    };
    let workers = crate::raster_parallel::workers(work, threads).min(h).max(1);
    crate::raster_parallel::for_each_band_pair(&mut px, &mut filled, w, workers, rasterize);
    // Twice: the grown edge samples pixels up to about a pixel and a half out from the quads.
    let filled = spread_to_edges(&mut px, filled, w, h);
    spread_to_edges(&mut px, filled, w, h);
    let pm = Arc::new(vello_cpu::Pixmap::from_parts(px, w as u16, h as u16));
    ctx.set_transform(Affine::translate((x0, y0)));
    ctx.set_paint(vello_cpu::Image { image: vello_cpu::ImageSource::Pixmap(pm), sampler: peniko::ImageSampler::default() });
    ctx.fill_path(&grown_outline(&(Affine::translate((-x0, -y0)) * view * outline.clone()), grow));
    ctx.set_transform(Affine::IDENTITY);
}

/// `path` (device pixels) flattened and each closed subpath moved out by `grow` along its edges'
/// normals (mitred, the mitre capped at twice `grow`), so one fill covers the outline and a band
/// around it once: filling the outline and stroking it as well would paint a translucent mesh's
/// edge twice, a darker line.
pub fn grown_outline(path: &BezPath, grow: f64) -> BezPath {
    if grow == 0.0 {
        return path.clone();
    }
    let mut rings: Vec<Vec<Point>> = Vec::new();
    vectorcraft_geom::kurbo::flatten(path, 0.1, |el| match el {
        vectorcraft_geom::PathEl::MoveTo(p) => rings.push(vec![p]),
        vectorcraft_geom::PathEl::LineTo(p) => {
            if let Some(r) = rings.last_mut()
                && r.last().is_none_or(|q| (*q - p).hypot() > 1e-9)
            {
                r.push(p);
            }
        }
        _ => {}
    });
    let mut out = BezPath::new();
    for mut r in rings {
        if r.len() > 1 && r.first().zip(r.last()).is_some_and(|(a, b)| (*a - *b).hypot() <= 1e-9) {
            r.pop();
        }
        let n = r.len();
        if n < 3 {
            continue;
        }
        // (d.y, -d.x) points out of a ring with a positive shoelace sum (clockwise on a y-down screen).
        let area: f64 = (0..n).map(|i| r[i].to_vec2().cross(r[(i + 1) % n].to_vec2())).sum();
        let side = if area > 0.0 { 1.0 } else { -1.0 };
        let normal = |a: Point, b: Point| {
            let d = b - a;
            let l = d.hypot();
            if l > 1e-12 { Vec2::new(d.y, -d.x) * (side / l) } else { Vec2::ZERO }
        };
        for i in 0..n {
            let (prev, p, next) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
            let (a, b) = (normal(prev, p), normal(p, next));
            let sum = a + b;
            let k = 1.0 + a.dot(b);
            let mut d = if k > 1e-6 { sum * (grow / k) } else { a * grow };
            if d.hypot() > 2.0 * grow {
                d = d * (2.0 * grow / d.hypot());
            }
            let q = p + d;
            if i == 0 {
                out.move_to(q);
            } else {
                out.line_to(q);
            }
        }
        out.close_path();
    }
    out
}

/// Porter-Duff source-over on premultiplied RGBA. Later quads (larger u) are on top.
pub fn source_over(src: vello_cpu::color::PremulRgba8, dst: vello_cpu::color::PremulRgba8) -> vello_cpu::color::PremulRgba8 {
    let inverse = 255 - u32::from(src.a);
    let channel = |s: u8, d: u8| (u32::from(s) + (u32::from(d) * inverse + 127) / 255).min(255) as u8;
    vello_cpu::color::PremulRgba8 { r: channel(src.r, dst.r), g: channel(src.g, dst.g), b: channel(src.b, dst.b), a: channel(src.a, dst.a) }
}
pub fn visit_quad_rows(
    w: usize,
    h: usize,
    p: [Point; 4],
    c: [[f32; 4]; 4],
    rows: std::ops::Range<usize>,
    mut visit: impl FnMut(usize, vello_cpu::color::PremulRgba8),
) {
    if !p.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return;
    }
    let (min_y, max_y) = p.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| (a.min(q.y), b.max(q.y)));
    let first = ((min_y - 0.5).ceil().max(0.0) as usize).max(rows.start);
    let last = ((max_y - 0.5).ceil().max(0.0) as usize).min(h).min(rows.end);
    for y in first..last {
        let yc = y as f64 + 0.5;
        let mut xs = [0.0f64; 4];
        let mut n = 0;
        for i in 0..4 {
            let (a, b) = (p[i], p[(i + 1) % 4]);
            if (a.y <= yc) != (b.y <= yc) {
                xs[n] = a.x + (yc - a.y) * (b.x - a.x) / (b.y - a.y);
                n += 1;
            }
        }
        let xs = &mut xs[..n];
        xs.sort_by(f64::total_cmp);
        for [a, b] in xs.as_chunks::<2>().0 {
            let from = (a - 0.5).ceil().clamp(0.0, w as f64) as usize;
            let to = (b - 0.5).ceil().clamp(0.0, w as f64) as usize;
            let row = y * w;
            for x in from..to {
                visit(row + x, shade(p, &c, Point::new(x as f64 + 0.5, yc)));
            }
        }
    }
}

/// The colour at `q` in quad `p` with corner colours `c` (premultiplied, 0–255): the corners'
/// colours mixed by `q`'s barycentric weights in the quad's triangle 0-1-2 or 0-2-3, whichever
/// holds it. A tessellated quad is a few pixels across, so the split along its diagonal doesn't show.
fn shade(p: [Point; 4], c: &[[f32; 4]; 4], q: Point) -> vello_cpu::color::PremulRgba8 {
    let weights = |a: Point, b: Point, d: Point| -> Option<[f64; 3]> {
        let det = (b.x - a.x) * (d.y - a.y) - (d.x - a.x) * (b.y - a.y);
        if det.abs() < 1e-12 {
            return None;
        }
        let wb = ((q.x - a.x) * (d.y - a.y) - (d.x - a.x) * (q.y - a.y)) / det;
        let wd = ((b.x - a.x) * (q.y - a.y) - (q.x - a.x) * (b.y - a.y)) / det;
        Some([1.0 - wb - wd, wb, wd])
    };
    let inside = |w: &[f64; 3]| w.iter().all(|w| *w >= -1e-6);
    let first = weights(p[0], p[1], p[2]).map(|w| (w, [0, 1, 2]));
    let second = weights(p[0], p[2], p[3]).map(|w| (w, [0, 2, 3]));
    // The triangle holding `q`, else (at the quad's edge, or a folded quad) the nearer one.
    let pick = match (first, second) {
        (Some(a), _) if inside(&a.0) => Some(a),
        (_, Some(b)) if inside(&b.0) => Some(b),
        (Some(a), Some(b)) => Some(if a.0.iter().fold(0.0f64, |m, w| m.min(*w)) >= b.0.iter().fold(0.0f64, |m, w| m.min(*w)) { a } else { b }),
        (a, b) => a.or(b),
    };
    let mix = match pick {
        Some((w, idx)) => {
            let w = w.map(|w| w.clamp(0.0, 1.0));
            let sum = w.iter().sum::<f64>().max(1e-12);
            std::array::from_fn(|ch| (0..3).map(|k| c[idx[k]][ch] * (w[k] / sum) as f32).sum::<f32>())
        }
        None => std::array::from_fn(|ch| c.iter().map(|corner| corner[ch]).sum::<f32>() / 4.0),
    };
    let [r, g, b, a] = mix.map(|v| v.round().clamp(0.0, 255.0) as u8);
    vello_cpu::color::PremulRgba8 { r: r.min(a), g: g.min(a), b: b.min(a), a }
}

/// Give each pixel no quad covered the colour of a covered neighbour: the outline's antialiased
/// edge samples pixels whose centres fall just outside the quads, which would otherwise fade it.
/// → the pixels covered now (the given ones and those just given a colour).
pub fn spread_to_edges(px: &mut [vello_cpu::color::PremulRgba8], filled: Vec<bool>, w: usize, h: usize) -> Vec<bool> {
    let mut now = filled.clone();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if filled.get(i).copied().unwrap_or(true) {
                continue;
            }
            let near = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)];
            if let Some(j) = near.into_iter().flatten().find(|j| filled.get(*j).copied().unwrap_or(false))
                && let Some(c) = px.get(j).copied()
                && let Some(d) = px.get_mut(i)
            {
                *d = c;
                if let Some(k) = now.get_mut(i) {
                    *k = true;
                }
            }
        }
    }
    now
}

/// Gradient grid produced by SDF Meta, in the composition's local frame.
#[derive(Clone, Debug, PartialEq)]
pub struct GridPoint { pub p: Point, pub color: Color, pub opacity: f32, pub handles: [Vec2; 4] }
#[derive(Clone, Debug, PartialEq)]
pub struct GradientGrid { pub rows: u32, pub cols: u32, pub points: Vec<GridPoint> }
impl GradientGrid {
    pub fn from_grid(us: &[f64], vs: &[f64], s: &dyn Fn(f64, f64) -> Point, color: &dyn Fn(usize, usize, Point) -> (Color, f32)) -> Self {
        let (rows, cols) = (vs.len().saturating_sub(1), us.len().saturating_sub(1));
        let eps = 1e-3;
        let mut points = Vec::with_capacity(us.len() * vs.len());
        for (r, &v) in vs.iter().enumerate() {
            for (c, &u) in us.iter().enumerate() {
                let p = s(u, v);
                let d_u = (s((u + eps).min(1.0), v) - s((u - eps).max(0.0), v)) / ((u + eps).min(1.0) - (u - eps).max(0.0));
                let d_v = (s(u, (v + eps).min(1.0)) - s(u, (v - eps).max(0.0))) / ((v + eps).min(1.0) - (v - eps).max(0.0));
                // A third of the way to the neighbouring line along the tangent; outward handles on
                // the border are unused, so they stay at the point.
                let h = |d: Vec2, from: f64, to: Option<&f64>| to.map_or(Vec2::ZERO, |to| d * ((to - from) / 3.0));
                let handles = [
                    h(d_u, u, us.get(c + 1)),
                    h(d_u, u, c.checked_sub(1).map(|i| &us[i])),
                    h(d_v, v, vs.get(r + 1)),
                    h(d_v, v, r.checked_sub(1).map(|i| &vs[i])),
                ];
                let (color, opacity) = color(r, c, p);
                points.push(GridPoint { p, color, opacity, handles });
            }
        }
        Self { rows: rows as u32, cols: cols as u32, points }
    }

    pub const MAX_QUADS: usize = 1 << 20;
    fn idx(&self, r: usize, c: usize) -> usize { r * (self.cols as usize + 1) + c }
    fn patches(&self) -> usize { (self.rows as usize).saturating_mul(self.cols as usize) }
    fn is_valid(&self) -> bool {
        self.rows > 0 && self.cols > 0 && self.patches() <= Self::MAX_QUADS
            && (self.rows as usize).checked_add(1).and_then(|r| (self.cols as usize).checked_add(1).and_then(|c| r.checked_mul(c))) == Some(self.points.len())
    }
    fn edge_u(&self, r: usize, c: usize) -> CubicBez {
        let (a, b) = (&self.points[self.idx(r, c)], &self.points[self.idx(r, c + 1)]);
        CubicBez::new(a.p, a.p + a.handles[0], b.p + b.handles[1], b.p)
    }
    /// Vertical edge from (r, c) to (r+1, c).
    fn edge_v(&self, r: usize, c: usize) -> CubicBez {
        let (a, b) = (&self.points[self.idx(r, c)], &self.points[self.idx(r + 1, c)]);
        CubicBez::new(a.p, a.p + a.handles[2], b.p + b.handles[3], b.p)
    }

    /// Coons patch point of patch (r, c) at local (u, v).
    fn eval(&self, r: usize, c: usize, u: f64, v: f64) -> Point {
        let (t, b) = (self.edge_u(r, c).eval(u), self.edge_u(r + 1, c).eval(u));
        let (l, rr) = (self.edge_v(r, c).eval(v), self.edge_v(r, c + 1).eval(v));
        let p00 = self.points[self.idx(r, c)].p.to_vec2();
        let p10 = self.points[self.idx(r, c + 1)].p.to_vec2();
        let p01 = self.points[self.idx(r + 1, c)].p.to_vec2();
        let p11 = self.points[self.idx(r + 1, c + 1)].p.to_vec2();
        ((1.0 - v) * t.to_vec2() + v * b.to_vec2() + (1.0 - u) * l.to_vec2() + u * rr.to_vec2()
            - ((1.0 - u) * (1.0 - v) * p00 + u * (1.0 - v) * p10 + (1.0 - u) * v * p01 + u * v * p11))
            .to_point()
    }

    /// Bilinear colour and opacity of patch (r, c) at local (u, v). Corners all in CMYK (or all
    /// grey) mix in that space, as a PDF shading mixes in its own colour space: the inks come out
    /// exact, and a CMYK document separates no colour to draw them. Other corners mix in RGB.
    fn color_at(&self, r: usize, c: usize, u: f64, v: f64) -> (Color, f32) {
        let q =
            [&self.points[self.idx(r, c)], &self.points[self.idx(r, c + 1)], &self.points[self.idx(r + 1, c)], &self.points[self.idx(r + 1, c + 1)]];
        let w = [(1.0 - u) * (1.0 - v), u * (1.0 - v), (1.0 - u) * v, u * v];
        let op = q.iter().zip(w).map(|(p, w)| p.opacity * w as f32).sum();
        let cmyk: Option<Vec<[f32; 4]>> =
            q.iter().map(|p| if let Color::Cmyk { c, m, y, k } = p.color { Some([c, m, y, k]) } else { None }).collect();
        if let Some(inks) = cmyk {
            let mut mix = [0.0f32; 4];
            for (ink, w) in inks.iter().zip(w) {
                for (m, x) in mix.iter_mut().zip(ink) {
                    *m += x * w as f32;
                }
            }
            let [c, m, y, k] = mix;
            return (Color::Cmyk { c, m, y, k }, op);
        }
        let grey: Option<Vec<f32>> = q.iter().map(|p| if let Color::Gray { k } = p.color { Some(k) } else { None }).collect();
        if let Some(ks) = grey {
            return (Color::Gray { k: ks.iter().zip(w).map(|(k, w)| k * w as f32).sum() }, op);
        }
        let mut rgb = [0.0f32; 3];
        for (p, w) in q.iter().zip(w) {
            for (ch, x) in rgb.iter_mut().zip(p.color.to_rgb()) {
                *ch += x * w as f32;
            }
        }
        (Color::rgb(rgb[0], rgb[1], rgb[2]), op)
    }

    /// The quads per patch side [`Self::quads`] cuts at when `n` is asked: 1 to 64, and coarser
    /// where the patches at `n` would pass [`Self::MAX_QUADS`] (a quad per patch is the least).
    fn subdivision(&self, n: usize) -> usize {
        n.clamp(1, 64).min(((Self::MAX_QUADS / self.patches().max(1)) as f64).sqrt() as usize).max(1)
    }

    /// Tessellate into `n`×`n` quads per patch ([`Self::subdivision`]), each coloured at its centre
    /// and its corners.
    pub fn quads(&self, n: usize) -> Vec<MeshQuad> {
        if !self.is_valid() {
            return vec![];
        }
        let n = self.subdivision(n);
        let mut out = Vec::with_capacity(self.patches() * n * n);
        let mut grid = vec![Point::ZERO; (n + 1) * (n + 1)];
        let mut colors = vec![(Color::default(), 0.0f32); (n + 1) * (n + 1)];
        for r in 0..self.rows as usize {
            for c in 0..self.cols as usize {
                for j in 0..=n {
                    for i in 0..=n {
                        let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
                        grid[j * (n + 1) + i] = self.eval(r, c, u, v);
                        colors[j * (n + 1) + i] = self.color_at(r, c, u, v);
                    }
                }
                for j in 0..n {
                    for i in 0..n {
                        let (color, opacity) = self.color_at(r, c, (i as f64 + 0.5) / n as f64, (j as f64 + 0.5) / n as f64);
                        let g = |a: usize, b: usize| grid[b * (n + 1) + a];
                        let k = |a: usize, b: usize| colors[b * (n + 1) + a];
                        out.push(MeshQuad {
                            pts: [g(i, j), g(i + 1, j), g(i + 1, j + 1), g(i, j + 1)],
                            color,
                            opacity,
                            corners: [k(i, j), k(i + 1, j), k(i + 1, j + 1), k(i, j + 1)],
                        });
                    }
                }
            }
        }
        out
    }

}

/// A rectangular ROI in the same global pixel coordinates as `view`.
/// Pixel centers are (x + 0.5, y + 0.5), including for independent scanline calls.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub view: Affine,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub threads: u16,
}
impl Request {
    pub fn validate(&self) -> Result<(), String> {
        if self.width == 0 || self.height == 0 || self.width > u32::from(u16::MAX) - 4 || self.height > u32::from(u16::MAX) - 4
            || (u64::from(self.width) + 4) * (u64::from(self.height) + 4) > MESH_RASTER_MAX_PIXELS as u64
            || !self.view.as_coeffs().iter().chain(self.view.inverse().as_coeffs().iter()).all(|v| v.is_finite())
        { return Err("invalid raster request or ROI exceeds 4 MP (including halo); split it into smaller tiles".into()); }
        Ok(())
    }
    fn local_view(self, halo: u16) -> Affine {
        Affine::translate((f64::from(halo) - f64::from(self.x), f64::from(halo) - f64::from(self.y))) * self.view
    }
    pub fn point(self, x: u32, y: u32) -> Point {
        self.view.inverse() * Point::new(f64::from(self.x) + f64::from(x) + 0.5, f64::from(self.y) + f64::from(y) + 0.5)
    }
}

/// Row-major display-sRGB premultiplied RGBA8, tightly packed, transparent outside the object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}
impl Raster {
    /// Compatibility conversion only: expands the existing 8-bit CPU result to [0,1] floats.
    /// This is display-sRGB premultiplied, NOT linear-light or native float rendering.
    pub fn rgba32f(&self) -> Vec<f32> { self.pixels.iter().map(|v| f32::from(*v) / 255.0).collect() }
}

fn display_color(color: &Color, opacity: f32) -> peniko::Color {
    let [r, g, b, a] = color.to_rgba8(opacity);
    peniko::Color::from_rgba8(r, g, b, a)
}
fn new_context(w: u16, h: u16) -> RenderContext {
    // Parallel scan conversion is managed by the shared worker policy, not nested inside Vello.
    RenderContext::new_with(w, h, vello_cpu::RenderSettings { num_threads: 0, ..Default::default() })
}
fn finish(mut ctx: RenderContext) -> vello_cpu::Pixmap {
    ctx.flush();
    let mut pm = vello_cpu::Pixmap::new(ctx.width(), ctx.height());
    ctx.render_with(&mut pm, &mut vello_cpu::Resources::new(), vello_cpu::RasterizerSettings { render_mode: vello_cpu::RenderMode::OptimizeQuality, ..Default::default() });
    pm
}
fn crop(pm: &vello_cpu::Pixmap, request: Request, halo: u16) -> Raster {
    let stride = usize::from(pm.width()) * 4;
    let h = usize::from(halo);
    let row = request.width as usize * 4;
    let mut pixels = Vec::with_capacity(row * request.height as usize);
    for y in 0..request.height as usize {
        let start = (y + h) * stride + h * 4;
        pixels.extend_from_slice(&pm.data_as_u8_slice()[start..start + row]);
    }
    Raster { width: request.width, height: request.height, pixels }
}

pub fn transparent(request: Request) -> Result<Raster, String> {
    request.validate()?;
    Ok(Raster { width: request.width, height: request.height, pixels: vec![0; request.width as usize * request.height as usize * 4] })
}

/// Draw prepared colored quads into a standalone ROI using the same CPU algorithm as VectorCraft.
/// The halo retains neighbouring edge colors when the caller requests independent tiles/rows.
pub fn rasterize_quads(outline: &BezPath, quads: &[MeshQuad], request: Request, opacity: f32, strip_pixels: bool, even_odd: bool) -> Result<Raster, String> {
    request.validate()?;
    if !opacity.is_finite() { return Err("invalid opacity".into()); }
    let halo = 2;
    let mut ctx = new_context(request.width as u16 + 2 * halo, request.height as u16 + 2 * halo);
    ctx.set_fill_rule(if even_odd { peniko::Fill::EvenOdd } else { peniko::Fill::NonZero });
    if !draw_colored_quads(&mut ctx, request.local_view(halo), outline, quads,
        QuadOptions { alpha: opacity.clamp(0.0, 1.0), grow: 0.0, strip_pixels, threads: request.threads }, &display_color) {
        return Err("colored quad raster exceeds CPU limits".into());
    }
    Ok(crop(&finish(ctx), request, halo))
}

/// Rasterize path coverage with an arbitrary host-provided straight-alpha sRGB sampler.
/// `sample` is called in object coordinates; it may resolve raster assets or patterns.
pub fn rasterize_fill(outline: &BezPath, request: Request, even_odd: bool, mut sample: impl FnMut(Point) -> [f32; 4]) -> Result<Raster, String> {
    request.validate()?;
    let halo = 2;
    let mut ctx = new_context(request.width as u16 + 2 * halo, request.height as u16 + 2 * halo);
    ctx.set_transform(request.local_view(halo));
    ctx.set_fill_rule(if even_odd { peniko::Fill::EvenOdd } else { peniko::Fill::NonZero });
    ctx.set_paint(peniko::Color::WHITE);
    ctx.fill_path(outline);
    let mut raster = crop(&finish(ctx), request, halo);
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let inverse = request.view.inverse();
    for (i, pixel) in raster.pixels.chunks_exact_mut(4).enumerate() {
        if pixel[3] == 0 { continue; }
        let x = i % request.width as usize;
        let y = i / request.width as usize;
        let p = inverse * Point::new(f64::from(request.x) + x as f64 + 0.5, f64::from(request.y) + y as f64 + 0.5);
        let [r, g, b, a] = sample(p);
        let a = a.clamp(0.0, 1.0) * f32::from(pixel[3]) / 255.0;
        pixel.copy_from_slice(&[q(r.clamp(0.0, 1.0) * a), q(g.clamp(0.0, 1.0) * a), q(b.clamp(0.0, 1.0) * a), q(a)]);
    }
    Ok(raster)
}

/// Prepared solid or gradient sampler. Patterns require a host resource resolver instead.
pub fn paint_sampler(paint: &vectorcraft_color::Paint, bounds: vectorcraft_geom::Rect) -> Result<impl Fn(Point) -> [f32; 4] + '_, String> {
    use vectorcraft_color::{Paint, GradientKind};
    if matches!(paint, Paint::Pattern { .. }) { return Err("pattern paint requires a host sampler".into()); }
    let freeform = match paint {
        Paint::Gradient(g) if g.gradient.kind == GradientKind::Freeform => Some(g.freeform_on(bounds).model_field(1.0)),
        _ => None,
    };
    Ok(move |p| {
        let (color, a) = match paint {
            Paint::Solid { color, .. } => (*color, 1.0),
            Paint::Gradient(g) => match &freeform {
                Some(field) => field.sample(p),
                None => g.gradient.sample(g.resolve(bounds).param_at(g.gradient.kind, p) as f32),
            },
            _ => (Color::BLACK, 0.0),
        };
        let [r, g, b] = color.to_rgb();
        [r, g, b, a]
    })
}

/// Composite a source image over a destination in the shared premultiplied RGBA8 representation.
pub fn over(target: &mut Raster, source: &Raster) -> Result<(), String> {
    if target.width != source.width || target.height != source.height || target.pixels.len() != source.pixels.len() || target.pixels.len() % 4 != 0 {
        return Err("raster dimensions differ".into());
    }
    for (d, s) in target.pixels.chunks_exact_mut(4).zip(source.pixels.chunks_exact(4)) {
        let inv = 255 - u32::from(s[3]);
        for k in 0..4 { d[k] = (u32::from(s[k]) + (u32::from(d[k]) * inv + 127) / 255).min(255) as u8; }
    }
    Ok(())
}

/// The native SDF contour clips its gradient grid. Geometry is prepared in the local frame;
/// use the composition's frame as part of request.view.
pub fn rasterize_meta(meta: &crate::sdf_meta::Rendered, request: Request, subdivisions: usize) -> Result<Raster, String> {
    let quads = meta.mesh.quads(subdivisions);
    rasterize_quads(&meta.outline.to_bezpath(), &quads, request, 1.0, false, true)
}
