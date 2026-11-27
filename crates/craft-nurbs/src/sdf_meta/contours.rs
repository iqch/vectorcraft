//! Marching triangles with shared edge keys: deterministic joins, disconnected
//! islands and holes, without ambiguous marching-square diagonal cases.
use std::collections::{BTreeMap, BTreeSet};
use vectorcraft_geom::{BezPath, PathData, Point, Rect};
type Edge = (usize, usize);

pub(super) fn extract(values: &[f64], cols: usize, rows: usize, bounds: Rect, level: f64) -> Result<PathData, String> {
    let stride = cols + 1;
    let point = |i: usize| {
        Point::new(bounds.x0 + bounds.width() * (i % stride) as f64 / cols as f64, bounds.y0 + bounds.height() * (i / stride) as f64 / rows as f64)
    };
    let mut positions = BTreeMap::<Edge, Point>::new();
    let mut links = BTreeMap::<Edge, Vec<Edge>>::new();
    for y in 0..rows {
        for x in 0..cols {
            let a = y * stride + x;
            for tri in [[a, a + 1, a + stride + 1], [a, a + stride + 1, a + stride]] {
                let mut crossings = Vec::with_capacity(2);
                for k in 0..3 {
                    let (i, j) = (tri[k], tri[(k + 1) % 3]);
                    if (values[i] >= level) == (values[j] >= level) {
                        continue;
                    }
                    let key = (i.min(j), i.max(j));
                    positions.entry(key).or_insert_with(|| {
                        let t = ((level - values[i]) / (values[j] - values[i])).clamp(0.0, 1.0);
                        point(i).lerp(point(j), t)
                    });
                    crossings.push(key);
                }
                if let [a, b] = crossings.as_slice() {
                    links.entry(*a).or_default().push(*b);
                    links.entry(*b).or_default().push(*a);
                }
            }
        }
    }
    if links.values().any(|v| v.len() != 2) {
        return Err("Field contour did not close; increase detail".into());
    }
    let mut visited = BTreeSet::new();
    let mut path = BezPath::new();
    for &start in links.keys() {
        if visited.contains(&start) {
            continue;
        }
        let Some(&p) = positions.get(&start) else {
            continue;
        };
        let mut loop_points = vec![p];
        let (mut prev, mut current) = (None, start);
        loop {
            visited.insert(current);
            let next = links.get(&current).and_then(|v| v.iter().copied().find(|n| Some(*n) != prev)).ok_or("Broken field contour")?;
            if next == start {
                break;
            }
            if visited.contains(&next) {
                return Err("Field contour has inconsistent connections".into());
            }
            loop_points.push(*positions.get(&next).ok_or("Missing field contour point")?);
            prev = Some(current);
            current = next;
        }
        if loop_points.len() < 3 {
            continue;
        }
        // Remove only almost collinear samples, never bridge small holes or islands.
        path.move_to(loop_points[0]);
        for i in 1..loop_points.len() {
            let a = loop_points[i - 1];
            let b = loop_points[i];
            let c = loop_points[(i + 1) % loop_points.len()];
            if (b - a).cross(c - b).abs() > 1e-10 || i + 1 == loop_points.len() {
                path.line_to(b);
            }
        }
        path.close_path();
    }
    Ok(PathData::from_bezpath(&path))
}
