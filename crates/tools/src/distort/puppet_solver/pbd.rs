//! Static Position Based Dynamics: distance and signed-area projections, followed
//! by point/nearest-side attachment projections. No time integration or frame history.
//! Müller et al., https://matthias-research.github.io/pages/publications/posBasedDyn.pdf
use super::{Bound, Mesh, Pin, Prepared};
use vectorcraft_geom::{Point, Vec2};

pub(super) fn deform(mesh: &Mesh, pins: &[Pin]) -> Vec<Point> {
    if mesh.verts.is_empty() || pins.is_empty() {
        return mesh.verts.clone();
    }
    let prepared = Prepared::new(mesh, pins);
    if prepared.bounds.is_empty() {
        return mesh.verts.clone();
    }
    let mut areas = Vec::new();
    for (t, &tri) in mesh.tris.iter().enumerate() {
        if !prepared.active[tri[0]] {
            continue;
        }
        areas.push((tri, area(tri.map(|i| mesh.verts[i])), if prepared.pin_count[t] > 0 { 0.2 } else { 1.0 }));
    }
    let edges: Vec<_> = prepared.edges(mesh).into_iter().map(|(i, j, w)| (i, j, (mesh.verts[i] - mesh.verts[j]).hypot(), w)).collect();
    let mut positions = prepared.initial;
    let mut previous = positions.clone();
    let tolerance2 = (mesh.cell * 1e-5).powi(2);
    for round in 0..120 {
        previous.copy_from_slice(&positions);
        // Reverse the sweep on alternate rounds to reduce directional bias.
        for step in 0..edges.len() {
            let index = if round % 2 == 0 { step } else { edges.len() - 1 - step };
            let (i, j, rest, weight) = edges[index];
            let d = positions[j] - positions[i];
            let length = d.hypot();
            if length > 1e-12 {
                let correction = d * (weight * 0.85 * 0.5 * (length - rest) / length);
                positions[i] += correction;
                positions[j] -= correction;
            }
        }
        for &(tri, rest_area, weight) in &areas {
            let p = tri.map(|i| positions[i]);
            let gradient = [
                Vec2::new(p[1].y - p[2].y, p[2].x - p[1].x) * 0.5,
                Vec2::new(p[2].y - p[0].y, p[0].x - p[2].x) * 0.5,
                Vec2::new(p[0].y - p[1].y, p[1].x - p[0].x) * 0.5,
            ];
            let denom: f64 = gradient.iter().map(|g| g.hypot2()).sum();
            if denom > 1e-20 {
                let lambda = weight * 0.35 * (area(p) - rest_area) / denom;
                for k in 0..3 {
                    positions[tri[k]] -= gradient[k] * lambda;
                }
            }
        }
        project_pins(&mut positions, &prepared.bounds, 6);
        let change = positions.iter().zip(&previous).map(|(a, b)| (*a - *b).hypot2()).fold(0.0_f64, f64::max);
        if change < tolerance2 {
            break;
        }
    }
    // Attachments take priority when pins conflict with shape preservation.
    project_pins(&mut positions, &prepared.bounds, 24);
    if positions.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return mesh.verts.clone();
    }
    positions
}

fn area([a, b, c]: [Point; 3]) -> f64 {
    let (u, v) = (b - a, c - a);
    0.5 * (u.x * v.y - u.y * v.x)
}

fn project_pins(positions: &mut [Point], bounds: &[Bound], sweeps: usize) {
    for _ in 0..sweeps {
        // Apply soft rotation hints first; exact point attachments get the last word.
        for b in bounds.iter().filter(|b| b.strength < 1.0).chain(bounds.iter().filter(|b| b.strength >= 1.0)) {
            let current = b.position(positions);
            let mut denom = 0.0;
            for k in 0..3 {
                denom += b.weights[k] * b.weights[k];
            }
            if denom <= 1e-20 {
                continue;
            }
            let relaxation = if b.strength < 1.0 { 0.15 } else { 1.0 };
            let correction = (b.target - current) * (relaxation / denom);
            for k in 0..3 {
                positions[b.vertices[k]] += correction * b.weights[k];
            }
        }
    }
}
