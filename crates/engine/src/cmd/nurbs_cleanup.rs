//! Delete NURBS construction dependencies without removing sources used by surviving objects.
use std::collections::{BTreeMap, BTreeSet};
use vectorcraft_doc::{Document, LiveShape, Node, NodeId, NodeKind, nurbs_areas::Material};

fn links(node: &Node) -> Vec<NodeId> {
    let mut ids = vec![];
    if let Some(meta) = &node.extras().sdf_meta {
        ids.extend(meta.components.iter().map(|c| c.source));
    }
    if let Some(area) = &node.extras().nurbs_areas {
        ids.extend(std::iter::once(area.base).chain(area.dividers.iter().copied()));
    }
    if let Some(region) = &node.extras().nurbs_region {
        ids.extend([region.outer, region.inner].into_iter().flatten());
    }
    if let Some(debris) = &node.extras().nurbs_debris {
        ids.extend(debris.base);
        ids.extend(debris.phases.iter().map(|p| p.source));
    }
    ids
}
fn images(doc: &Document, node: &Node) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    if let NodeKind::Image(image) = &node.kind {
        keys.insert(image.key.clone());
    }
    if let Some(area) = &node.extras().nurbs_areas {
        for material in area.materials.values() {
            if let Material::Raster { image, .. } = material {
                keys.insert(image.key.clone());
            }
        }
        for face in &area.faces {
            keys.extend(face.rasters.keys().cloned());
            if let Some(Material::Raster { image, .. }) =
                doc.node(face.material.owner).and_then(|n| n.extras().nurbs_areas.as_ref()).and_then(|s| s.materials.get(&face.material.key))
            {
                keys.insert(image.key.clone());
            }
        }
    }
    keys
}
fn family(node: &Node) -> bool {
    matches!(node.live_shape(), Some(LiveShape::Nurbs { .. }))
        || node.extras().sdf_meta.is_some()
        || node.extras().nurbs_areas.is_some()
        || node.extras().nurbs_region.is_some()
        || node.extras().nurbs_debris.is_some()
}

pub(super) fn remove(doc: &mut Document, roots: &[NodeId]) -> super::Result<()> {
    if !roots.iter().any(|id| doc.node(*id).is_some_and(family)) {
        doc.remove_many(roots)?;
        return Ok(());
    }
    let mut graph = BTreeMap::new();
    let mut consumers: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    let mut keys = BTreeMap::new();
    let mut retained = BTreeMap::new();
    doc.walk(|node| {
        let refs = links(node);
        for reference in &refs {
            consumers.entry(*reference).or_default().push(node.id);
        }
        graph.insert(node.id, refs);
        keys.insert(node.id, images(doc, node));
        if node.name.as_deref().is_some_and(|name| name.starts_with("Fill raster: "))
            && let NodeKind::Image(image) = &node.kind
        {
            retained.insert(node.id, image.key.clone());
        }
    });
    // An explicitly removed source also removes derived constructions that cannot
    // exist without it. Implicit component deletion below does not follow consumers.
    let mut explicit: BTreeSet<_> = roots.iter().copied().collect();
    let mut queue = roots.to_vec();
    while let Some(source) = queue.pop() {
        if let Some(owners) = consumers.get(&source) {
            for owner in owners {
                if explicit.insert(*owner) {
                    queue.push(*owner);
                }
            }
        }
    }
    let mut candidates = BTreeSet::new();
    let mut queue: Vec<_> = explicit.iter().copied().collect();
    while let Some(id) = queue.pop() {
        if doc.node(id).is_some_and(|n| n.is_layer()) {
            continue;
        }
        if !candidates.insert(id) {
            continue;
        }
        if let Some(node) = doc.node(id) {
            if let Some(children) = node.children() {
                queue.extend(children.iter().map(|n| n.id));
            }
        }
        if let Some(refs) = graph.get(&id) {
            queue.extend(refs);
        }
    }
    let candidate_keys: BTreeSet<_> = candidates.iter().filter_map(|id| keys.get(id)).flatten().cloned().collect();
    candidates.extend(retained.iter().filter(|(_, key)| candidate_keys.contains(*key)).map(|(id, _)| *id));
    let mut preserve = vec![];
    let mut live_keys = BTreeSet::new();
    for (id, refs) in &graph {
        if !candidates.contains(id) {
            preserve.extend(refs.iter().copied());
            if let Some(keys) = keys.get(id) {
                live_keys.extend(keys.iter().cloned());
            }
        }
    }
    preserve.extend(retained.iter().filter(|(_, key)| live_keys.contains(*key)).map(|(id, _)| *id));
    let mut kept = BTreeSet::new();
    while let Some(id) = preserve.pop() {
        if !candidates.contains(&id) || explicit.contains(&id) || !kept.insert(id) {
            continue;
        }
        if let Some(node) = doc.node(id) {
            if let Some(children) = node.children() {
                preserve.extend(children.iter().map(|n| n.id));
            }
        }
        if let Some(refs) = graph.get(&id) {
            preserve.extend(refs);
        }
        if let Some(keys) = keys.get(&id) {
            preserve.extend(retained.iter().filter(|(_, key)| keys.contains(*key)).map(|(id, _)| *id));
        }
    }
    let deleted: BTreeSet<_> = candidates.difference(&kept).copied().collect();
    // Shared descendants must leave the removed subtree before its container is removed.
    for id in kept.iter().copied().collect::<Vec<_>>() {
        if doc.parent_of(id).is_some_and(|p| deleted.contains(&p)) {
            let mut parent = doc.parent_of(id);
            while let Some(id) = parent {
                if !deleted.contains(&id) {
                    break;
                }
                parent = doc.parent_of(id);
            }
            let node = doc.remove(id)?;
            doc.insert(parent, usize::MAX, (*node).clone())?;
        }
    }
    let tops: Vec<_> =
        deleted.iter().copied().filter(|id| doc.node(*id).is_some() && doc.parent_of(*id).is_none_or(|p| !deleted.contains(&p))).collect();
    doc.remove_many(&tops)?;
    // Pixel blobs follow the normal document resource policy: symbol/pattern
    // definitions can still refer to them outside the visible object tree.
    Ok(())
}
