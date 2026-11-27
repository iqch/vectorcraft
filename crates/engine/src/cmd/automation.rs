//! In-process integrations: JSON metadata and lossless raster exchange.
use super::{CommandSpec, Result, Session, bad, cmd, has_doc};
use serde_json::{Value, json};
use vectorcraft_doc::{NodeId, NodeKind};
use vectorcraft_geom::Affine;

const META: &str = "vectorcraft.userMetadata";

mod raster_filter;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "document.rasterRegion", "Rasterize Named Region", [], None, "{name: string, width: pixels, height: pixels, exclude?: bool, objects?: [exact object names or #Root.Sub/Group.Object paths] (omit/null: visible art; list: ignore visibility; empty: transparent)} -> {dataBase64, width, height, bounds}", has_doc, raster),
        cmd!(
            "image.replaceBytes",
            "Replace Raster Pixels",
            [],
            None,
            "{id: object id, dataBase64: PNG bytes} preserves geometry, opacity and object identity; embeds pixels and updates a generated area raster's shared material -> {id, width, height}",
            has_doc,
            replace
        ),
        cmd!(
            "document.userMetadata",
            "Document User Metadata",
            [],
            None,
            "{value?: JSON object} reads or replaces persistent user metadata in one undo step",
            has_doc,
            metadata
        ),
    ]
}

fn metadata(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(value) = p.get("value") {
        if !value.is_object() || value.to_string().len() > 4 * 1024 * 1024 {
            return Err(bad("document.userMetadata", "metadata must be a JSON object of at most 4 MiB"));
        }
        if s.doc()?.doc.extra.get(META) != Some(value) {
            let value = value.clone();
            s.edit("Set User Metadata", |doc, _| {
                doc.extra.insert(META.into(), value);
                Ok(())
            })?;
        }
    }
    Ok(s.doc()?.doc.extra.get(META).cloned().unwrap_or_else(|| json!({})))
}

fn raster(s: &mut Session, p: &Value) -> Result<Value> {
    let c = "document.rasterRegion";
    let name = p.get("name").and_then(Value::as_str).ok_or_else(|| bad(c, "name is required"))?;
    let dimension = |key| p.get(key).and_then(Value::as_u64).filter(|n| *n > 0 && *n <= 16384).ok_or_else(|| bad(c, "dimensions must be 1..16384"));
    let (w, h) = (dimension("width")?, dimension("height")?);
    if w * h > 16_777_216 {
        return Err(bad(c, "at most 16 million pixels"));
    }
    let source = &s.doc()?.doc;
    let mut ids = Vec::new();
    source.walk(|n| {
        if n.name.as_deref() == Some(name) {
            ids.push(n.id);
        }
    });
    if ids.len() != 1 {
        return Err(bad(c, "region name must identify exactly one object"));
    }
    let bounds = source.bounds_of(&ids, false).ok_or_else(|| bad(c, "region has no bounds"))?;
    if !bounds.width().is_finite() || !bounds.height().is_finite() || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return Err(bad(c, "region must have finite positive bounds"));
    }
    let exclude = match p.get("exclude") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(c, "exclude must be boolean"))?,
    };
    let mut doc = source.as_ref().clone();
    if let Some(objects) = p.get("objects").filter(|value| !value.is_null()) {
        raster_filter::apply(&mut doc, objects)?;
    }
    if exclude {
        if let Some(node) = ids.first().and_then(|id| doc.node_mut(*id)) {
            node.visible = false;
        }
    }
    let view = Affine::scale_non_uniform(w as f64 / bounds.width(), h as f64 / bounds.height()) * Affine::translate((-bounds.x0, -bounds.y0));
    let opts = vectorcraft_render::encode::RasterExportOptions::default();
    let image = vectorcraft_render::Renderer::new().render(
        &doc,
        w as u32,
        h as u32,
        view,
        &opts.render_options(vectorcraft_render::encode::RasterFormat::Png),
    );
    let bytes = opts.encode(&image, vectorcraft_render::encode::RasterFormat::Png).map_err(|e| bad(c, e))?;
    Ok(
        json!({"dataBase64": vectorcraft_format::base64_encode(&bytes), "width": w, "height": h, "bounds": [bounds.x0, bounds.y0, bounds.width(), bounds.height()]}),
    )
}

fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let c = "image.replaceBytes";
    let id = NodeId(p.get("id").and_then(Value::as_u64).ok_or_else(|| bad(c, "id is required"))?);
    if !matches!(s.doc()?.doc.node(id).map(|n| &n.kind), Some(NodeKind::Image(_))) {
        return Err(bad(c, "target must be a raster image object"));
    }
    let data = p.get("dataBase64").and_then(Value::as_str).ok_or_else(|| bad(c, "dataBase64 is required"))?;
    if data.len() > 96 * 1024 * 1024 {
        return Err(bad(c, "encoded image too large"));
    }
    let bytes = vectorcraft_format::base64_decode(data).ok_or_else(|| bad(c, "invalid base64"))?;
    let image = super::fileio::raster_image(&bytes)?;
    if image.width == 0 || image.height == 0 || u64::from(image.width) * u64::from(image.height) > 16_777_216 {
        return Err(bad(c, "image must contain 1..16 million pixels"));
    }
    let (w, h) = (image.width, image.height);
    // Generated area rasters are rebuilt from their shared material on each edit.
    // Update that source too, otherwise a successful pixel replacement disappears.
    let mut area_material = None;
    let document = &s.doc()?.doc;
    document.walk(|node| {
        if let Some(spec) = node.extras().nurbs_areas.as_deref() {
            for face in &spec.faces {
                if document.node(face.id).and_then(|n| n.children()).and_then(|children| children.get(1)).is_some_and(|n| n.id == id) {
                    area_material = Some(face.material);
                }
            }
        }
    });
    s.edit("Replace Raster Pixels", |doc, _| {
        let node = doc.node_mut(id).ok_or_else(|| bad(c, "image disappeared"))?;
        let NodeKind::Image(old) = &mut node.kind else {
            return Err(bad(c, "target is not an image"));
        };
        old.xf *= Affine::scale_non_uniform(f64::from(old.width) / f64::from(w), f64::from(old.height) / f64::from(h));
        old.width = w;
        old.height = h;
        old.key = image.key.clone();
        old.link = None;
        old.pixels = None;
        if let Some(reference) = area_material {
            let material = doc
                .node_mut(reference.owner)
                .and_then(|n| n.extras_if_any())
                .and_then(|extras| extras.nurbs_areas.as_mut())
                .and_then(|spec| spec.materials.get_mut(&reference.key))
                .ok_or_else(|| bad(c, "area material disappeared"))?;
            let vectorcraft_doc::nurbs_areas::Material::Raster { image: source, .. } = material else {
                return Err(bad(c, "area material is no longer a raster"));
            };
            let previous_key = source.key.clone();
            source.xf *= Affine::scale_non_uniform(f64::from(source.width) / f64::from(w), f64::from(source.height) / f64::from(h));
            source.width = w;
            source.height = h;
            source.key = image.key.clone();
            source.link = None;
            source.pixels = None;
            let transform = source.xf;
            let mut owners = vec![];
            doc.walk(|node| {
                if node.extras().nurbs_areas.is_some() {
                    owners.push(node.id);
                }
            });
            for owner in owners {
                if let Some(spec) = doc.node_mut(owner).and_then(|n| n.extras_if_any()).and_then(|extras| extras.nurbs_areas.as_mut()) {
                    for face in spec.faces.iter_mut().filter(|f| f.material == reference) {
                        if let Some(mut assignment) = face.rasters.get(&previous_key).cloned() {
                            assignment.transform = transform;
                            if !face.rasters.contains_key(&image.key) && face.rasters.len() >= vectorcraft_doc::nurbs_areas::MAX_MATERIALS {
                                return Err(bad(c, "too many remembered raster assignments"));
                            }
                            face.rasters.insert(image.key.clone(), assignment);
                        }
                    }
                }
            }
        }
        doc.images.insert(image.key, image.blob);
        Ok(())
    })?;
    Ok(json!({"id": id.0, "width": w, "height": h}))
}
