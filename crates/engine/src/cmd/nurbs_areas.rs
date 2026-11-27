//! Command surface for editable contour partitions and shared/copyable area fills.
use std::sync::Arc;

use serde_json::{Value, json};
use vectorcraft_color::{Color, Paint};
use vectorcraft_doc::nurbs_areas::{Areas, MAX_DIVIDERS, Material, MaterialRef};
use vectorcraft_doc::{Appearance, Document, LiveShape, Node, NodeId, NodeKind};
use vectorcraft_geom::{Affine, PathData, Point, Shape};

use super::{CommandSpec, Result, Session, bad, cmd, f64_req, has_doc, id_param};

mod convert;
mod fill_impl;
mod geometry;
pub(crate) use geometry::refresh;

const CREATE: &str = "nurbs.areas.create";

fn position(p: &Value, x: &str, y: &str, c: &str) -> Result<Point> {
    let point = Point::new(f64_req(p, x, c)?, f64_req(p, y, c)?);
    if !point.is_finite() {
        return Err(bad(c, "point must be finite"));
    }
    Ok(point)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "nurbs.areas.appearance",
            "NURBS Areas Appearance",
            [],
            None,
            "{id?,regionColors?:bool,color?:hex,strokeColor?:hex,strokeWidth?:number,name?:string,visible?:bool,area?:id} common style or face name/visibility",
            has_doc,
            appearance
        ),
        cmd!(
            "nurbs.areas.create",
            "Create NURBS Areas",
            ["Object", "NURBS"],
            None,
            "{name?: string, base?:id, dividers?:[id...]} -> {id}; first selected object is base; closed paths convert to NURBS, rasters use their transformed rectangular boundary and retain image placement; other selected objects are NURBS dividers",
            has_doc,
            create
        ),
        cmd!(query "nurbs.areas.get", "Read NURBS Areas", [], None,
            "{id?} -> {id,base,dividers,faces,materials,problem}; id may be the group or any of its children", has_doc, get),
        cmd!(query "nurbs.areas.at", "Find NURBS Area", [], None,
            "{id?,x,y} -> {id,area}; without id find topmost areas object at document point", has_doc, at),
        cmd!(query "nurbs.areas.select", "Select NURBS Area", [], None,
            "{id?,area?:id,x?,y?} -> {id,area}; select a face without changing the document", has_doc, select),
        cmd!(
            "nurbs.areas.dividers",
            "Edit NURBS Area Dividers",
            [],
            None,
            "{id?,add?:[id...],remove?:[id...]} -> areas; add reparents existing native NURBS, remove releases dividers",
            has_doc,
            dividers
        ),
        cmd!(
            "nurbs.areas.fill",
            "Set NURBS Area Fill",
            [],
            None,
            "{id?,area?:id,areas?:[id...],x?,y?,color?,gradient?,swatch?,none?,opacity?:0..100,image?:id,path?:string,dataBase64?:string,imageTransform?:[a,b,c,d,e,f],fit?:bool,rasterEnabled?:bool,removeRaster?:bool} -> areas; paint edits retain an assigned raster; rasterEnabled toggles it; removeRaster retains ordinary paint; opacity updates targeted faces in the same edit",
            has_doc,
            fill
        ),
        cmd!(
            "nurbs.areas.sample",
            "Sample NURBS Area Fill",
            [],
            None,
            "{id?,area?:id,areas?:[id...],sourceOwner?:id,sourceArea?:id,sourceX?,sourceY?,mode?:copy|link} -> areas; copy gives each target an independent material",
            has_doc,
            sample
        ),
        cmd!("nurbs.areas.unique", "Make NURBS Area Fill Unique", [], None, "{id?,area?:id,areas?:[id...],x?,y?} -> areas", has_doc, unique),
    ]
}

pub(crate) fn source(doc: &Document, id: NodeId) -> Option<(vectorcraft_geom::nurbs::NurbsPath, Affine, bool)> {
    let NodeKind::Path { live: Some(live), .. } = &doc.node(id)?.kind else { return None };
    let LiveShape::Nurbs { curve, xf, preview, .. } = &**live else { return None };
    let base = curve.clone().with_pastes(vec![]).ok()?;
    Some((base, *xf, curve.is_periodic() || preview.is_closed()))
}

fn owner(s: &Session, p: &Value, command: &str) -> Result<NodeId> {
    let st = s.doc()?;
    if p.get("id").is_some() && id_param(p, "id").is_none_or(|id| id.0 == 0) {
        return Err(bad(command, "invalid areas id"));
    }
    let mut id = id_param(p, "id").or_else(|| st.selection.objects.first().copied()).ok_or_else(|| bad(command, "select NURBS areas"))?;
    for _ in 0..256 {
        if st.doc.node(id).is_some_and(|n| n.extras().nurbs_areas.is_some()) {
            return Ok(id);
        }
        id = st.doc.parent_of(id).ok_or_else(|| bad(command, "not a NURBS areas object"))?;
    }
    Err(bad(command, "NURBS areas parent nesting is too deep"))
}

fn list(p: &Value, name: &str, command: &str) -> Result<Vec<NodeId>> {
    let Some(value) = p.get(name) else { return Ok(vec![]) };
    let values = value.as_array().filter(|v| v.len() <= 512).ok_or_else(|| bad(command, "expected a bounded id array"))?;
    let ids = values
        .iter()
        .map(|v| v.as_u64().filter(|v| *v > 0).map(NodeId).ok_or_else(|| bad(command, "invalid object id")))
        .collect::<Result<Vec<_>>>()?;
    let mut seen = std::collections::BTreeSet::new();
    if !ids.iter().all(|id| seen.insert(*id)) {
        return Err(bad(command, "duplicate object id"));
    }
    Ok(ids)
}

fn data(doc: &Document, id: NodeId) -> Result<Areas> {
    doc.node(id).and_then(|n| n.extras().nurbs_areas.as_deref()).cloned().ok_or_else(|| bad("nurbs.areas", "areas object is missing"))
}

fn store(doc: &mut Document, id: NodeId, value: Areas) -> Result<()> {
    doc.node_mut(id).ok_or_else(|| bad("nurbs.areas", "areas object is missing"))?.extras_mut().nurbs_areas = Some(Box::new(value));
    Ok(())
}

pub fn material(doc: &Document, reference: MaterialRef) -> Option<Material> {
    doc.node(reference.owner)?.extras().nurbs_areas.as_ref()?.materials.get(&reference.key).cloned()
}

fn targets(s: &Session, p: &Value, spec: &Areas, command: &str) -> Result<Vec<NodeId>> {
    if p.get("area").is_some() && id_param(p, "area").is_none_or(|id| id.0 == 0) {
        return Err(bad(command, "invalid area id"));
    }
    let ids = if p.get("areas").is_some() {
        list(p, "areas", command)?
    } else if let Some(id) = id_param(p, "area") {
        vec![id]
    } else if p.get("x").is_some() || p.get("y").is_some() {
        let pos = position(p, "x", "y", command)?;
        vec![spec.faces.iter().find(|f| f.outline.to_bezpath().winding(pos) != 0).ok_or_else(|| bad(command, "point is outside areas"))?.id]
    } else {
        s.doc()?.selection.objects.iter().filter(|id| spec.faces.iter().any(|f| &f.id == *id)).copied().collect()
    };
    if ids.is_empty() || ids.iter().any(|id| !spec.faces.iter().any(|f| f.id == *id)) {
        return Err(bad(command, "select one or more areas"));
    }
    Ok(ids)
}

fn editable(s: &Session, id: NodeId) -> Result<()> {
    if s.doc()?.doc.is_editable(id) { Ok(()) } else { Err(bad("nurbs.areas", "areas object is hidden or locked")) }
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let name = crate::cmd::create::object_name(p, "name", CREATE)?;
    let st = s.doc()?;
    if p.get("base").is_some() && id_param(p, "base").is_none_or(|id| id.0 == 0) {
        return Err(bad(CREATE, "invalid base id"));
    }
    let selected = st.selection.objects.clone();
    let input = id_param(p, "base").or_else(|| selected.first().copied()).ok_or_else(|| bad(CREATE, "select a closed native NURBS base"))?;
    let clipped = convert::clipped_source(&st.doc, input);
    let base = clipped.as_ref().map_or(input, |source| source.1);
    let original = st.doc.node(base).ok_or_else(|| bad(CREATE, "base is missing"))?;
    if !supports_base(original) {
        return Err(bad(CREATE, "base must be a closed NURBS, closed path or raster"));
    }
    let mut converted = convert::base(original)?;
    if let NodeKind::Path { clipping, .. } = &mut converted.kind {
        *clipping = false;
    }
    let raster = clipped
        .as_ref()
        .map(|source| source.2.clone())
        .or_else(|| if let NodeKind::Image(image) = &original.kind { Some(image.clone()) } else { None });
    let raster_name = original.display_name();
    let base_opacity = clipped.as_ref().map_or(original.opacity, |source| source.3);
    let base_blend = clipped.as_ref().map_or(original.blend, |source| source.4);
    let clip_group = clipped.as_ref().map(|source| source.0);
    let dividers = if p.get("dividers").is_some() {
        list(p, "dividers", CREATE)?
    } else {
        selected.into_iter().filter(|id| *id != base && *id != input).collect()
    };
    if dividers.len() > MAX_DIVIDERS || dividers.contains(&base) {
        return Err(bad(CREATE, "invalid divider list"));
    }
    for id in std::iter::once(base).chain(dividers.iter().copied()) {
        if (id != base && source(&st.doc, id).is_none()) || !st.doc.is_editable(id) {
            return Err(bad(CREATE, "all sources must be editable native NURBS"));
        }
        let mut ancestor = st.doc.parent_of(id);
        while let Some(parent) = ancestor {
            if st.doc.node(parent).is_some_and(|n| n.extras().nurbs_areas.is_some()) {
                return Err(bad(CREATE, "source already belongs to NURBS areas"));
            }
            ancestor = st.doc.parent_of(parent);
        }
    }
    let parent = st.doc.parent_of(clip_group.unwrap_or(base));
    let common_appearance = st.doc.node(base).map(|n| (*n.appearance).clone()).unwrap_or_default();
    let initial = if !common_appearance.fill_paint().is_none() {
        common_appearance.fill_paint()
    } else if s.paint.fill.is_none() {
        Paint::solid(Color::WHITE)
    } else {
        s.paint.fill.clone()
    };
    let id = s.edit("Create NURBS Areas", move |doc, sel| {
        *doc.node_mut(base).ok_or_else(|| bad(CREATE, "base disappeared"))? = converted;
        let id = doc.alloc_id();
        let output = doc.alloc_id();
        let sources_id = doc.alloc_id();
        let clip_id = doc.alloc_id();
        let mut sources = vec![Arc::new(geometry::clip_node(clip_id, PathData::default()))];
        for source in std::iter::once(base).chain(dividers.iter().copied()) {
            let mut node = doc.remove(source)?;
            if source != base && node.appearance.stroke_paint().is_none() {
                Arc::make_mut(&mut node).appearance.set_stroke(Paint::solid(Color::BLACK));
            }
            sources.push(node);
        }
        if let Some(group) = clip_group {
            doc.remove(group)?;
        }
        let base_index = sources.iter().position(|n| n.id == base).ok_or_else(|| bad(CREATE, "base missing"))?;
        let mut base_node = sources.remove(base_index);
        Arc::make_mut(&mut base_node).opacity = 1.0;
        Arc::make_mut(&mut base_node).blend = Default::default();
        let mut source_group = Node::group(sources_id, sources);
        if let NodeKind::Group { clip, .. } = &mut source_group.kind {
            *clip = true;
        }
        source_group.name = Some("NURBS boundaries".into());
        let mut output_group = Node::group(output, vec![]);
        output_group.name = Some("NURBS area fills".into());
        let mut node = Node::group(id, vec![Arc::new(output_group), Arc::new(source_group), base_node]);
        node.name = Some(name.unwrap_or_else(|| "NURBS Areas".into()));
        node.opacity = base_opacity;
        node.blend = base_blend;
        let mut spec = Areas::new(base, dividers, output);
        spec.common_appearance = common_appearance;
        spec.common_appearance.set_fill(initial.clone());
        // A template material is copied for each initial face; equal paints are not linked.
        if let Some(mut image) = raster {
            let raster_frame = image.xf;
            image.xf = Affine::IDENTITY;
            image.link = None;
            let image_key = image.key.clone();
            let key = spec.add_material(Material::Raster { image: image.clone(), paint: initial, enabled: true }).map_err(|e| bad(CREATE, e))?;
            let outline = node
                .children()
                .and_then(|v| v.iter().find(|n| n.id == base))
                .and_then(|n| n.path_data())
                .cloned()
                .ok_or_else(|| bad(CREATE, "base contour disappeared"))?;
            let seed = vectorcraft_pathops::interior_point(&outline).ok_or_else(|| bad(CREATE, "empty raster boundary"))?;
            spec.faces.push(vectorcraft_doc::nurbs_areas::Area {
                rasters: std::collections::BTreeMap::from([(
                    image_key,
                    vectorcraft_doc::nurbs_areas::RasterAssignment { frame: raster_frame, transform: Affine::IDENTITY },
                )]),
                fill_opacity: 1.0,
                fill_blend: Default::default(),
                id: doc.alloc_id(),
                seed,
                outline,
                material: MaterialRef { owner: id, key },
            });
            let mut resource = Node::path(doc.alloc_id(), PathData::default(), Appearance::default());
            resource.kind = NodeKind::Image(image);
            resource.visible = false;
            resource.name = Some(format!("Fill raster: {raster_name}"));
            doc.insert(None, usize::MAX, resource)?;
        } else {
            spec.add_material(Material::Paint { paint: initial }).map_err(|e| bad(CREATE, e))?;
        }
        node.extras_mut().nurbs_areas = Some(Box::new(spec));
        doc.insert(parent, usize::MAX, node)?;
        sel.set([id]);
        Ok(id)
    })?;
    {
        let st = s.doc_mut()?;
        if st.isolation.is_some_and(|scope| st.doc.node(scope).is_none() || st.doc.ancestry(scope).is_some_and(|ids| ids.contains(&id))) {
            st.isolation = None;
        }
    }
    get(s, &json!({"id":id.0}))
}

/// Bases the Areas UI can offer without mutating or converting the document.
pub fn supports_base(node: &Node) -> bool {
    match &node.kind {
        NodeKind::Group { clip: true, children } if children.len() == 2 => {
            children.first().is_some_and(|n| supports_base(n)) && children.get(1).is_some_and(|n| matches!(n.kind, NodeKind::Image(_)))
        }
        NodeKind::Image(image) => image.width > 0 && image.height > 0,
        NodeKind::Path { path, live, .. } => {
            if let Some(LiveShape::Nurbs { curve, preview, .. }) = live.as_deref() {
                curve.is_periodic() || preview.is_closed()
            } else {
                path.subpaths.len() == 1 && path.is_closed()
            }
        }
        _ => false,
    }
}

fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let id = owner(s, p, "nurbs.areas.get")?;
    let doc = &s.doc()?.doc;
    let spec = data(doc, id)?;
    let faces: Vec<Value> = spec
        .faces
        .iter()
        .map(|f| {
            json!({"id":f.id.0,"seed":[f.seed.x,f.seed.y],
        "material":f.material,"fill":material(doc,f.material),
        "bounds":f.outline.bounds().map(|r| [r.x0,r.y0,r.width(),r.height()])})
        })
        .collect();
    Ok(json!({"id":id.0,"base":spec.base,"dividers":spec.dividers,"faces":faces,"materials":spec.materials,"problem":spec.problem}))
}

fn at(s: &mut Session, p: &Value) -> Result<Value> {
    let pos = position(p, "x", "y", "nurbs.areas.at")?;
    let filter = if p.get("id").is_some() { Some(owner(s, p, "nurbs.areas.at")?) } else { None };
    let doc = &s.doc()?.doc;
    let mut found = None;
    doc.walk(|node| {
        if filter.is_none_or(|id| id == node.id)
            && node.visible
            && doc.ancestry(node.id).is_some_and(|ids| ids.iter().all(|id| doc.node(*id).is_some_and(|n| n.visible)))
            && let Some(spec) = &node.extras().nurbs_areas
            && spec.problem.is_none()
            && let Some(face) = spec.faces.iter().find(|f| doc.node(f.id).is_some_and(|n| n.visible) && f.outline.to_bezpath().winding(pos) != 0)
        {
            found = Some((node.id, face.id));
        }
    });
    let (id, area) = found.ok_or_else(|| bad("nurbs.areas.at", "point is outside NURBS areas"))?;
    Ok(json!({"id":id.0,"area":area.0}))
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    let id = owner(s, p, "nurbs.areas.select")?;
    let spec = data(&s.doc()?.doc, id)?;
    let ids = targets(s, p, &spec, "nurbs.areas.select")?;
    s.select(|_, selection| selection.set(ids.iter().copied()))?;
    Ok(json!({"id":id.0,"area":ids.first().map(|id| id.0)}))
}

fn dividers(s: &mut Session, p: &Value) -> Result<Value> {
    let c = "nurbs.areas.dividers";
    let id = owner(s, p, c)?;
    editable(s, id)?;
    let mut spec = data(&s.doc()?.doc, id)?;
    let add = list(p, "add", c)?;
    let remove = list(p, "remove", c)?;
    let doc = &s.doc()?.doc;
    if add.iter().any(|v| *v == spec.base || spec.dividers.contains(v) || source(doc, *v).is_none())
        || remove.iter().any(|v| !spec.dividers.contains(v))
        || spec.dividers.len().saturating_add(add.len()) > MAX_DIVIDERS
    {
        return Err(bad(c, "invalid divider update"));
    }
    for source in &add {
        editable(s, *source)?;
        if doc
            .ancestry(*source)
            .is_some_and(|path| path.iter().any(|ancestor| *ancestor != id && doc.node(*ancestor).is_some_and(|n| n.extras().nurbs_areas.is_some())))
        {
            return Err(bad(c, "divider already belongs to NURBS areas; release it first"));
        }
    }
    let source_group =
        s.doc()?.doc.node(id).and_then(|n| n.children()).and_then(|v| v.get(1)).map(|n| n.id).ok_or_else(|| bad(c, "source group is missing"))?;
    let release_parent = s.doc()?.doc.parent_of(id);
    s.edit("Edit NURBS Area Dividers", move |doc, _| {
        for source in remove {
            let mut node = doc.remove(source)?;
            let restored = Arc::make_mut(&mut node);
            if let NodeKind::Path { path, live: Some(live), .. } = &mut restored.kind
                && let LiveShape::Nurbs { curve, preview, xf, .. } = &mut **live
            {
                let mut bp = curve.to_bezpath(0.025).map_err(|e| bad(c, e.to_string()))?;
                if preview.is_closed() {
                    bp.close_path();
                }
                *preview = PathData::from_bezpath(&bp);
                *path = preview.transformed(*xf);
            }
            restored.appearance =
                Appearance { items: spec.common_appearance.items.iter().filter(|i| !i.is_fill()).cloned().collect(), ..Default::default() }.into();
            doc.insert(release_parent, usize::MAX, (*node).clone())?;
            spec.dividers.retain(|v| *v != source);
        }
        for source in add {
            let mut node = doc.remove(source)?;
            if node.appearance.stroke_paint().is_none() {
                Arc::make_mut(&mut node).appearance.set_stroke(Paint::solid(Color::BLACK));
            }
            doc.insert(Some(source_group), usize::MAX, (*node).clone())?;
            spec.dividers.push(source);
        }
        store(doc, id, spec)
    })?;
    get(s, &json!({"id":id.0}))
}

fn fill(s: &mut Session, p: &Value) -> Result<Value> {
    fill_impl::run(s, p)
}

fn appearance(s: &mut Session, p: &Value) -> Result<Value> {
    let c = "nurbs.areas.appearance";
    let id = owner(s, p, c)?;
    let mut spec = data(&s.doc()?.doc, id)?;
    let target = if let Some(area) = id_param(p, "area") {
        if !spec.faces.iter().any(|f| f.id == area) {
            return Err(bad(c, "area is missing"));
        }
        area
    } else {
        id
    };
    let color = |key| -> Result<Option<Paint>> {
        p.get(key).map(|v| v.as_str().and_then(Color::from_hex).map(Paint::solid).ok_or_else(|| bad(c, "invalid color"))).transpose()
    };
    if let Some(value) = p.get("regionColors") {
        spec.region_colors = value.as_bool().ok_or_else(|| bad(c, "regionColors must be boolean"))?;
    }
    if let Some(paint) = color("color")? {
        spec.common_appearance.set_fill(paint);
    }
    if let Some(paint) = color("strokeColor")? {
        spec.common_appearance.set_stroke(paint);
    }
    if let Some(value) = p.get("strokeWidth") {
        let width = value.as_f64().filter(|v| v.is_finite() && (0.0..=10000.0).contains(v)).ok_or_else(|| bad(c, "invalid stroke width"))?;
        if let Some(stroke) = spec.common_appearance.stroke_mut() {
            stroke.width = width;
        }
    }
    let name = p.get("name").map(|v| v.as_str().filter(|s| s.len() <= 1024).map(str::to_owned).ok_or_else(|| bad(c, "invalid name"))).transpose()?;
    let visible = p.get("visible").map(|v| v.as_bool().ok_or_else(|| bad(c, "visible must be boolean"))).transpose()?;
    let opacity = p
        .get("opacity")
        .map(|v| v.as_f64().filter(|v| (0.0..=100.0).contains(v)).map(|v| (v / 100.0) as f32).ok_or_else(|| bad(c, "opacity must be 0..100")))
        .transpose()?;
    let blend =
        p.get("blend").map(|v| serde_json::from_value::<vectorcraft_color::BlendMode>(v.clone()).map_err(|e| bad(c, e.to_string()))).transpose()?;
    if target != id
        && let Some(face) = spec.faces.iter_mut().find(|f| f.id == target)
    {
        if let Some(opacity) = opacity {
            face.fill_opacity = opacity;
        }
        if let Some(blend) = blend {
            face.fill_blend = blend;
        }
    }
    s.edit("NURBS Areas Appearance", move |doc, _| {
        let node = doc.node_mut(target).ok_or_else(|| bad(c, "object missing"))?;
        if let Some(name) = name {
            node.name = Some(name);
        }
        if let Some(visible) = visible {
            node.visible = visible;
        }
        if target == id
            && let Some(opacity) = opacity
        {
            node.opacity = opacity;
        }
        if target == id
            && let Some(blend) = blend
        {
            node.blend = blend;
        }
        store(doc, id, spec)
    })?;
    get(s, &json!({"id":id.0}))
}

fn sample(s: &mut Session, p: &Value) -> Result<Value> {
    let c = "nurbs.areas.sample";
    if p.get("sourceOwner").is_some() && id_param(p, "sourceOwner").is_none_or(|id| id.0 == 0) {
        return Err(bad(c, "invalid source owner"));
    }
    let id = owner(s, p, c)?;
    editable(s, id)?;
    let mut spec = data(&s.doc()?.doc, id)?;
    let targets = targets(s, p, &spec, c)?;
    let source_id = id_param(p, "sourceOwner").unwrap_or(id);
    let source_spec = data(&s.doc()?.doc, source_id)?;
    let source_face = if let Some(source) = id_param(p, "sourceArea") {
        source_spec.faces.iter().find(|f| f.id == source)
    } else {
        let p = position(p, "sourceX", "sourceY", c)?;
        source_spec.faces.iter().find(|f| f.outline.to_bezpath().winding(p) != 0)
    }
    .ok_or_else(|| bad(c, "source area is missing"))?;
    let reference = source_face.material;
    let sampled_opacity = source_face.fill_opacity;
    let sampled_blend = source_face.fill_blend;
    let mut value = material(&s.doc()?.doc, reference).ok_or_else(|| bad(c, "source material is missing"))?;
    let mode = match p.get("mode") {
        None => "copy",
        Some(Value::String(s)) => s.as_str(),
        _ => return Err(bad(c, "mode must be copy or link")),
    };
    let link = match mode {
        "copy" => false,
        "link" => true,
        _ => return Err(bad(c, "mode must be copy or link")),
    };
    if !link {
        let xf = geometry::inverse(spec.frame)? * source_spec.frame;
        match &mut value {
            Material::Paint { paint } => *paint = geometry::mapped_paint(paint.clone(), xf),
            Material::Raster { paint, .. } => *paint = geometry::mapped_paint(paint.clone(), xf),
        }
    }
    s.edit("Sample NURBS Area Fill", move |doc, _| {
        for target in targets {
            let r = if link { reference } else { MaterialRef { owner: id, key: spec.add_material(value.clone()).map_err(|e| bad(c, e))? } };
            if let Some(face) = spec.faces.iter_mut().find(|f| f.id == target) {
                face.material = r;
                face.fill_opacity = sampled_opacity;
                face.fill_blend = sampled_blend;
            }
        }
        store(doc, id, spec)
    })?;
    get(s, &json!({"id":id.0}))
}

fn unique(s: &mut Session, p: &Value) -> Result<Value> {
    let c = "nurbs.areas.unique";
    let id = owner(s, p, c)?;
    editable(s, id)?;
    let mut spec = data(&s.doc()?.doc, id)?;
    let targets = targets(s, p, &spec, c)?;
    let doc = &s.doc()?.doc;
    let copies: Vec<_> = spec
        .faces
        .iter()
        .filter(|f| targets.contains(&f.id))
        .map(|f| material(doc, f.material).map(|m| (f.id, m)).ok_or_else(|| bad(c, "material is missing")))
        .collect::<Result<_>>()?;
    s.edit("Make NURBS Area Fill Unique", move |doc, _| {
        for (face, value) in copies {
            let key = spec.add_material(value).map_err(|e| bad(c, e))?;
            if let Some(face) = spec.faces.iter_mut().find(|f| f.id == face) {
                face.material = MaterialRef { owner: id, key };
            }
        }
        store(doc, id, spec)
    })?;
    get(s, &json!({"id":id.0}))
}
