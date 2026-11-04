//! 2D vertex-spokes ARAP, independently implemented from Sorkine & Alexa (2007):
//! https://igl.ethz.ch/projects/ARAP/arap_web.pdf
//! Local optimal rotations alternate with a factored global Laplacian solve.
//! Positive edge weights avoid negative cotangents; shape terms around pins are
//! softened. Crowded-pin normal offsets are updated in the local/global loop.
use super::{Mesh, Pin, Prepared, rotate};
use crate::distort::arap::BandMatrix;
use vectorcraft_geom::Point;

const PIN_WEIGHT: f64 = 1e6;
const REG: f64 = 1e-8;

pub(super) fn deform(mesh: &Mesh, pins: &[Pin]) -> Vec<Point> {
    let n = mesh.verts.len();
    if n == 0 || pins.is_empty() {
        return mesh.verts.clone();
    }
    let prepared = Prepared::new(mesh, pins);
    if prepared.bounds.is_empty() {
        return mesh.verts.clone();
    }
    let edges: Vec<_> = prepared.edges(mesh).into_iter().map(|(i, j, w)| (i, j, mesh.verts[i] - mesh.verts[j], w)).collect();
    let mut matrix = BandMatrix::new(n, mesh.vertex_band());
    for &(i, j, _, weight) in &edges {
        matrix.add(i, i, weight);
        matrix.add(j, j, weight);
        matrix.add(i, j, -weight);
    }
    let mut base_x = vec![0.0; n];
    let mut base_y = vec![0.0; n];
    for b in &prepared.bounds {
        let weight = PIN_WEIGHT * b.strength;
        for i in 0..3 {
            let vi = b.vertices[i];
            for j in 0..=i {
                matrix.add(vi, b.vertices[j], weight * b.weights[i] * b.weights[j]);
            }
            base_x[vi] += weight * b.weights[i] * b.target.x;
            base_y[vi] += weight * b.weights[i] * b.target.y;
        }
    }
    for (i, p) in prepared.initial.iter().enumerate() {
        let weight = if prepared.active[i] { REG } else { 1.0 };
        matrix.add(i, i, weight);
        base_x[i] += weight * p.x;
        base_y[i] += weight * p.y;
    }
    if !matrix.factor() {
        return mesh.verts.clone();
    }
    let mut positions = prepared.initial;
    let mut covariance = vec![(0.0, 0.0); n];
    let mut rotations = vec![(0.0, 1.0); n];
    let mut x = vec![0.0; n];
    let mut y = vec![0.0; n];
    let tolerance2 = (mesh.cell * 1e-5).powi(2);
    for _ in 0..40 {
        covariance.fill((0.0, 0.0));
        for &(i, j, rest, weight) in &edges {
            let current = positions[i] - positions[j];
            let dot = rest.dot(current);
            let cross = rest.x * current.y - rest.y * current.x;
            for k in [i, j] {
                covariance[k].0 += weight * dot;
                covariance[k].1 += weight * cross;
            }
        }
        for (i, &(dot, cross)) in covariance.iter().enumerate() {
            rotations[i] = cross.atan2(dot).sin_cos();
        }
        x.copy_from_slice(&base_x);
        y.copy_from_slice(&base_y);
        for b in &prepared.bounds {
            if b.offset.is_none() {
                continue;
            }
            let offset = b.offset_at(&positions);
            for k in 0..3 {
                let scale = PIN_WEIGHT * b.strength * b.weights[k];
                x[b.vertices[k]] -= scale * offset.x;
                y[b.vertices[k]] -= scale * offset.y;
            }
        }
        for &(i, j, rest, weight) in &edges {
            let edge = (rotate(rest, rotations[i]) + rotate(rest, rotations[j])) * (0.5 * weight);
            x[i] += edge.x;
            x[j] -= edge.x;
            y[i] += edge.y;
            y[j] -= edge.y;
        }
        matrix.solve(&mut x);
        matrix.solve(&mut y);
        let mut change = 0.0_f64;
        for (i, p) in positions.iter_mut().enumerate() {
            let next = Point::new(x[i], y[i]);
            if !next.x.is_finite() || !next.y.is_finite() {
                return mesh.verts.clone();
            }
            change = change.max((next - *p).hypot2());
            *p = next;
        }
        if change < tolerance2 {
            break;
        }
    }
    // Isolated components are left bit-for-bit at their rest positions.
    for (i, active) in prepared.active.iter().enumerate() {
        if !active {
            positions[i] = mesh.verts[i];
        }
    }
    positions
}
