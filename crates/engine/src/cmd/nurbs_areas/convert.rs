//! Exact conversion of a single closed Bezier contour into joined NURBS pieces.
use super::{Appearance, LiveShape, Node, NodeKind, PathData, Result, bad};
use vectorcraft_geom::nurbs::{ControlPoint, NurbsCurve, NurbsPath};
use vectorcraft_geom::{Affine, PathEl, Point, Rect, Shape};

pub(super) fn clipped_source(
    doc: &super::Document,
    id: super::NodeId,
) -> Option<(super::NodeId, super::NodeId, Box<vectorcraft_doc::ImageObject>, f32, vectorcraft_color::BlendMode)> {
    let node = doc.node(id)?;
    let group = if matches!(node.kind, NodeKind::Group { clip: true, .. }) {
        node
    } else {
        let group = doc.node(doc.parent_of(id)?)?;
        if !matches!(group.kind, NodeKind::Group { clip: true, .. }) || group.children()?.first()?.id != id {
            return None;
        }
        group
    };
    let children = group.children()?;
    if children.len() != 2 {
        return None;
    }
    let mask = children.first()?;
    if !super::supports_base(mask) {
        return None;
    }
    let raster = children.get(1)?;
    let NodeKind::Image(image) = &raster.kind else {
        return None;
    };
    let blend = if group.blend == vectorcraft_color::BlendMode::Normal { raster.blend } else { group.blend };
    Some((group.id, mask.id, image.clone(), group.opacity * raster.opacity, blend))
}

pub(super) fn base(node: &Node) -> Result<Node> {
    if matches!(node.live_shape(), Some(LiveShape::Nurbs { .. })) {
        return Ok(node.clone());
    }
    let path = match &node.kind {
        NodeKind::Image(image) => {
            if image.width == 0 || image.height == 0 {
                return Err(bad("nurbs.areas.create", "empty raster base"));
            }
            PathData::from_bezpath(&Rect::new(0.0, 0.0, f64::from(image.width), f64::from(image.height)).to_path(0.01)).transformed(image.xf)
        }
        NodeKind::Path { path, .. } => path.clone(),
        _ => return Err(bad("nurbs.areas.create", "base must be one closed contour or a raster")),
    };
    if path.subpaths.len() != 1 || !path.is_closed() {
        return Err(bad("nurbs.areas.create", "base must have one closed contour"));
    }
    let mut pieces = vec![];
    let mut start = Point::ZERO;
    let mut at = Point::ZERO;
    for element in path.to_bezpath().elements() {
        let controls = match *element {
            PathEl::MoveTo(p) => {
                start = p;
                at = p;
                continue;
            }
            PathEl::LineTo(p) => vec![at, p],
            PathEl::QuadTo(c, p) => vec![at, c, p],
            PathEl::CurveTo(a, b, p) => vec![at, a, b, p],
            PathEl::ClosePath if at != start => vec![at, start],
            PathEl::ClosePath => continue,
        };
        at = controls.last().copied().ok_or_else(|| bad("nurbs.areas.create", "empty segment"))?;
        pieces.push(
            NurbsCurve::from_controls(controls.into_iter().map(|p| ControlPoint::new(p, 1.0)).collect())
                .map_err(|e| bad("nurbs.areas.create", e.to_string()))?,
        );
    }
    let curve = NurbsPath::from_parts(pieces, true).map_err(|e| bad("nurbs.areas.create", e.to_string()))?;
    let mut result = node.clone();
    result.kind = NodeKind::Path {
        path: path.clone(),
        live: Some(Box::new(LiveShape::Nurbs { curve, preview: path, xf: Affine::IDENTITY, color_stroke: None })),
        rule: Default::default(),
        clipping: false,
        guide: false,
    };
    if matches!(node.kind, NodeKind::Image(_)) {
        result.appearance = Appearance::default().into();
    }
    Ok(result)
}
