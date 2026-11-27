//! USD/Hydra image objects. Native rendering is provided by the desktop host.
use super::{CommandSpec, Result, Session, bad, cmd, has_doc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vectorcraft_doc::{ImageObject, Node, NodeId, NodeKind, ObjectAttributes};
use vectorcraft_geom::Affine;

pub const DATA_KEY: &str = "vectorcraft-hydra";
pub const CACHE_KEY: &str = "vectorcraft-hydra-cache";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Spec {
    pub scene: String,
    pub camera: String,
    pub renderer: String,
    pub frame: f64,
    pub width: u32,
    pub height: u32,
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    pub zoom: f64,
    pub distance: f64,
    pub target: [f64; 3],
    pub fov: f64,
    pub frame_scene: bool,
    pub samples: u32,
    pub iterations: u32,
    pub timeout: u32,
    pub complexity: f64,
    pub draw_mode: String,
    pub cull_style: String,
    pub lighting: bool,
    pub scene_materials: bool,
    pub scene_lights: bool,
    pub show_guides: bool,
    pub show_proxy: bool,
    pub show_render: bool,
    pub excluded_paths: Vec<String>,
    pub renderer_settings: serde_json::Map<String, Value>,
}
impl Default for Spec {
    fn default() -> Self {
        Self {
            scene: String::new(),
            camera: String::new(),
            renderer: "HdStormRendererPlugin".into(),
            frame: 1.0,
            width: 1024,
            height: 768,
            yaw: 45.0,
            pitch: 25.0,
            roll: 0.0,
            zoom: 1.0,
            distance: 10.0,
            target: [0.0; 3],
            fov: 45.0,
            frame_scene: true,
            samples: 64,
            iterations: 256,
            timeout: 60,
            complexity: 1.0,
            draw_mode: "smooth".into(),
            cull_style: "none".into(),
            lighting: true,
            scene_materials: true,
            scene_lights: true,
            show_guides: false,
            show_proxy: true,
            show_render: true,
            excluded_paths: Vec::new(),
            renderer_settings: serde_json::Map::new(),
        }
    }
}
impl Spec {
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.scene.trim().is_empty()
            || self.scene.len() > 32768
            || self.camera.len() > 4096
            || self.renderer.is_empty()
            || self.renderer.len() > 256
        {
            return Err("invalid USD path, camera or renderer id".into());
        }
        if self.width == 0
            || self.height == 0
            || self.width > 16384
            || self.height > 16384
            || u64::from(self.width) * u64::from(self.height) > 16_777_216
        {
            return Err("resolution must contain 1..16 million pixels; each side at most 16384".into());
        }
        if ![
            self.frame,
            self.yaw,
            self.pitch,
            self.roll,
            self.zoom,
            self.distance,
            self.fov,
            self.complexity,
            self.target[0],
            self.target[1],
            self.target[2],
        ]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 1e12)
            || !(-90.0..=90.0).contains(&self.pitch)
            || !(-180.0..=180.0).contains(&self.roll)
            || !(0.01..=100.0).contains(&self.zoom)
            || !(1.0..180.0).contains(&self.fov)
            || !(1.0..=2.0).contains(&self.complexity)
            || self.distance <= 0.0
        {
            return Err("invalid frame or camera values".into());
        }
        if self.samples == 0 || self.samples > 1_048_576 || self.iterations == 0 || self.iterations > 4096 || self.timeout == 0 || self.timeout > 3600
        {
            return Err("invalid render samples, iterations or timeout".into());
        }
        if !["points", "wireframe", "wireOnSurface", "flat", "smooth", "geometry", "geometryFlat", "geometrySmooth"]
            .contains(&self.draw_mode.as_str())
            || !["none", "back", "front", "backUnlessDoubleSided"].contains(&self.cull_style.as_str())
        {
            return Err("invalid Hydra draw mode or cull style".into());
        }
        if self.excluded_paths.len() > 4096
            || self.excluded_paths.iter().any(|p| {
                p.len() > 4096
                    || !p.starts_with('/')
                    || p.len() < 2
                    || p.split('/').skip(1).any(str::is_empty)
                    || p.chars().any(|c| c.is_whitespace() || matches!(c, '.' | '{' | '}' | '[' | ']'))
            })
        {
            return Err("excludedPaths must contain at most4096 absolute USD prim paths".into());
        }
        if self.renderer_settings.len() > 128
            || self.renderer_settings.iter().any(|(k, v)| {
                k.is_empty()
                    || k.len() > 256
                    || match v {
                        Value::Bool(_) => false,
                        Value::Number(n) => !n.as_f64().is_some_and(|v| v.is_finite()),
                        Value::String(s) => s.len() > 4096,
                        _ => true,
                    }
            })
        {
            return Err("rendererSettings must contain scalar bool, number or string values".into());
        }
        Ok(())
    }
    pub fn signature(&self) -> std::result::Result<String, String> {
        serde_json::to_string(self).map_err(|e| e.to_string())
    }
}

pub fn spec(node: &Node) -> Option<Spec> {
    if !matches!(node.kind, NodeKind::Image(_)) {
        return None;
    }
    node.extras().attrs.as_ref()?.data.iter().find(|(k, _)| k == DATA_KEY).and_then(|(_, v)| serde_json::from_str(v).ok())
}
pub fn is_hydra(node: &Node) -> bool {
    matches!(node.kind, NodeKind::Image(_)) && node.extras().attrs.as_ref().is_some_and(|a| a.data.iter().any(|(k, _)| k == DATA_KEY))
}
fn store(node: &mut Node, spec: &Spec) -> Result<()> {
    let value = spec.signature().map_err(|e| bad("hydra.set", e))?;
    let mut extras = node.extras_mut();
    let attrs = extras.attrs.get_or_insert_with(|| Box::new(ObjectAttributes::default()));
    attrs.data.retain(|(k, _)| k != DATA_KEY);
    attrs.data.push((DATA_KEY.into(), value));
    Ok(())
}
pub fn selected(s: &Session, p: &Value) -> Result<NodeId> {
    if let Some(id) = p.get("id").and_then(Value::as_u64) {
        return Ok(NodeId(id));
    }
    let selected = &s.doc()?.selection.objects;
    if selected.len() != 1 {
        return Err(bad("hydra.info", "select exactly one Hydra object or supply id"));
    }
    selected.iter().next().copied().ok_or_else(|| bad("hydra.info", "no object selected"))
}
pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "hydra.create",
            "Create Hydra Object",
            [],
            None,
            "{name?: string, spec: {scene, camera?, renderer?, frame?, width?, height?, yaw?, pitch?, distance?, target?, fov?, frameScene?, samples?, iterations?, timeout?}, x?, y?, displayWidth?: pt} create a USD-backed image with transparent cache -> {id}",
            has_doc,
            create
        ),
        cmd!(query "hydra.info","Hydra Object",[],None,"{id?} -> {id, spec, stale, cached}; data stays with copies and native/SVG saves",has_doc,info),
        cmd!(
            "hydra.set",
            "Hydra Settings",
            [],
            None,
            "{id?, values: {scene?, camera?, renderer?, frame?, width?, height?, yaw?, pitch?, distance?, target?, fov?, frameScene?, samples?, iterations?, timeout?}} updates settings in one undo step; old pixels stay until render",
            has_doc,
            set
        ),
        cmd!(
            "hydra.cache",
            "Hydra Render Result",
            [],
            None,
            "{id, signature, dataBase64} apply pixels only if captured settings still match; one undo step",
            has_doc,
            cache
        ),
    ]
}
fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let name = crate::cmd::create::object_name(p, "name", "hydra.create")?;
    let config: Spec = serde_json::from_value(p.get("spec").cloned().ok_or_else(|| bad("hydra.create", "spec is required"))?)
        .map_err(|e| bad("hydra.create", e.to_string()))?;
    config.validate().map_err(|e| bad("hydra.create", e))?;
    let n = |key, default| p.get(key).and_then(Value::as_f64).unwrap_or(default);
    let (x, y, w) = (n("x", 0.0), n("y", 0.0), n("displayWidth", 512.0));
    let h = w * f64::from(config.height) / f64::from(config.width);
    if ![x, y, w, h].iter().all(|v| v.is_finite() && v.abs() <= 1e8) || w <= 0.0 {
        return Err(bad("hydra.create", "invalid display rectangle"));
    }
    let parent = s.doc()?.target_parent()?;
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0]))
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| bad("hydra.create", e.to_string()))?;
    let image = super::fileio::raster_image(png.get_ref())?;
    let id = s.edit("Create Hydra Object", move |doc, selection| {
        let id = doc.alloc_id();
        let image_object = ImageObject {
            key: image.key.clone(),
            width: 1,
            height: 1,
            xf: Affine::translate((x, y)) * Affine::scale_non_uniform(w, h),
            link: None,
            placement: Default::default(),
            pixels: None,
        };
        let mut node = Node::new(id, NodeKind::Image(Box::new(image_object)));
        let filename = std::path::Path::new(&config.scene).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "USD".into());
        node.name = Some(name.unwrap_or_else(|| format!("Hydra - {filename}")));
        store(&mut node, &config)?;
        doc.images.insert(image.key, image.blob);
        doc.insert(parent, usize::MAX, node)?;
        selection.set([id]);
        Ok(id)
    })?;
    Ok(json!({"id":id.0}))
}
fn info(s: &mut Session, p: &Value) -> Result<Value> {
    let id = selected(s, p)?;
    let node = s.doc()?.doc.node(id).ok_or_else(|| bad("hydra.info", "object is missing"))?;
    let config = spec(node).ok_or_else(|| bad("hydra.info", "object is not a valid Hydra object"))?;
    let signature = config.signature().map_err(|e| bad("hydra.info", e))?;
    let cached = node.extras().attrs.as_ref().and_then(|a| a.data.iter().find(|(k, _)| k == CACHE_KEY)).map(|(_, v)| v);
    Ok(json!({"id":id.0,"spec":config,"stale":cached!=Some(&signature),"cached":cached.is_some()}))
}
fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let id = selected(s, p)?;
    if !s.doc()?.doc.is_editable(id) {
        return Err(bad("hydra.set", "object is locked or hidden"));
    }
    let old = s.doc()?.doc.node(id).and_then(spec).ok_or_else(|| bad("hydra.set", "not a Hydra object"))?;
    let mut merged = serde_json::to_value(&old).map_err(|e| bad("hydra.set", e.to_string()))?;
    let values = p.get("values").and_then(Value::as_object).ok_or_else(|| bad("hydra.set", "values must be an object"))?;
    if let Some(object) = merged.as_object_mut() {
        for (k, v) in values {
            object.insert(k.clone(), v.clone());
        }
    }
    let new: Spec = serde_json::from_value(merged).map_err(|e| bad("hydra.set", e.to_string()))?;
    new.validate().map_err(|e| bad("hydra.set", e))?;
    if old != new {
        s.edit("Hydra Settings", |doc, _| {
            let node = doc.node_mut(id).ok_or_else(|| bad("hydra.set", "object disappeared"))?;
            store(node, &new)
        })?;
    }
    info(s, &json!({"id":id.0}))
}
fn cache(s: &mut Session, p: &Value) -> Result<Value> {
    let id = selected(s, p)?;
    let config = s.doc()?.doc.node(id).and_then(spec).ok_or_else(|| bad("hydra.cache", "not a Hydra object"))?;
    let signature = config.signature().map_err(|e| bad("hydra.cache", e))?;
    if p.get("signature").and_then(Value::as_str) != Some(signature.as_str()) {
        return Err(bad("hydra.cache", "Hydra settings changed; stale result discarded"));
    }
    s.execute(
        "command.batch",
        &json!({"label":"Hydra Render","commands":[
            {"command":"image.replaceBytes","params":{"id":id.0,"dataBase64":p.get("dataBase64")}},
            {"command":"object.setProps","params":{"id":id.0,"data":{CACHE_KEY:signature}}}
        ]}),
    )
}
