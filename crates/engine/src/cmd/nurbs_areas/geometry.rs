use super::{
    Affine, Appearance, Arc, Areas, Color, Document, LiveShape, Material, MaterialRef, Node, NodeId, NodeKind, Paint, PathData, Result, Shape, bad,
    data, material, source, store,
};
use vectorcraft_doc::nurbs_areas::{Area, MAX_AREAS};
use vectorcraft_geom::FillRule;
use vectorcraft_pathops::{self as po, Shape as Input};

pub(super) fn inverse(frame: Affine) -> Result<Affine> {
    let inverse = frame.inverse();
    if !inverse.as_coeffs().iter().all(|v| v.is_finite()) {
        return Err(bad("nurbs.areas", "area placement is singular"));
    }
    Ok(inverse)
}

pub(super) fn mapped_paint(paint: Paint, frame: Affine) -> Paint {
    let mut appearance = Appearance::basic(paint, Paint::None, 0.0);
    appearance.transform_gradients(frame);
    let mut paint = appearance.fill_paint();
    if let Paint::Pattern { xf, .. } = &mut paint {
        *xf = frame * *xf;
    }
    paint
}

fn input(doc: &Document, id: NodeId) -> Option<(vectorcraft_geom::nurbs::NurbsPath, Affine, bool)> {
    source(doc, id)
}

fn outline(input: &(vectorcraft_geom::nurbs::NurbsPath, Affine, bool)) -> Result<PathData> {
    let mut bp = input.0.to_bezpath(0.025).map_err(|e| bad("nurbs.areas", e.to_string()))?;
    if input.2 {
        bp.close_path();
    }
    bp.apply_affine(input.1);
    Ok(PathData::from_bezpath(&bp))
}

fn changed(before: &Document, doc: &Document, id: NodeId, spec: &Areas) -> bool {
    let Some(old) = before.node(id).and_then(|n| n.extras().nurbs_areas.as_deref()) else { return true };
    if old.base != spec.base || old.dividers != spec.dividers || old.frame != spec.frame {
        return true;
    }
    std::iter::once(spec.base)
        .chain(spec.dividers.iter().copied())
        .any(|id| input(before, id) != input(doc, id) || before.node(id).map(|n| n.visible) != doc.node(id).map(|n| n.visible))
}

/// Keep standard Fill/Gradient/Pattern panels usable on generated vector faces.
fn sync_paint_edits(before: &Document, doc: &mut Document, ids: &[NodeId]) -> Result<()> {
    let mut edits = vec![];
    for id in ids {
        let spec = data(doc, *id)?;
        if !spec.region_colors {
            continue;
        }
        if before.node(*id).and_then(|n| n.extras().nurbs_areas.as_deref()).is_none_or(|old| old.frame != spec.frame) {
            continue;
        }
        for face in &spec.faces {
            if let (Some(old), Some(current)) = (before.node(face.id), doc.node(face.id))
                && matches!(current.kind, NodeKind::Path { .. })
                && old.appearance.fill_paint() != current.appearance.fill_paint()
            {
                edits.push((face.material, mapped_paint(current.appearance.fill_paint(), inverse(spec.frame)?)));
            }
        }
    }
    for (reference, paint) in edits {
        let mut spec = data(doc, reference.owner)?;
        if let Some(Material::Raster { paint: fallback, .. }) = spec.materials.get_mut(&reference.key) {
            *fallback = paint;
        } else {
            spec.materials.insert(reference.key, Material::Paint { paint });
        }
        store(doc, reference.owner, spec)?;
    }
    Ok(())
}

/// A shared material outlives deletion of the object which first owned it.
fn adopt_orphan_materials(before: &Document, doc: &mut Document, ids: &[NodeId]) -> Result<()> {
    let mut adopted = std::collections::BTreeMap::new();
    for id in ids {
        let mut spec = data(doc, *id)?;
        let missing: Vec<_> = spec.faces.iter().filter(|f| local_material(doc, &spec, *id, f.material).is_none()).map(|f| f.material).collect();
        for old in missing {
            let replacement = if let Some(reference) = adopted.get(&old) {
                *reference
            } else {
                let value = material(before, old).unwrap_or(Material::Paint { paint: Paint::None });
                let key = spec.add_material(value).map_err(|e| bad("nurbs.areas", e))?;
                let reference = MaterialRef { owner: *id, key };
                adopted.insert(old, reference);
                reference
            };
            for face in &mut spec.faces {
                if face.material == old {
                    face.material = replacement;
                }
            }
        }
        store(doc, *id, spec)?;
    }
    Ok(())
}

fn shared(doc: &Document, reference: MaterialRef) -> bool {
    let mut uses = 0usize;
    doc.walk(|n| {
        if let Some(spec) = &n.extras().nurbs_areas {
            uses = uses.saturating_add(spec.faces.iter().filter(|f| f.material == reference).count());
        }
    });
    uses > 1
}

fn local_material(doc: &Document, spec: &Areas, owner: NodeId, reference: MaterialRef) -> Option<Material> {
    if reference.owner == owner { spec.materials.get(&reference.key).cloned() } else { material(doc, reference) }
}

fn candidates(old: &[Area], region: &po::Region, comparisons: &mut usize) -> Result<Vec<(usize, f64)>> {
    let anchored: Vec<_> = old.iter().enumerate().filter(|(_, f)| region.contains(f.seed)).map(|(i, _)| (i, 1.0)).collect();
    if anchored.len() == 1 {
        return Ok(anchored);
    }
    let mut result = vec![];
    for (index, previous) in old.iter().enumerate() {
        let Some(bounds) = region.path.bounds().zip(previous.outline.bounds()) else { continue };
        let overlap = bounds.0.intersect(bounds.1);
        if overlap.width() <= 0.0 || overlap.height() <= 0.0 {
            continue;
        }
        *comparisons = comparisons.saturating_add(1);
        if *comparisons > 4096 {
            return Err(bad("nurbs.areas", "area correspondence exceeds complexity limit"));
        }
        let intersection = po::try_boolean(&region.path, FillRule::NonZero, &previous.outline, FillRule::NonZero, po::BoolOp::Intersect, 0.025)
            .map_err(|e| bad("nurbs.areas", e.to_string()))?;
        let area = intersection.to_bezpath().area().abs();
        if area > 1e-9 {
            result.push((index, area));
        }
    }
    result.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(result)
}

fn partition(doc: &mut Document, owner: NodeId, spec: &mut Areas, shapes: &[Input]) -> Result<()> {
    let (regions, _) = po::live_paint(shapes);
    let regions: Vec<_> = regions.into_iter().filter(|r| r.sources.contains(&0)).collect();
    if regions.len() > MAX_AREAS {
        return Err(bad("nurbs.areas", "too many resulting areas"));
    }
    if regions.is_empty() {
        return Err(bad("nurbs.areas", "boundaries are degenerate or too complex to partition"));
    }
    let old = spec.faces.clone();
    let mut comparisons = 0usize;
    let mut matched = vec![];
    for region in regions {
        let choices = candidates(&old, &region, &mut comparisons)?;
        matched.push((region, choices));
    }
    // Resolve constrained matches first so a moving boundary does not steal a
    // neighbour's identity. Within a merge prefer the largest unused overlap.
    matched.sort_by(|a, b| {
        let count = |n: usize| if n == 0 { usize::MAX } else { n };
        count(a.1.len()).cmp(&count(b.1.len())).then_with(|| b.0.path.to_bezpath().area().abs().total_cmp(&a.0.path.to_bezpath().area().abs()))
    });
    let mut used = std::collections::BTreeSet::new();
    let mut faces = vec![];
    for (region, choices) in matched {
        let center = region.path.bounds().map(|b| b.center()).filter(|p| region.contains(*p));
        let seed = center.or_else(|| po::interior_point(&region.path)).ok_or_else(|| bad("nurbs.areas", "cannot locate an interior area point"))?;
        let predecessor = choices
            .iter()
            .find(|(index, _)| old.get(*index).is_some_and(|f| !used.contains(&f.id)))
            .or_else(|| choices.first())
            .and_then(|(index, _)| old.get(*index));
        let (id, material, seed) = if let Some(previous) = predecessor {
            if used.insert(previous.id) {
                (previous.id, previous.material, if region.contains(previous.seed) { previous.seed } else { seed })
            } else {
                let reference = if shared(doc, previous.material) {
                    previous.material
                } else {
                    let value = local_material(doc, spec, owner, previous.material).ok_or_else(|| bad("nurbs.areas", "split material is missing"))?;
                    MaterialRef { owner, key: spec.add_material(value).map_err(|e| bad("nurbs.areas", e))? }
                };
                (doc.alloc_id(), reference, seed)
            }
        } else {
            let template = spec.materials.values().next().cloned().unwrap_or(Material::Paint { paint: Paint::solid(Color::WHITE) });
            let key = spec.add_material(template).map_err(|e| bad("nurbs.areas", e))?;
            (doc.alloc_id(), MaterialRef { owner, key }, seed)
        };
        faces.push(Area {
            rasters: predecessor.map(|f| f.rasters.clone()).unwrap_or_default(),
            fill_opacity: predecessor.map_or(1.0, |f| f.fill_opacity),
            fill_blend: predecessor.map_or(Default::default(), |f| f.fill_blend),
            id,
            seed,
            outline: region.path,
            material,
        });
    }
    let points = faces.iter().flat_map(|f| &f.outline.subpaths).fold(0usize, |n, s| n.saturating_add(s.anchors.len()));
    if points > 65536 {
        return Err(bad("nurbs.areas", "resulting area outlines exceed 65536 anchors"));
    }
    spec.faces = faces;
    Ok(())
}

pub(super) fn clip_node(id: NodeId, path: PathData) -> Node {
    let mut node = Node::path(id, path, Appearance::default());
    node.locked = true;
    node.name = Some("Area boundary".into());
    if let NodeKind::Path { clipping, .. } = &mut node.kind {
        *clipping = true;
    }
    node
}

/// Cover the area in object coordinates; the shared image transform is relative to this fit.
pub(super) fn raster_cover(spec: &Areas, face: &Area, image: &vectorcraft_doc::ImageObject) -> Result<Affine> {
    if let Some(assignment) = face.rasters.get(&image.key) {
        return Ok(assignment.frame);
    }
    let bounds = face.outline.transformed(inverse(spec.frame)?).bounds().ok_or_else(|| bad("nurbs.areas", "empty raster area"))?;
    let scale = (bounds.width() / f64::from(image.width)).max(bounds.height() / f64::from(image.height));
    if !scale.is_finite() || scale <= 0.0 {
        return Err(bad("nurbs.areas", "invalid raster area placement"));
    }
    Ok(Affine::translate((bounds.center().x - f64::from(image.width) * scale * 0.5, bounds.center().y - f64::from(image.height) * scale * 0.5))
        * Affine::scale(scale))
}

fn remember_rasters(doc: &Document, owner: NodeId, spec: &mut Areas) -> Result<()> {
    let mut updates = vec![];
    for (index, face) in spec.faces.iter().enumerate() {
        if let Some(Material::Raster { image, .. }) = local_material(doc, spec, owner, face.material) {
            let frame = raster_cover(spec, face, &image)?;
            updates.push((index, image.key, vectorcraft_doc::nurbs_areas::RasterAssignment { frame, transform: image.xf }));
        }
    }
    for (index, key, assignment) in updates {
        if let Some(face) = spec.faces.get_mut(index) {
            if !face.rasters.contains_key(&key) && face.rasters.len() >= vectorcraft_doc::nurbs_areas::MAX_MATERIALS {
                return Err(bad("nurbs.areas", "too many remembered raster assignments"));
            }
            face.rasters.insert(key, assignment);
        }
    }
    Ok(())
}

fn face_node(doc: &mut Document, owner: NodeId, spec: &Areas, face: &Area) -> Result<Node> {
    let value = if spec.region_colors {
        local_material(doc, spec, owner, face.material)
    } else {
        Some(Material::Paint { paint: spec.common_appearance.fill_paint() })
    };
    let value = value.map(|value| match value {
        Material::Raster { paint, enabled: false, .. } => Material::Paint { paint },
        value => value,
    });
    let mut node = match value {
        Some(Material::Raster { mut image, .. }) => {
            image.xf = spec.frame * raster_cover(spec, face, &image)? * image.xf;
            if !image.xf.as_coeffs().iter().all(|v| v.is_finite()) {
                return Err(bad("nurbs.areas", "raster transform overflow"));
            }
            let previous: Vec<_> = doc.node(face.id).and_then(|n| n.children()).map(|v| v.iter().map(|n| n.id).collect()).unwrap_or_default();
            let clip = previous.first().copied().unwrap_or_else(|| doc.alloc_id());
            let pixels = previous.get(1).copied().unwrap_or_else(|| doc.alloc_id());
            let clip = clip_node(clip, face.outline.clone());
            let mut raster = Node::path(pixels, PathData::default(), Appearance::default());
            raster.kind = NodeKind::Image(image);
            raster.opacity = face.fill_opacity;
            raster.blend = face.fill_blend;
            let mut group = Node::group(face.id, vec![Arc::new(clip), Arc::new(raster)]);
            if let NodeKind::Group { clip, .. } = &mut group.kind {
                *clip = true;
            }
            group
        }
        Some(Material::Paint { paint }) => Node::path(
            face.id,
            face.outline.clone(),
            Appearance::basic(if spec.region_colors { mapped_paint(paint, spec.frame) } else { paint }, Paint::None, 0.0),
        ),
        None => Node::path(face.id, face.outline.clone(), Appearance::default()),
    };
    if let Some(fill) = node.appearance.fill_mut() {
        fill.opacity = face.fill_opacity;
        fill.blend = face.fill_blend;
    }
    let strokes: Vec<_> = spec.common_appearance.items.iter().filter(|i| !i.is_fill()).cloned().collect();
    if let NodeKind::Group { children, .. } = &mut node.kind {
        let previous = doc.node(face.id).and_then(|n| n.children()).and_then(|v| v.get(2)).map(|n| n.id);
        let outline =
            Node::path(previous.unwrap_or_else(|| doc.alloc_id()), face.outline.clone(), Appearance { items: strokes, ..Default::default() });
        children.push(Arc::new(outline));
    } else {
        node.appearance.items.extend(strokes);
    }
    // Preserve ordinary visibility, opacity and labels on the derived area itself.
    if let Some(old) = doc.node(face.id) {
        node.name = old.name.clone();
        node.visible = old.visible;
        node.locked = old.locked;
        node.opacity = old.opacity;
        node.blend = old.blend;
    } else {
        node.name = Some(format!("Area {}", face.id.0));
    }
    Ok(node)
}

fn output(doc: &mut Document, owner: NodeId, spec: &Areas, boundary: &PathData) -> Result<()> {
    // Keep divider strokes clipped, but draw the full base stroke above the clip.
    // Migrate existing documents in place without changing the source identity.
    if doc.node(spec.base).is_some() && doc.parent_of(spec.base) != Some(owner) {
        let base = doc.remove(spec.base)?;
        doc.insert(Some(owner), usize::MAX, (*base).clone())?;
    }
    let clip = doc.node(spec.output).and_then(|n| n.children()).and_then(|v| v.first()).map(|n| n.id).unwrap_or_else(|| doc.alloc_id());
    let mut children = vec![Arc::new(clip_node(clip, boundary.clone()))];
    if spec.problem.is_none() {
        for face in &spec.faces {
            children.push(Arc::new(face_node(doc, owner, spec, face)?));
        }
    }
    if let Some(node) = doc.node_mut(spec.output) {
        let kind = NodeKind::Group { clip: true, children };
        if node.kind != kind {
            node.kind = kind;
        }
    }
    if let Some(group) = doc.node(owner).and_then(|n| n.children()).and_then(|v| v.get(1)).map(|n| n.id)
        && let Some(clip) = doc.node(group).and_then(|n| n.children()).and_then(|v| v.first()).map(|n| n.id)
        && let Some(node) = doc.node_mut(clip)
        && let NodeKind::Path { path, .. } = &mut node.kind
        && *path != *boundary
    {
        *path = boundary.clone();
    }
    Ok(())
}

fn update_sources(doc: &mut Document, spec: &Areas) -> Result<()> {
    let strokes: Vec<_> = spec.common_appearance.items.iter().filter(|i| !i.is_fill()).cloned().collect();
    for id in std::iter::once(spec.base).chain(spec.dividers.iter().copied()) {
        let Some((curve, xf, closed)) = input(doc, id) else { continue };
        let mut bp = curve.to_bezpath(0.025).map_err(|e| bad("nurbs.areas", e.to_string()))?;
        if closed {
            bp.close_path();
        }
        let preview = PathData::from_bezpath(&bp);
        let path = if id == spec.base { preview.transformed(xf) } else { PathData::default() };
        let Some(node) = doc.node_mut(id) else { continue };
        let appearance = Appearance { items: if id == spec.base { strokes.clone() } else { vec![] }, ..Default::default() };
        if *node.appearance != appearance {
            node.appearance = appearance.into();
        }
        if let NodeKind::Path { path: old, live: Some(live), .. } = &mut node.kind {
            if *old != path {
                *old = path;
            }
            if let LiveShape::Nurbs { preview: old, color_stroke, .. } = &mut **live {
                if id != spec.base {
                    *color_stroke = None;
                }
                if *old != preview {
                    *old = preview;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn refresh(before: &Document, doc: &mut Document) -> Result<()> {
    let mut ids = vec![];
    doc.walk(|n| {
        if n.extras().nurbs_areas.is_some() {
            ids.push(n.id);
        }
    });
    if ids.is_empty() {
        return Ok(());
    }
    adopt_orphan_materials(before, doc, &ids)?;
    sync_paint_edits(before, doc, &ids)?;
    for id in &ids {
        let id = *id;
        let mut spec = data(doc, id)?;
        // Freeze the original fit before subdivision and remember the latest user transform.
        remember_rasters(doc, id, &mut spec)?;
        // Standard Fill/Stroke commands on the owner feed the common style. The
        // owner itself stays an unpainted container, so it cannot cover its faces.
        if let Some(node) = doc.node_mut(id)
            && *node.appearance != Appearance::default()
        {
            for item in &node.appearance.items {
                if item.is_fill() {
                    spec.common_appearance.set_fill(item.paint().clone());
                }
            }
            let strokes: Vec<_> = node.appearance.items.iter().filter(|i| !i.is_fill()).cloned().collect();
            if !strokes.is_empty() {
                spec.common_appearance.items.retain(|i| i.is_fill());
                spec.common_appearance.items.extend(strokes);
            }
            node.appearance = Appearance::default().into();
        }
        let base = input(doc, spec.base).filter(|s| s.2);
        let boundary = base.as_ref().map(outline).transpose()?.unwrap_or_default();
        if base.is_none() {
            spec.problem = Some("Base is missing or is not a closed NURBS".into());
        } else {
            let dirty = changed(before, doc, id, &spec) || spec.problem.is_some();
            spec.problem = None;
            if dirty {
                let mut shapes = vec![Input::new(boundary.clone(), FillRule::NonZero, spec.base.0)];
                for divider in &spec.dividers {
                    if doc.node(*divider).is_some_and(|n| n.visible)
                        && let Some(input) = input(doc, *divider)
                    {
                        shapes.push(Input::new(outline(&input)?, FillRule::NonZero, divider.0));
                    }
                }
                let count = shapes.iter().flat_map(|s| &s.path.subpaths).fold(0usize, |n, s| n.saturating_add(s.anchors.len()));
                if count > 8192 {
                    return Err(bad("nurbs.areas", "boundary approximation exceeds 8192 segments"));
                }
                partition(doc, id, &mut spec, &shapes)?;
            }
        }
        remember_rasters(doc, id, &mut spec)?;
        output(doc, id, &spec, &boundary)?;
        update_sources(doc, &spec)?;
        store(doc, id, spec)?;
    }
    let mut used: std::collections::BTreeMap<NodeId, std::collections::BTreeSet<u64>> = std::collections::BTreeMap::new();
    doc.walk(|n| {
        if let Some(spec) = &n.extras().nurbs_areas {
            for f in &spec.faces {
                used.entry(f.material.owner).or_default().insert(f.material.key);
            }
        }
    });
    for id in ids {
        let mut spec = data(doc, id)?;
        spec.materials.retain(|key, _| *key == 1 || used.get(&id).is_some_and(|set| set.contains(key)));
        store(doc, id, spec)?;
    }
    Ok(())
}
