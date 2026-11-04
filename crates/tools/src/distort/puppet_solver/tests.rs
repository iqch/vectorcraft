use super::*;
use crate::distort::arap::MeshOptions;
use vectorcraft_geom::{Rect, Shape};

fn mesh(islands: bool) -> Mesh {
    let mut outlines = vec![Rect::new(0.0, 0.0, 80.0, 80.0).to_path(0.1)];
    let bounds = if islands {
        outlines.push(Rect::new(160.0, 0.0, 240.0, 80.0).to_path(0.1));
        Rect::new(0.0, 0.0, 240.0, 80.0)
    } else {
        Rect::new(0.0, 0.0, 80.0, 80.0)
    };
    Mesh::build(&outlines, bounds, MeshOptions { resolution: 12, expand: 0.0 })
}

#[test]
fn puppet_solvers_preserve_rest_translation_and_rigid_rotation() {
    let mesh = mesh(false);
    for method in [Method::Pbd, Method::Arap] {
        assert_eq!(method.deform(&mesh, &[]), mesh.verts);
        for angle in [0.0_f64, 1.2] {
            let rest = Point::new(23.0, 37.0);
            let target = rest + Vec2::new(17.0, -9.0);
            let pin = Pin { rest, target, angle: Some(angle) };
            let result = method.deform(&mesh, &[pin]);
            for (&p, &q) in mesh.verts.iter().zip(&result) {
                let expected = target + rotate(p - rest, angle.sin_cos());
                assert!((q - expected).hypot() < 1e-3, "{} rigid transform: {q:?} != {expected:?}", method.name());
            }
        }
        let p = Point::new(31.0, 43.0);
        let rest = method.deform(&mesh, &[Pin::new(p, p)]);
        assert!(rest.iter().zip(&mesh.verts).all(|(a, b)| (*a - *b).hypot() < 1e-4));
        let shift = Vec2::new(-11.0, 27.0);
        let translated = method.deform(&mesh, &[Pin::new(p, p + shift)]);
        assert!(translated.iter().zip(&mesh.verts).all(|(a, b)| (*a - (*b + shift)).hypot() < 1e-3));
    }
}

#[test]
fn puppet_solvers_obey_off_vertex_pins_and_leave_unpinned_islands_untouched() {
    let mesh = mesh(true);
    let pins = [Pin::new(Point::new(13.0, 16.0), Point::new(13.0, 16.0)), Pin::new(Point::new(67.0, 62.0), Point::new(82.0, 42.0))];
    for method in [Method::Pbd, Method::Arap] {
        let result = method.deform(&mesh, &pins);
        assert!(result.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
        for pin in &pins {
            assert!((mesh.map(&result, pin.rest) - pin.target).hypot() < 0.02, "{} attachment", method.name());
        }
        for (i, p) in mesh.verts.iter().enumerate() {
            if p.x > 150.0 {
                assert_eq!(result[i], *p, "{} unpinned island", method.name());
            }
        }
        assert_eq!(result, method.deform(&mesh, &pins), "deterministic from rest");
    }
}

#[test]
fn puppet_solvers_are_independent_for_nonrigid_deformation() {
    let mesh = mesh(false);
    let pins = [
        Pin::new(Point::new(10.0, 10.0), Point::new(10.0, 10.0)),
        Pin::new(Point::new(70.0, 10.0), Point::new(70.0, 10.0)),
        Pin::new(Point::new(40.0, 70.0), Point::new(65.0, 55.0)),
    ];
    let pbd = Method::Pbd.deform(&mesh, &pins);
    let arap = Method::Arap.deform(&mesh, &pins);
    assert!(pbd.iter().zip(&arap).any(|(a, b)| (*a - *b).hypot() > 0.01));
}

#[test]
fn puppet_revision_crowded_pins_keep_absolute_nearest_side_clearance() {
    let mesh = mesh(false);
    let tri = mesh.tris[0];
    let point =
        |w: [f64; 3]| (mesh.verts[tri[0]].to_vec2() * w[0] + mesh.verts[tri[1]].to_vec2() * w[1] + mesh.verts[tri[2]].to_vec2() * w[2]).to_point();
    let rests = [point([0.35, 0.50, 0.15]), point([0.25, 0.65, 0.10])];
    let pins = rests.map(|p| Pin::new(p, p));
    let prepared = Prepared::new(&mesh, &pins);
    assert_eq!(prepared.pin_count[0], 2);
    let mut positions = mesh.verts.clone();
    let side = mesh.verts[tri[1]] - mesh.verts[tri[0]];
    let normal = Vec2::new(-side.y, side.x) / side.hypot();
    // Change the triangle height without changing the reference side.
    positions[tri[2]] += normal * mesh.cell;
    for b in &prepared.bounds {
        let edge = b.offset.as_ref().unwrap();
        let p = b.position(&positions);
        let e = positions[edge.b] - positions[edge.a];
        let d = (p - positions[edge.a]).cross(e).abs() / e.hypot();
        assert!((d - edge.distance.abs()).abs() < 1e-9);
        assert!(p.distance(b.rest) < 1e-9, "opposite vertex must not amplify pin offset");
        assert!(mesh.map(&positions, b.rest).distance(p) > 0.01, "crowded binding intentionally allows sliding within the material triangle");
    }
    for method in [Method::Pbd, Method::Arap] {
        let rest = method.deform(&mesh, &pins);
        assert!(rest.iter().zip(&mesh.verts).all(|(a, b)| a.distance(*b) < 1e-3));
        let delta = Vec2::new(8.0, -11.0);
        let moving = rests.map(|p| Pin::new(p, p + delta));
        let result = method.deform(&mesh, &moving);
        assert!(result.iter().zip(&mesh.verts).all(|(a, b)| a.distance(*b + delta) < 1e-3));
    }
}

#[test]
fn puppet_revision_pin_triangle_and_rotation_hint_can_deform() {
    let mesh = mesh(false);
    let rest = Point::new(37.0, 41.0);
    let pins = [
        Pin { rest, target: rest + Vec2::new(5.0, 0.0), angle: Some(0.0) },
        Pin::new(Point::new(5.0, 5.0), Point::new(5.0, 5.0)),
        Pin::new(Point::new(75.0, 5.0), Point::new(75.0, 5.0)),
        Pin::new(Point::new(5.0, 75.0), Point::new(5.0, 75.0)),
        Pin::new(Point::new(75.0, 75.0), Point::new(75.0, 75.0)),
    ];
    let prepared = Prepared::new(&mesh, &pins);
    assert!(prepared.bounds.iter().any(|b| b.strength < 1.0));
    let (t, _) = mesh.locate(rest).unwrap();
    let tri = mesh.tris[t];
    let result = Method::Arap.deform(&mesh, &pins);
    assert!(mesh.map(&result, rest).distance(pins[0].target) < 0.02);
    let strain = (0..3)
        .map(|k| {
            let (i, j) = (tri[k], tri[(k + 1) % 3]);
            ((result[i] - result[j]).hypot() - (mesh.verts[i] - mesh.verts[j]).hypot()).abs()
        })
        .fold(0.0_f64, f64::max);
    assert!(strain > mesh.cell * 1e-4, "a rotated pin must not impose a rigid triangle: {strain}");
}
