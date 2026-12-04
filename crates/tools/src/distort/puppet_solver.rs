//! Independent Puppet Warp solvers sharing rest mesh and mapping. ARAP/PBD use
//! flexible point attachments, with absolute nearest-side offsets for crowded pins.
use super::arap::{self, Mesh, Pin};
use vectorcraft_geom::{Point, Vec2};

mod local_global;
mod pbd;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Method {
    #[default]
    Basic,
    Pbd,
    Arap,
}

impl Method {
    pub const ALL: [Self; 3] = [Self::Basic, Self::Pbd, Self::Arap];

    pub fn name(self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::Pbd => "PBD",
            Self::Arap => "ARAP",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|method| method.name().eq_ignore_ascii_case(value))
    }

    pub fn deform(self, mesh: &Mesh, pins: &[Pin]) -> Vec<Point> {
        match self {
            Self::Basic => basic(mesh, pins),
            Self::Pbd => pbd::deform(mesh, pins),
            Self::Arap => local_global::deform(mesh, pins),
        }
    }
}

fn basic(mesh: &Mesh, pins: &[Pin]) -> Vec<Point> {
    arap::deform(mesh, pins)
}

#[derive(Clone)]
struct Bound {
    vertices: [usize; 3],
    weights: [f64; 3],
    rest: Point,
    target: Point,
    /// Rotation hints are soft; they must not turn a pin's triangle into a rigid patch.
    strength: f64,
    offset: Option<EdgeOffset>,
}

#[derive(Clone)]
struct EdgeOffset {
    a: usize,
    b: usize,
    distance: f64,
    normal: Vec2,
}

impl Bound {
    fn offset_at(&self, positions: &[Point]) -> Vec2 {
        self.offset.as_ref().map_or(Vec2::ZERO, |edge| {
            let d = positions[edge.b] - positions[edge.a];
            let length = d.hypot();
            let normal = if length > 1e-12 { Vec2::new(-d.y, d.x) / length } else { edge.normal };
            normal * edge.distance
        })
    }

    /// Crowded pins use an absolute normal offset, not a barycentric height
    /// that grows when the opposite vertex moves away from the nearest side.
    fn position(&self, positions: &[Point]) -> Point {
        let mut p = self.offset_at(positions);
        for k in 0..3 {
            p += positions[self.vertices[k]].to_vec2() * self.weights[k];
        }
        p.to_point()
    }

    fn edge_bound(mesh: &Mesh, vertices: [usize; 3], rest: Point) -> Option<([f64; 3], EdgeOffset)> {
        let mut best: Option<(f64, [f64; 3], EdgeOffset)> = None;
        for k in 0..3 {
            let j = (k + 1) % 3;
            let (a, b) = (vertices[k], vertices[j]);
            let delta = mesh.verts[b] - mesh.verts[a];
            let length2 = delta.hypot2();
            if length2 <= 1e-20 {
                continue;
            }
            let t = ((rest - mesh.verts[a]).dot(delta) / length2).clamp(0.0, 1.0);
            let projection = mesh.verts[a] + delta * t;
            let distance2 = projection.distance_squared(rest);
            if best.as_ref().is_none_or(|v| distance2 < v.0) {
                let normal = Vec2::new(-delta.y, delta.x) / length2.sqrt();
                let mut weights = [0.0; 3];
                weights[k] = 1.0 - t;
                weights[j] = t;
                best = Some((distance2, weights, EdgeOffset { a, b, distance: (rest - projection).dot(normal), normal }));
            }
        }
        best.map(|(_, weights, edge)| (weights, edge))
    }
}

/// Component-local preparation prevents a pin on one island affecting another.
struct Prepared {
    bounds: Vec<Bound>,
    active: Vec<bool>,
    initial: Vec<Point>,
    pin_count: Vec<usize>,
}

impl Prepared {
    fn new(mesh: &Mesh, pins: &[Pin]) -> Self {
        let n = mesh.verts.len();
        let mut adjacency = vec![Vec::new(); n];
        for &[a, b, c] in &mesh.tris {
            for (i, j) in [(a, b), (b, c), (c, a)] {
                adjacency[i].push(j);
                adjacency[j].push(i);
            }
        }
        let mut component = vec![usize::MAX; n];
        let mut count = 0;
        let mut stack = Vec::new();
        for i in 0..n {
            if component[i] != usize::MAX {
                continue;
            }
            component[i] = count;
            stack.push(i);
            while let Some(j) = stack.pop() {
                for &k in &adjacency[j] {
                    if component[k] == usize::MAX {
                        component[k] = count;
                        stack.push(k);
                    }
                }
            }
            count += 1;
        }
        let valid: Vec<_> = pins
            .iter()
            .filter(|p| {
                p.rest.x.is_finite() && p.rest.y.is_finite() && p.target.x.is_finite() && p.target.y.is_finite() && p.angle.is_none_or(f64::is_finite)
            })
            .collect();
        let mut pin_count = vec![0; mesh.tris.len()];
        for pin in &valid {
            if let Some((t, _)) = mesh.locate(pin.rest) {
                pin_count[t] += 1;
            }
        }
        let bounds: Vec<_> = valid
            .into_iter()
            .flat_map(|p| p.constraints(mesh.cell).enumerate())
            .filter_map(|(hint, (rest, target))| {
                let (t, mut weights) = mesh.locate(rest)?;
                let vertices = mesh.tris[t];
                let mut offset = None;
                if hint == 0
                    && pin_count[t] > 1
                    && let Some((edge_weights, edge)) = Bound::edge_bound(mesh, vertices, rest)
                {
                    weights = edge_weights;
                    offset = Some(edge);
                }
                Some(Bound { vertices, weights, rest, target, strength: if hint == 0 { 1.0 } else { 1e-6 }, offset })
            })
            .collect();
        let mut groups = vec![Vec::new(); count];
        for b in &bounds {
            groups[component[b.vertices[0]]].push(b);
        }
        let mut transforms = vec![(Point::ZERO, Point::ZERO, (0.0, 1.0)); count];
        for (i, group) in groups.iter().enumerate() {
            if group.is_empty() {
                continue;
            }
            let mut rest = Vec2::ZERO;
            let mut target = Vec2::ZERO;
            for b in group {
                rest += b.rest.to_vec2();
                target += b.target.to_vec2();
            }
            let rest = (rest / group.len() as f64).to_point();
            let target = (target / group.len() as f64).to_point();
            let (mut dot, mut cross) = (0.0, 0.0);
            for b in group {
                let r = b.rest - rest;
                let t = b.target - target;
                dot += r.dot(t);
                cross += r.x * t.y - r.y * t.x;
            }
            transforms[i] = (rest, target, cross.atan2(dot).sin_cos());
        }
        let active: Vec<_> = component.iter().map(|&c| !groups[c].is_empty()).collect();
        let initial = mesh
            .verts
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                if !active[i] {
                    return p;
                }
                let (r, t, rotation) = transforms[component[i]];
                t + rotate(p - r, rotation)
            })
            .collect();
        Self { bounds, active, initial, pin_count }
    }

    fn edges(&self, mesh: &Mesh) -> Vec<(usize, usize, f64)> {
        let mut edges = std::collections::BTreeMap::new();
        for (t, tri) in mesh.tris.iter().enumerate() {
            if !self.active[tri[0]] {
                continue;
            }
            // A pin is a point constraint. Reduce local shape resistance instead
            // of carrying its complete coarse triangle as a rigid block.
            let weight = if self.pin_count[t] > 0 { 0.2_f64 } else { 1.0 };
            for k in 0..3 {
                let (i, j) = (tri[k], tri[(k + 1) % 3]);
                let current = edges.entry((i.min(j), i.max(j))).or_insert(weight);
                *current = current.min(weight);
            }
        }
        edges.into_iter().map(|((i, j), weight)| (i, j, weight)).collect()
    }
}

fn rotate(v: Vec2, (s, c): (f64, f64)) -> Vec2 {
    Vec2::new(c * v.x - s * v.y, s * v.x + c * v.y)
}

#[cfg(test)]
mod tests;
