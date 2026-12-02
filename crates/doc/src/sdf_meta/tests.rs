use super::*;
use crate::NodeId;
use vectorcraft_color::{Color, Paint};
use vectorcraft_geom::{Affine, Point, Shape, kurbo::Circle};

fn circle(x: f64, y: f64, r: f64) -> PathData {
    PathData::from_bezpath(&Circle::new((x, y), r).to_path(0.01))
}
fn input(x: f64, r: f64, color: Color, weight: f64) -> Input {
    Input::new(&circle(x, 0.0, r).to_nurbs(), Paint::solid(color).to_nurbs(), 1.0, weight, 0.01).unwrap()
}
#[test]
fn pixar_kernel_calibrates_boundary_and_blends_without_negative_color() {
    assert!((Field::kernel(0.0, 40.0) - 0.5).abs() < 1e-12);
    assert_eq!(Field::kernel(40.0, 40.0), 0.0);
    assert_eq!(Field::kernel(-40.0, 40.0), 1.0);
    let mut field = Field {
        inputs: vec![input(0.0, 20.0, Color::rgb(1., 0., 0.), 1.), input(50.0, 20.0, Color::rgb(0., 0., 1.), 1.)],
        method: Method::Pixar,
        radius: 40.0,
        threshold: 0.5,
    };
    let p = Point::new(25.0, 0.0);
    assert!(field.value(p) > field.threshold, "nearby disconnected contours should merge");
    let before = field.color(p);
    field.inputs.push(input(25.0, 6.0, Color::rgb(0., 1., 0.), -1.));
    assert!(field.value(p) < field.threshold, "negative source cuts the bridge");
    assert_eq!(field.color(p), before, "subtractive colour must never contaminate the fill");
    let rgb = before.0.to_rgb();
    assert!(rgb[0] > 0.6 && rgb[2] > 0.6 && rgb[1] < 0.01);
    assert!((before.1 - 1.0).abs() < 1e-6);
}

#[test]
fn extracted_vector_has_outer_loop_and_negative_hole() {
    let mut doc = Document::new(200.0, 200.0);
    let layer = doc.layers[0].id;
    let mut components = Vec::new();
    for (r, weight, color) in [(50.0, 1.0, Color::rgb(1., 0., 0.)), (15.0, -1.0, Color::rgb(0., 1., 0.))] {
        let id = doc.alloc_id();
        doc.insert(Some(layer), usize::MAX, Node::path(id, circle(0., 0., r), Appearance::basic(Paint::solid(color), Paint::None, 0.))).unwrap();
        components.push(Component { source: id, weight, enabled: true });
    }
    let mut spec = Composition {
        components,
        method: Method::Pixar,
        radius: 10.,
        threshold: 0.5,
        detail: 96,
        frame: Affine::IDENTITY,
        stroke: Appearance::default(),
        output: NodeId(10001),
        outline: NodeId(10002),
        sources: NodeId(10003),
        problem: None,
    };
    let output = render(&doc, &spec).unwrap();
    assert_eq!(output.outline.subpaths.len(), 2, "hole and exterior must be distinct closed vector loops");
    assert!(output.outline.subpaths.iter().all(|s| s.closed));
    assert!(output.mesh.points.iter().all(|p| p.color.to_rgb()[1] < 1e-5));
    spec.components[0].weight = -1.;
    assert!(render(&doc, &spec).unwrap().outline.subpaths.is_empty(), "negative fields alone do not draw");
    spec.components[0].weight = 1.;
    spec.components[1].enabled = false;
    assert_eq!(render(&doc, &spec).unwrap().outline.subpaths.len(), 1);
}

#[test]
fn native_nurbs_distance_ignores_generated_path_and_rejects_open_inputs() {
    use vectorcraft_geom::nurbs::{ControlPoint, NurbsPath};
    let curve = NurbsPath::with_topology(
        vec![Point::ZERO, Point::new(50., 0.), Point::new(50., 50.), Point::new(0., 50.)].into_iter().map(|p| ControlPoint::new(p, 1.)).collect(),
        vec![],
        true,
    )
    .unwrap();
    let preview = PathData::from_bezpath(&curve.to_bezpath(0.025).unwrap());
    let mut node = Node::path(NodeId(1), circle(500., 500., 300.), Appearance::default_art());
    if let NodeKind::Path { live, .. } = &mut node.kind {
        *live = Some(Box::new(LiveShape::Nurbs { curve, preview, xf: Affine::IDENTITY, color_stroke: None }));
    }
    let source = source_path(&node).unwrap();
    assert!(source.bounds().unwrap().x1 < 60., "display/debris geometry is not a distance source");
    let mut path = circle(0., 0., 20.);
    path.subpaths[0].closed = false;
    let open = Node::path(NodeId(2), path, Appearance::default_art());
    assert!(source_path(&open).is_err());
}
