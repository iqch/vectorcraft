use super::{
    Affine, Areas, Material, MaterialRef, NodeId, NodeKind, Result, Session, Value, bad, data, editable, geometry, get, id_param, json, material,
    owner, store, targets,
};
use vectorcraft_doc::ImageObject;
const C: &str = "nurbs.areas.fill";

fn raster_input(p: &Value) -> Result<Option<super::super::fileio::RasterImage>> {
    let bytes = if let Some(path) = p.get("path") {
        let path = path.as_str().filter(|s| !s.is_empty()).ok_or_else(|| bad(C, "invalid raster path"))?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let bytes = super::super::fileio::read_file_head(path, 64 * 1024 * 1024 + 1)?;
            if bytes.len() > 64 * 1024 * 1024 {
                return Err(bad(C, "raster file exceeds 64 MiB"));
            }
            bytes
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            return Err(bad(C, "use dataBase64 or a placed image in the browser"));
        }
    } else if let Some(data) = p.get("dataBase64") {
        let data = data.as_str().filter(|s| s.len() <= 96 * 1024 * 1024).ok_or_else(|| bad(C, "invalid or oversized raster data"))?;
        vectorcraft_format::base64_decode(data).ok_or_else(|| bad(C, "invalid raster base64"))?
    } else {
        return Ok(None);
    };
    super::super::fileio::raster_image(&bytes).map(Some)
}

fn image_source(s: &Session, p: &Value, loaded: Option<&super::super::fileio::RasterImage>) -> Result<Option<Box<ImageObject>>> {
    let image = if let Some(image) = loaded {
        Box::new(ImageObject {
            key: image.key.clone(),
            width: image.width,
            height: image.height,
            xf: Affine::IDENTITY,
            link: None,
            placement: Default::default(),
            pixels: None,
        })
    } else if p.get("image").is_some() {
        let id = id_param(p, "image").filter(|id| id.0 > 0).ok_or_else(|| bad(C, "invalid image id"))?;
        let NodeKind::Image(image) = &s.doc()?.doc.node(id).ok_or_else(|| bad(C, "image is missing"))?.kind else {
            return Err(bad(C, "select a raster image"));
        };
        image.clone()
    } else {
        return Ok(None);
    };
    if !vectorcraft_doc::nurbs_areas::raster_dimensions_valid(image.width, image.height) {
        return Err(bad(C, "raster dimensions exceed the document image memory limit"));
    }
    Ok(Some(image))
}

fn placed_image(mut image: Box<ImageObject>, spec: &Areas, reference: MaterialRef, targets: &[NodeId], fit: bool) -> Result<Material> {
    image.link = None;
    let face = spec.faces.iter().find(|f| f.material == reference && targets.contains(&f.id)).ok_or_else(|| bad(C, "area is missing"))?;
    image.xf = if let Some(assignment) = face.rasters.get(&image.key) {
        assignment.transform
    } else if fit {
        Affine::IDENTITY
    } else {
        geometry::inverse(geometry::raster_cover(spec, face, &image)?)? * geometry::inverse(spec.frame)? * image.xf
    };
    Ok(Material::Raster { image, paint: vectorcraft_color::Paint::solid(vectorcraft_color::Color::WHITE), enabled: true })
}

pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    if ["image", "path", "dataBase64", "imageTransform"].iter().filter(|key| p.get(**key).is_some()).count() > 1 {
        return Err(bad(C, "choose one raster source or a transform"));
    }
    let id = owner(s, p, C)?;
    editable(s, id)?;
    let spec = data(&s.doc()?.doc, id)?;
    let targets = targets(s, p, &spec, C)?;
    let opacity = p
        .get("opacity")
        .map(|v| {
            v.as_f64()
                .filter(|v| v.is_finite() && (0.0..=100.0).contains(v))
                .map(|v| (v / 100.0) as f32)
                .ok_or_else(|| bad(C, "opacity must be 0..100"))
        })
        .transpose()?;
    let refs: std::collections::BTreeSet<_> = spec.faces.iter().filter(|f| targets.contains(&f.id)).map(|f| f.material).collect();
    for r in &refs {
        editable(s, r.owner)?;
    }
    let loaded = raster_input(p)?;
    let image = image_source(s, p, loaded.as_ref())?;
    let matrix = p
        .get("imageTransform")
        .map(|value| -> Result<Affine> {
            let a: [f64; 6] = serde_json::from_value(value.clone()).map_err(|e| bad(C, e.to_string()))?;
            if !a.iter().all(|v| v.is_finite()) {
                return Err(bad(C, "transform must be finite"));
            }
            Ok(Affine::new(a))
        })
        .transpose()?;
    let enabled = p.get("rasterEnabled").map(|v| v.as_bool().ok_or_else(|| bad(C, "rasterEnabled must be boolean"))).transpose()?;
    let remove = super::super::switch_or(p, "removeRaster", false, C)?;
    if (enabled.is_some() || remove) && (image.is_some() || matrix.is_some()) {
        return Err(bad(C, "choose a raster source/transform or a raster enable/remove operation"));
    }
    let paint = if image.is_none() && matrix.is_none() && enabled.is_none() && !remove {
        Some(super::super::paint::paint_from(s, p)?.unwrap_or_else(|| s.paint.fill.clone()))
    } else {
        None
    };
    let fit = super::super::switch_or(p, "fit", true, C)?;
    let mut changes = vec![];
    for reference in refs {
        let previous = material(&s.doc()?.doc, reference).ok_or_else(|| bad(C, "material missing"))?;
        let value = if let Some(image) = &image {
            let mut value = placed_image(image.clone(), &spec, reference, &targets, fit)?;
            if let Material::Raster { paint, .. } = &mut value {
                *paint = previous.color_paint().clone();
            }
            value
        } else if remove {
            Material::Paint { paint: previous.color_paint().clone() }
        } else if let Some(on) = enabled {
            let mut value = previous;
            let Material::Raster { enabled, .. } = &mut value else {
                return Err(bad(C, "selected area has no raster"));
            };
            *enabled = on;
            value
        } else if let Some(matrix) = matrix {
            let mut value = previous;
            let Material::Raster { image, .. } = &mut value else {
                return Err(bad(C, "selected area is not a raster fill"));
            };
            image.xf = matrix;
            value
        } else {
            let fallback = geometry::mapped_paint(paint.clone().ok_or_else(|| bad(C, "no fill specified"))?, geometry::inverse(spec.frame)?);
            match previous {
                Material::Raster { image, enabled, .. } => Material::Raster { image, enabled, paint: fallback },
                Material::Paint { .. } => Material::Paint { paint: fallback },
            }
        };
        changes.push((reference, value));
    }
    let retained_image = image.clone();
    let retained_name = p
        .get("path")
        .and_then(Value::as_str)
        .and_then(|p| std::path::Path::new(p).file_name())
        .and_then(|p| p.to_str())
        .unwrap_or("Raster")
        .to_string();
    s.edit("Set NURBS Area Fill", move |doc, _| {
        if let Some(image) = loaded {
            doc.images.insert(image.key, image.blob);
        }
        if let Some(mut image) = retained_image {
            let mut exists = false;
            doc.walk(|n| {
                if n.name.as_deref().is_some_and(|s| s.starts_with("Fill raster: "))
                    && matches!(&n.kind,NodeKind::Image(existing) if existing.key==image.key)
                {
                    exists = true;
                }
            });
            if !exists {
                image.xf = Affine::IDENTITY;
                image.link = None;
                let mut node =
                    vectorcraft_doc::Node::path(doc.alloc_id(), vectorcraft_geom::PathData::default(), vectorcraft_doc::Appearance::default());
                node.name = Some(format!("Fill raster: {retained_name}"));
                node.visible = false;
                node.kind = NodeKind::Image(image);
                doc.insert(None, usize::MAX, node)?;
            }
        }
        for (r, value) in changes {
            let mut spec = data(doc, r.owner)?;
            spec.materials.insert(r.key, value);
            store(doc, r.owner, spec)?;
        }
        if let Some(opacity) = opacity {
            let mut spec = data(doc, id)?;
            for face in &mut spec.faces {
                if targets.contains(&face.id) {
                    face.fill_opacity = opacity;
                }
            }
            store(doc, id, spec)?;
        }
        Ok(())
    })?;
    get(s, &json!({"id":id.0}))
}
