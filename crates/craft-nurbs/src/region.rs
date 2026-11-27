//! Native distance-based NURBS regions, independent of document storage.
use crate::{NodeId, colored::Profile};
use serde::{Deserialize, Serialize};
use vectorcraft_geom::{Affine, BezPath, Point, Rect};
#[cfg(test)]
use vectorcraft_geom::Shape;
use crate::NurbsPath;

/// Resolve a native periodic curve and its placement in the source coordinate system.
pub trait Sources {
    fn periodic_curve(&self, id: NodeId) -> Option<(&NurbsPath, Affine)>;
}

// VectorCraft's immutable snapshots and other host Arc stores retain the same resolver API.
impl<T: Sources + ?Sized> Sources for std::sync::Arc<T> {
    fn periodic_curve(&self, id: NodeId) -> Option<(&NurbsPath, Affine)> { (**self).periodic_curve(id) }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Wire", into = "Wire")]
pub struct Region {
    pub outer: Option<NodeId>,
    pub inner: Option<NodeId>,
    pub profile: Profile,
    /// Placement of the derived fill relative to its linked source curves.
    pub frame: Affine,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    outer: Option<NodeId>,
    inner: Option<NodeId>,
    profile: Profile,
    #[serde(default)]
    frame: Affine,
}
impl TryFrom<Wire> for Region {
    type Error = String;
    fn try_from(w: Wire) -> Result<Self, String> {
        if !w.profile.valid(0.0, 1.0) || !w.frame.as_coeffs().iter().all(|v| v.is_finite()) {
            return Err("alpha spline needs 2..128 ordered finite points, x/y in [0,1], with x endpoints 0 and 1".into());
        }
        Ok(Self { outer: w.outer, inner: w.inner, profile: w.profile, frame: w.frame })
    }
}
impl From<Region> for Wire {
    fn from(r: Region) -> Self {
        Self { outer: r.outer, inner: r.inner, profile: r.profile, frame: r.frame }
    }
}
impl Region {
    pub fn new(outer: NodeId, inner: NodeId) -> Self {
        Self { outer: Some(outer), inner: Some(inner), profile: Profile { points: vec![[0.0, 1.0], [1.0, 0.0]] }, frame: Affine::IDENTITY }
    }
    /// An invalid relationship is an empty object, not a failed document edit.
    pub fn problem(&self, doc: &impl Sources) -> Option<String> {
        if self.outer.is_some() && self.outer == self.inner {
            return Some("Outer and inner sources must differ".into());
        }
        for (role, id) in [("Outer", self.outer), ("Inner", self.inner)] {
            let Some(id) = id else { return Some(format!("{role} curve is not assigned")) };
            if doc.periodic_curve(id).is_none() {
                return Some(format!("{role} source {id} is missing or is not a periodic NURBS curve"));
            }
        }
        None
    }
    pub fn outlines(&self, doc: &impl Sources) -> Result<(BezPath, BezPath), String> {
        if let Some(e) = self.problem(doc) {
            return Err(e);
        }
        let path = |id: Option<NodeId>| -> Result<BezPath, String> {
            let (curve, xf) = id.and_then(|id| doc.periodic_curve(id)).ok_or("missing periodic NURBS source")?;
            let mut bp = curve.to_bezpath(0.025).map_err(|e| e.to_string())?;
            bp.apply_affine(xf);
            Ok(bp)
        };
        Ok((path(self.outer)?, path(self.inner)?))
    }
}
#[derive(Clone, Copy)]
struct Edge {
    a: Point,
    b: Point,
}
struct Tree {
    bounds: Rect,
    edges: Vec<Edge>,
    children: Option<Box<[Tree; 2]>>,
}
impl Tree {
    fn build(mut edges: Vec<Edge>) -> Self {
        let bounds = edges.iter().fold(Rect::new(f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |b, e| {
            Rect::new(b.x0.min(e.a.x).min(e.b.x), b.y0.min(e.a.y).min(e.b.y), b.x1.max(e.a.x).max(e.b.x), b.y1.max(e.a.y).max(e.b.y))
        });
        if edges.len() <= 8 {
            return Self { bounds, edges, children: None };
        }
        let horizontal = bounds.width() >= bounds.height();
        let center = |e: &Edge| if horizontal { e.a.x + e.b.x } else { e.a.y + e.b.y };
        edges.sort_unstable_by(|a, b| center(a).total_cmp(&center(b)));
        let right = edges.split_off(edges.len() / 2);
        Self { bounds, edges: vec![], children: Some(Box::new([Self::build(edges), Self::build(right)])) }
    }
    fn from_path(path: &BezPath, tolerance: f64) -> Result<Self, String> {
        let mut edges = vec![];
        let mut last = Point::ZERO;
        let mut start = Point::ZERO;
        let mut overflow = false;
        vectorcraft_geom::kurbo::flatten(path.iter(), tolerance, |el| {
            if edges.len() >= 32768 {
                overflow = true;
                return;
            }
            match el {
                vectorcraft_geom::kurbo::PathEl::MoveTo(p) => {
                    last = p;
                    start = p;
                }
                vectorcraft_geom::kurbo::PathEl::LineTo(p) => {
                    if p != last {
                        edges.push(Edge { a: last, b: p });
                    }
                    last = p;
                }
                vectorcraft_geom::kurbo::PathEl::ClosePath => {
                    if last != start {
                        edges.push(Edge { a: last, b: start });
                    }
                    last = start;
                }
                _ => {}
            }
        });
        if overflow || edges.is_empty() || edges.iter().any(|e| !e.a.x.is_finite() || !e.a.y.is_finite() || !e.b.x.is_finite() || !e.b.y.is_finite())
        {
            return Err("empty, non-finite or excessively complex NURBS boundary".into());
        }
        Ok(Self::build(edges))
    }
    fn box_distance(&self, p: Point) -> f64 {
        let x = (self.bounds.x0 - p.x).max(0.0).max(p.x - self.bounds.x1);
        let y = (self.bounds.y0 - p.y).max(0.0).max(p.y - self.bounds.y1);
        x * x + y * y
    }
    fn nearest(&self, p: Point, best: &mut f64) {
        if self.box_distance(p) > *best {
            return;
        }
        if let Some(c) = &self.children {
            let (a, b) = if c[0].box_distance(p) < c[1].box_distance(p) { (&c[0], &c[1]) } else { (&c[1], &c[0]) };
            a.nearest(p, best);
            b.nearest(p, best);
        } else {
            for e in &self.edges {
                let v = e.b - e.a;
                let n = v.hypot2();
                let t = if n > 0.0 { ((p - e.a).dot(v) / n).clamp(0.0, 1.0) } else { 0.0 };
                *best = (*best).min((p - (e.a + v * t)).hypot2());
            }
        }
    }
    fn winding(&self, p: Point) -> i32 {
        if p.y < self.bounds.y0 || p.y >= self.bounds.y1 || p.x > self.bounds.x1 {
            return 0;
        }
        if let Some(c) = &self.children {
            return c[0].winding(p) + c[1].winding(p);
        }
        let mut w = 0;
        for e in &self.edges {
            let up = e.a.y <= p.y && e.b.y > p.y;
            let down = e.b.y <= p.y && e.a.y > p.y;
            if up || down {
                let x = e.a.x + (p.y - e.a.y) * (e.b.x - e.a.x) / (e.b.y - e.a.y);
                if x > p.x {
                    w += if up { 1 } else { -1 };
                }
            }
        }
        w
    }
}
/// Bounded spatial index: distance is evaluated on a flattened curve, never on a
/// control polygon. No assumption of concentric, disjoint or nested boundaries.
pub struct Field {
    outer: Tree,
    inner: Tree,
    profile: Profile,
    constant: Option<f64>,
}
impl Field {
    pub fn new(outer: &BezPath, inner: &BezPath, profile: Profile, tolerance: f64) -> Result<Self, String> {
        if !profile.valid(0.0, 1.0) || !tolerance.is_finite() || tolerance <= 0.0 {
            return Err("invalid distance field parameters".into());
        }
        let constant = profile.points.first().map(|p| p[1]).filter(|v| profile.points.iter().all(|p| p[1] == *v));
        Ok(Self { outer: Tree::from_path(outer, tolerance)?, inner: Tree::from_path(inner, tolerance)?, profile, constant })
    }
    pub fn alpha(&self, p: Point) -> f64 {
        if !p.x.is_finite() || !p.y.is_finite() || self.outer.winding(p) == 0 {
            return 0.0;
        }
        if self.constant == Some(1.0) || self.inner.winding(p) != 0 {
            return 1.0;
        }
        if let Some(value) = self.constant {
            return value;
        }
        let (mut outer, mut inner) = (f64::INFINITY, f64::INFINITY);
        self.outer.nearest(p, &mut outer);
        self.inner.nearest(p, &mut inner);
        let (outer, inner) = (outer.sqrt(), inner.sqrt());
        let total = outer + inner;
        if !total.is_finite() || total <= 1e-12 {
            return 1.0;
        }
        self.profile.at(inner / total).clamp(0.0, 1.0)
    }
}
pub fn sample_mask(field: &Field, b: Rect, w: u32, h: u32, threads: u16, cancelled: impl Fn() -> bool + Sync + Send) -> Result<image::RgbaImage, String> {
    if cancelled() {
        return Err("NURBS region computation cancelled".into());
    }
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 16_777_216 || ![b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()) || b.width() <= 0.0 || b.height() <= 0.0 {
        return Err("invalid region raster extent".into());
    }
    let mut pixels = image::RgbaImage::new(w, h);
    let draw = |row: usize, bytes: &mut [u8]| {
        for (i, pixel) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if i % 64 == 0 && cancelled() {
                return;
            }
            let x = i % w as usize;
            let y = row + i / w as usize;
            let p = Point::new(b.x0 + (x as f64 + 0.5) * b.width() / f64::from(w), b.y0 + (y as f64 + 0.5) * b.height() / f64::from(h));
            let v = (255.0 * field.alpha(p)).round() as u8;
            pixel.copy_from_slice(&[v, v, v, 255]);
        }
    };
    let workers = crate::raster_parallel::workers(w as usize * h as usize, threads).min(h as usize).max(1);
    crate::raster_parallel::for_each_band(pixels.as_mut(), w as usize * 4, workers, draw);
    if cancelled() {
        return Err("NURBS region computation cancelled".into());
    }
    Ok(pixels)
}

#[cfg(test)]
mod nurbs_region_tests {
    use super::*;
    fn rectangle(r: Rect) -> BezPath {
        r.to_path(0.01)
    }
    fn linear() -> Profile {
        Profile { points: vec![[0.0, 0.0], [1.0, 1.0]] }
    }
    #[test]
    fn nurbs_region_distance_ratio_and_hard_domain() {
        let outer = rectangle(Rect::new(0.0, 0.0, 100.0, 100.0));
        let inner = rectangle(Rect::new(30.0, 30.0, 70.0, 70.0));
        let f = Field::new(&outer, &inner, linear(), 0.001).unwrap();
        assert_eq!(f.alpha(Point::new(-1.0, 50.0)), 0.0);
        assert_eq!(f.alpha(Point::new(50.0, 50.0)), 1.0);
        assert!((f.alpha(Point::new(10.0, 50.0)) - 2.0 / 3.0).abs() < 1e-10);
        assert!((f.alpha(Point::new(20.0, 50.0)) - 1.0 / 3.0).abs() < 1e-10);
        assert_eq!(f.alpha(Point::new(f64::NAN, 50.0)), 0.0);
    }
    #[test]
    fn nurbs_region_spline_modulates_ratio_not_inner_fill() {
        let outer = rectangle(Rect::new(0.0, 0.0, 100.0, 100.0));
        let inner = rectangle(Rect::new(30.0, 30.0, 70.0, 70.0));
        let profile = Profile { points: vec![[0.0, 0.25], [1.0, 0.25]] };
        let f = Field::new(&outer, &inner, profile, 0.001).unwrap();
        assert_eq!(f.alpha(Point::new(15.0, 50.0)), 0.25);
        assert_eq!(f.alpha(Point::new(50.0, 50.0)), 1.0);
        assert_eq!(f.alpha(Point::new(110.0, 50.0)), 0.0);
    }
    #[test]
    fn nurbs_region_crossing_and_non_nested_contours_clip_to_outer() {
        let outer = rectangle(Rect::new(0.0, 0.0, 100.0, 100.0));
        let inner = rectangle(Rect::new(50.0, 20.0, 150.0, 80.0));
        let f = Field::new(&outer, &inner, linear(), 0.001).unwrap();
        assert_eq!(f.alpha(Point::new(110.0, 50.0)), 0.0);
        assert_eq!(f.alpha(Point::new(75.0, 50.0)), 1.0);
        assert!((f.alpha(Point::new(25.0, 50.0)) - 0.5).abs() < 1e-10);
        let same = Field::new(&outer, &outer, linear(), 0.001).unwrap();
        assert_eq!(same.alpha(Point::new(50.0, 50.0)), 1.0);
    }
    #[test]
    fn nurbs_region_spatial_index_matches_bruteforce() {
        let outer = vectorcraft_geom::kurbo::Circle::new(Point::new(50.0, 50.0), 45.0).to_path(0.01);
        let tree = Tree::from_path(&outer, 0.005).unwrap();
        let mut flattened = BezPath::new();
        vectorcraft_geom::kurbo::flatten(outer.iter(), 0.005, |el| flattened.push(el));
        for x in 0..20 {
            for y in 0..20 {
                let p = Point::new(x as f64 * 5.1, y as f64 * 5.3);
                assert_eq!(tree.winding(p) != 0, flattened.winding(p) != 0, "point {p:?}");
                let mut distance = f64::INFINITY;
                tree.nearest(p, &mut distance);
                assert!((distance.sqrt() - ((p - Point::new(50.0, 50.0)).hypot() - 45.0).abs()).abs() < 0.02);
            }
        }
    }
    #[test]
    fn nurbs_region_rejects_malformed_splines() {
        for points in
            [json_points(vec![]), json_points(vec![[0.0, 0.0]]), json_points(vec![[0.0, 0.0], [0.0, 1.0]]), json_points(vec![[0.0, 0.0], [1.0, 2.0]])]
        {
            assert!(serde_json::from_value::<Region>(serde_json::json!({"outer":2,"inner":3,"profile":points})).is_err());
        }
        let r = Region::new(NodeId(2), NodeId(3));
        assert_eq!(serde_json::from_value::<Region>(serde_json::to_value(&r).unwrap()).unwrap(), r);
    }
    fn json_points(points: Vec<[f64; 2]>) -> serde_json::Value {
        serde_json::json!({"points":points})
    }
}

