//! Linked distance-based fills between two periodic NURBS curves.
//! Source geometry remains in document coordinates. The ordinary path and opacity
//! mask are derived together, so native save, standard paints and exports agree.
#[cfg(test)]
use crate::nurbs_color::Profile;
use crate::{Appearance, Document, ImageBlob, ImageObject, LiveShape, Node, NodeId, NodeKind, OpacityMask};
pub use craft_nurbs::region::{Field, Region};
use std::{io::Cursor, sync::Arc};
#[cfg(test)]
use vectorcraft_geom::Point;

impl craft_nurbs::region::Sources for Document {
    fn periodic_curve(&self, id: NodeId) -> Option<(&vectorcraft_geom::nurbs::NurbsPath, Affine)> {
        source(self, id)
    }
}

use vectorcraft_color::{Color, Paint};
use vectorcraft_geom::{Affine, BezPath, PathData, Rect, Shape};

/// Only native periodic topology qualifies; a legacy closed preview does not.
pub fn source(doc: &Document, id: NodeId) -> Option<(&vectorcraft_geom::nurbs::NurbsPath, Affine)> {
    let node = doc.node(id)?;
    let NodeKind::Path { live: Some(live), .. } = &node.kind else { return None };
    let LiveShape::Nurbs { curve, xf, .. } = &**live else { return None };
    (curve.is_periodic() && xf.as_coeffs().iter().all(|v| v.is_finite())).then_some((curve, *xf))
}

fn key(id: NodeId) -> String {
    format!("nurbs-region-mask-{}", id.0)
}
fn same_sources(before: &Document, doc: &Document, r: &Region) -> bool {
    [r.outer, r.inner].into_iter().all(|id| id.is_none_or(|id| source(before, id) == source(doc, id)))
}
/// Regenerate after every successful edit, including tool previews. Unchanged
/// geometry/profile reuses the encoded mask. Undo restores both parts atomically.
pub fn refresh(before: &Document, doc: &mut Document) -> Result<(), String> {
    let mut regions = vec![];
    let mut detached = vec![];
    doc.walk(|n| {
        if let Some(r) = &n.extras().nurbs_region {
            if matches!(&n.kind, NodeKind::Path { live: None, .. }) {
                regions.push((n.id, (**r).clone()));
            } else {
                // Expanding/converting an object unlinks the procedural geometry;
                // never overwrite a container and lose its children.
                detached.push(n.id);
            }
        }
    });
    for id in detached {
        if let Some(n) = doc.node_mut(id) {
            n.extras_mut().nurbs_region = None;
        }
    }
    for (id, r) in regions {
        let has_stroke = doc
            .node(id)
            .is_some_and(|n| n.appearance.items.iter().any(|item| matches!(item, crate::AppearanceItem::Stroke(s) if !s.paint.is_none())));
        if has_stroke && let Some(n) = doc.node_mut(id) {
            for item in &mut n.appearance.items {
                if let crate::AppearanceItem::Stroke(stroke) = item {
                    stroke.paint = Paint::None;
                }
            }
        }
        let unchanged = before.node(id).is_some_and(|old| {
            old.extras().nurbs_region.as_deref().is_some_and(|previous| {
                // Node::transform already moved both caches. Keep the encoded mask
                // when only placement changed, instead of rebuilding it on each drag.
                let mut previous = previous.clone();
                previous.frame = r.frame;
                previous == r
            }) && (old.extras().nurbs_region.as_deref().is_some_and(|previous| previous.frame != r.frame)
                || doc.node(id).is_some_and(|n| n.kind == old.kind && n.extras().mask == old.extras().mask))
        }) && before.raster_effects_ppi == doc.raster_effects_ppi
            && same_sources(before, doc, &r);
        if unchanged {
            continue;
        }
        let built = r.outlines(doc).and_then(|(outer, inner)| make_mask(doc, id, &r, outer, inner));
        let (mut path, mut mask) = match built {
            Ok(v) => v,
            // Broken references intentionally empty the derived art. Resource/encoding
            // failures must be reported, rather than silently hiding otherwise valid art.
            Err(_) if r.problem(doc).is_some() => {
                doc.images.remove(&key(id));
                (PathData::default(), None)
            }
            Err(e) => return Err(e),
        };
        path.transform(r.frame);
        if let Some(mask) = &mut mask {
            Arc::make_mut(&mut mask.art).transform(r.frame, false);
        }
        if let Some(n) = doc.node_mut(id) {
            n.kind = NodeKind::Path { path, rule: Default::default(), live: None, clipping: false, guide: false };
            n.extras_mut().mask = mask;
            // This object's contract has fills only, including when a style adds a stroke.
            for it in &mut n.appearance.items {
                if let crate::AppearanceItem::Stroke(s) = it {
                    s.paint = Paint::None;
                }
            }
        }
    }
    Ok(())
}
fn sample_mask(field: &Field, b: Rect, w: u32, h: u32, threads: u16) -> Result<image::RgbaImage, String> {
    let token = crate::cancel::current_token();
    craft_nurbs::region::sample_mask(field, b, w, h, threads, || token.as_ref().is_some_and(crate::cancel::CancelToken::is_cancelled))
}
fn make_mask(doc: &mut Document, id: NodeId, r: &Region, outer: BezPath, inner: BezPath) -> Result<(PathData, Option<Box<OpacityMask>>), String> {
    let b = outer.bounding_box();
    if !b.width().is_finite() || !b.height().is_finite() || b.width() <= 1e-9 || b.height() <= 1e-9 {
        return Ok((PathData::default(), None));
    }
    let ppi = if doc.raster_effects_ppi.is_finite() { doc.raster_effects_ppi.clamp(36.0, 2400.0) } else { 72.0 };
    let scale = (ppi / 72.0).min(1024.0 / b.width().max(b.height()));
    let w = (b.width() * scale).ceil().clamp(1.0, 1024.0) as u32;
    let h = (b.height() * scale).ceil().clamp(1.0, 1024.0) as u32;
    let field = Field::new(&outer, &inner, r.profile.clone(), (b.width() / f64::from(w)).min(b.height() / f64::from(h)).max(1e-6) * 0.05)?;
    let pixels = sample_mask(&field, b, w, h, crate::raster_parallel::default_threads())?;
    let mut encoded = Cursor::new(vec![]);
    pixels.write_to(&mut encoded, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    let key = key(id);
    doc.images.insert(key.clone(), ImageBlob::png(encoded.into_inner()));
    let mut im = Node::path(doc.alloc_id(), PathData::default(), Appearance::default());
    im.kind = NodeKind::Image(Box::new(ImageObject {
        key,
        width: w,
        height: h,
        xf: Affine::translate((b.x0, b.y0)) * Affine::scale_non_uniform(b.width() / f64::from(w), b.height() / f64::from(h)),
        link: None,
        placement: Default::default(),
        pixels: None,
    }));
    // A vector inner fill enforces the full-opacity inner region right up to its
    // boundary, including discontinuous custom profiles.
    let white = Node::path(doc.alloc_id(), PathData::from_bezpath(&inner), Appearance::basic(Paint::solid(Color::WHITE), Paint::None, 0.0));
    let art = Node::group(doc.alloc_id(), vec![Arc::new(im), Arc::new(white)]);
    Ok((PathData::from_bezpath(&outer), Some(Box::new(OpacityMask::new(art, true)))))
}

/// Native files may contain stale derived paths if their source was lost outside
/// the engine. Never display such cached art after opening the file.
pub fn empty_broken(doc: &mut Document) {
    let mut ids = vec![];
    doc.walk(|n| {
        if n.extras().nurbs_region.as_deref().is_some_and(|r| r.problem(doc).is_some()) {
            ids.push(n.id);
        }
    });
    for id in ids {
        doc.images.remove(&key(id));
        if let Some(n) = doc.node_mut(id) {
            n.kind = NodeKind::Path { path: PathData::default(), rule: Default::default(), live: None, clipping: false, guide: false };
            n.extras_mut().mask = None;
        }
    }
}

#[cfg(test)]
mod nurbs_region_wire_tests {
    use super::*;
    #[test]
    fn nurbs_region_metadata_cannot_replace_container_contents() {
        let child = Node::path(NodeId(2), PathData::default(), Appearance::default());
        let mut group = Node::group(NodeId(1), vec![Arc::new(child)]);
        group.extras_mut().nurbs_region = Some(Box::new(Region::new(NodeId(2), NodeId(3))));
        let read: Node = serde_json::from_value(serde_json::to_value(&group).unwrap()).unwrap();
        assert!(read.extras().nurbs_region.is_none());
        let NodeKind::Group { children, .. } = read.kind else { panic!("container must be preserved") };
        assert_eq!(children.len(), 1);
    }
}

#[cfg(test)]
mod parallel_tests {
    use super::*;
    #[test]
    fn nurbs_region_parallel_mask_is_byte_identical() {
        let outer = vectorcraft_geom::kurbo::Circle::new(Point::new(256.0, 256.0), 240.0).to_path(0.01);
        let inner = vectorcraft_geom::kurbo::Circle::new(Point::new(215.0, 265.0), 90.0).to_path(0.01);
        let field = Field::new(&outer, &inner, Profile { points: vec![[0.0, 1.0], [0.4, 0.8], [1.0, 0.0]] }, 0.025).unwrap();
        let bounds = Rect::new(16.0, 16.0, 496.0, 496.0);
        let serial = sample_mask(&field, bounds, 512, 512, 0).unwrap();
        for threads in [2, 8] {
            assert_eq!(sample_mask(&field, bounds, 512, 512, threads).unwrap().as_raw(), serial.as_raw(), "threads {threads}");
        }
        let constant = Field::new(&outer, &inner, Profile::constant(0.25), 0.025).unwrap();
        assert_eq!(constant.alpha(Point::new(256.0, 256.0)), 1.0);
        assert_eq!(constant.alpha(Point::new(450.0, 256.0)), 0.25);
        assert_eq!(constant.alpha(Point::new(0.0, 0.0)), 0.0);
    }
    #[test]
    fn nurbs_region_parallel_mask_preserves_cancellation() {
        let path = Rect::new(0.0, 0.0, 512.0, 512.0).to_path(0.01);
        let field = Field::new(&path, &path, Profile::constant(1.0), 0.025).unwrap();
        let token = crate::cancel::CancelToken::new();
        crate::cancel::scope(&token, None, || {
            let captured = crate::cancel::current_token().unwrap();
            std::thread::scope(|scope| {
                scope
                    .spawn(move || {
                        assert!(!crate::cancel::is_cancelled());
                        captured.cancel();
                    })
                    .join()
                    .unwrap()
            });
            assert!(sample_mask(&field, Rect::new(0.0, 0.0, 512.0, 512.0), 512, 512, 8).is_err());
        });
        assert!(!crate::cancel::is_cancelled());
    }
}
