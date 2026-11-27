//! Puppet Warp tool.
//!
//! With artwork selected the tool shows pins at once: the ones already placed on it, else
//! automatic pins at the centre and the end of each limb ([`default_pins`]). A click on the artwork
//! adds a pin and selects it; Shift-click adds pins to the selection (or takes them out); dragging
//! a pin moves every selected pin and warps the art; Alt-dragging near (not on) a selected pin
//! rotates the selected set about its centre; Delete/Backspace remove the selected pins.
//! Ctrl-click returns a pin to its birth position; Alt-press on a pin previews that return
//! until release, restoring the previous document without an undo step.
//! A click off the mesh places nothing and says so.
//! Escape cancels the drag and restores both the artwork and selected pins.
//!
//! The pins live in the document ([`PuppetPins`]) with the rest shape they started from, so every
//! warp starts from that shape (dragging a pin back restores the original, warps don't stack) and
//! Undo/Redo take the pins back with the art. They stay while the same artwork is selected; a new
//! selection starts afresh. Every change runs `object.puppetWarp {rest: true, ids, pins, moved,
//! births, angles, expand, resolution}` (pins = rest positions, moved = where they are now): adding or deleting pins
//! at once, drags as a preview committed on release, each one undo step.
//!
//! Control bar (`tool.setOption`): `showMesh` (on by default), `expand` (Expand Mesh, points, 0
//! allowed), `resolution` (8..48 divisions) and `selectAllPins`. The floating panel exposes
//! mesh detail and Reset to the rest mesh (selected pins, or all when none are selected).

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use vectorcraft_doc::{Document, Node, NodeId, PuppetPin, PuppetPins};
use vectorcraft_geom::{BezPath, Point, Rect};

use super::arap::{self, Mesh, MeshOptions, default_pins};
use super::puppet_solver::Method;
use super::{BLUE, collect_points, warp_node_with};
use crate::{Action, Cursor, Mods, Overlay, PointerEvent, PointerKind, Tool, ToolContext, ToolKey};

/// Outlines and bounds of the given objects (what the mesh is built over).
pub fn mesh_input(doc: &Document, ids: &[NodeId]) -> Option<(Vec<BezPath>, Rect)> {
    let nodes: Vec<&Node> = ids.iter().map(|id| doc.node(*id)).collect::<Option<_>>()?;
    outlines_of(&nodes)
}

fn outlines_of(nodes: &[&Node]) -> Option<(Vec<BezPath>, Rect)> {
    let mut outlines = vec![];
    let mut pts = vec![];
    for n in nodes {
        collect_points(n, &mut pts);
        n.walk(&mut |c| {
            if let Some(p) = c.path_data() {
                outlines.push(p.to_bezpath());
            }
        });
    }
    let first = *pts.first()?;
    let b = pts.iter().fold(Rect::from_points(first, first), |r, p| r.union_pt(*p));
    Some((outlines, b))
}

/// The mesh the engine uses for `ids` (shared so tool overlays match the command).
pub fn mesh_for(doc: &Document, ids: &[NodeId], expand: f64) -> Option<Mesh> {
    mesh_for_resolution(doc, ids, expand, 20)
}

pub fn mesh_for_resolution(doc: &Document, ids: &[NodeId], expand: f64, resolution: usize) -> Option<Mesh> {
    let (o, b) = mesh_input(doc, ids)?;
    Some(Mesh::build(&o, b, MeshOptions { expand, resolution: resolution.clamp(8, 48) }))
}

/// The mesh over `nodes` (a rest shape).
fn mesh_of(nodes: &[Arc<Node>], expand: f64, resolution: usize) -> Option<Mesh> {
    let refs: Vec<&Node> = nodes.iter().map(|n| n.as_ref()).collect();
    let (o, b) = outlines_of(&refs)?;
    Some(Mesh::build(&o, b, MeshOptions { expand, resolution: resolution.clamp(8, 48) }))
}

/// The solver's view of the pins.
fn solver_pins(pins: &[PuppetPin]) -> Vec<arap::Pin> {
    pins.iter().map(|q| arap::Pin { angle: q.angle, ..arap::Pin::new(q.rest, q.at) }).collect()
}

/// Do the pins leave the art as it is (each where it started, turned by nothing)?
fn at_rest(pins: &[PuppetPin]) -> bool {
    pins.iter().all(|q| q.rest == q.at && q.angle.is_none_or(|a| a == 0.0))
}

/// A rest shape and the pins placed on it (`None`: none yet).
pub type RestPins = (Vec<Arc<Node>>, Option<Vec<PuppetPin>>);

/// The rest shape of `ids` and the pins placed on it: the document's pins when they belong to
/// these objects as the last warp left them; when something else edited them since, the same pins
/// starting again from the objects as they are; `None` pins: none placed yet.
pub fn rest_and_pins(doc: &Document, ids: &[NodeId]) -> Option<RestPins> {
    let current: Vec<Arc<Node>> = ids.iter().map(|id| doc.node_arc(*id).cloned()).collect::<Option<_>>()?;
    Some(match doc.puppet.as_deref().filter(|p| p.ids == ids) {
        Some(p) if p.holds(doc, ids) => (p.rest.clone(), Some(p.pins.clone())),
        Some(p) => (current, Some(p.pins.iter().map(|q| PuppetPin { rest: q.at, at: q.at, birth: q.birth, angle: q.angle.map(|_| 0.0) }).collect())),
        None => (current, None),
    })
}

/// The Puppet Warp pins in effect on some objects, with the mesh they warp.
pub struct PinSet {
    pub resolution: usize,
    pub method: Method,
    pub ids: Vec<NodeId>,
    pub pins: Vec<PuppetPin>,
    /// No pin was placed yet: these are the automatic ones.
    pub auto: bool,
    pub mesh: Mesh,
    /// The mesh vertices as the pins warp them.
    pub deformed: Vec<Point>,
    /// The pins warp the art (else `deformed` is the rest mesh).
    warped: bool,
}

impl PinSet {
    /// The pins on `ids` (see [`rest_and_pins`]) with the mesh built with Expand `expand`.
    pub fn of(doc: &Document, ids: &[NodeId], expand: f64) -> Option<Self> {
        Self::of_method(doc, ids, expand, Method::Basic)
    }

    /// Build the overlay and inverse mapping with the same solver as the engine.
    pub fn of_method(doc: &Document, ids: &[NodeId], expand: f64, method: Method) -> Option<Self> {
        let resolution = doc.puppet.as_ref().filter(|p| p.ids == ids).map_or(20, |p| p.resolution);
        Self::of_resolution(doc, ids, expand, method, resolution)
    }

    pub fn of_resolution(doc: &Document, ids: &[NodeId], expand: f64, method: Method, resolution: usize) -> Option<Self> {
        let resolution = resolution.clamp(8, 48);
        let (rest, pins) = rest_and_pins(doc, ids)?;
        let mesh = mesh_of(&rest, expand, resolution)?;
        let auto = pins.is_none();
        let pins = pins.unwrap_or_else(|| default_pins(&mesh).into_iter().map(|p| PuppetPin { rest: p, at: p, birth: p, angle: None }).collect());
        let warped = !at_rest(&pins);
        let deformed = if warped { method.deform(&mesh, &solver_pins(&pins)) } else { mesh.verts.clone() };
        Some(Self { resolution, method, ids: ids.to_vec(), pins, auto, mesh, deformed, warped })
    }
    /// Where on the rest shape the art now at `q` comes from (None: off the mesh).
    pub fn rest_of(&self, q: Point) -> Option<Point> {
        if self.warped { self.mesh.unmap(&self.deformed, q) } else { self.mesh.contains(q).then_some(q) }
    }
    /// The turn (radians) the art has around pin `i`: the one it holds, else the warp's there.
    pub fn turn_of(&self, i: usize) -> f64 {
        self.pins.get(i).map_or(0.0, |q| q.angle.or_else(|| self.mesh.turn_at(&self.deformed, q.rest)).unwrap_or(0.0))
    }
    /// The `object.puppetWarp` params that set `pins` on these objects.
    pub fn params(&self, pins: &[PuppetPin], expand: f64) -> Value {
        json!({
            "rest": true,
            "ids": crate::json_ids(&self.ids),
            "pins": pins.iter().map(|q| json!([q.rest.x, q.rest.y])).collect::<Vec<_>>(),
            "moved": pins.iter().map(|q| json!([q.at.x, q.at.y])).collect::<Vec<_>>(),
            "births": pins.iter().map(|q| json!([q.birth.x, q.birth.y])).collect::<Vec<_>>(),
            "angles": pins.iter().map(|q| q.angle.map(f64::to_degrees)).collect::<Vec<_>>(),
            "expand": expand,
            "method": self.method.name(),
            "resolution": self.resolution,
        })
    }
    /// The warped mesh as one path (for the overlay).
    fn mesh_path(&self) -> BezPath {
        let mut bp = BezPath::new();
        for t in &self.mesh.tris {
            let [a, b, c] = t.map(|i| self.deformed.get(i).copied().unwrap_or(self.mesh.verts[i]));
            bp.move_to(a);
            bp.line_to(b);
            bp.line_to(c);
            bp.close_path();
        }
        bp
    }
}

/// Put `pins` on `ids`: warp their rest shape (see [`rest_and_pins`]) so each pin lands where it
/// is now, and keep the pins in the document. With no pins the art stays as it is and the pins
/// start again from it.
pub fn warp_from_rest(doc: &mut Document, ids: &[NodeId], pins: Vec<PuppetPin>, expand: f64) -> Result<(), String> {
    warp_from_rest_with_method(doc, ids, pins, expand, Method::Basic)
}

/// Deform from the unchanged rest shape using the selected mesh solver.
pub fn warp_from_rest_with_method(doc: &mut Document, ids: &[NodeId], pins: Vec<PuppetPin>, expand: f64, method: Method) -> Result<(), String> {
    let resolution = doc.puppet.as_ref().filter(|p| p.ids == ids).map_or(20, |p| p.resolution);
    warp_from_rest_with_resolution(doc, ids, pins, expand, method, resolution)
}

pub fn warp_from_rest_with_resolution(
    doc: &mut Document,
    ids: &[NodeId],
    pins: Vec<PuppetPin>,
    expand: f64,
    method: Method,
    resolution: usize,
) -> Result<(), String> {
    let resolution = resolution.clamp(8, 48);
    let (rest, _) = rest_and_pins(doc, ids).ok_or("nothing to warp")?;
    let rest = if pins.is_empty() {
        ids.iter().map(|id| doc.node_arc(*id).cloned()).collect::<Option<Vec<_>>>().ok_or("nothing to warp")?
    } else {
        let mesh = mesh_of(&rest, expand, resolution).ok_or("nothing to warp")?;
        if let Some(i) = pins.iter().position(|q| !mesh.contains(q.rest)) {
            return Err(format!("pin {i} is off the artwork (outside its mesh)"));
        }
        let deformed = (!at_rest(&pins)).then(|| method.deform(&mesh, &solver_pins(&pins)));
        for (id, r) in ids.iter().zip(&rest) {
            let mut n = Node::clone(r);
            if let Some(deformed) = &deformed {
                warp_node_with(&mut n, &|q| mesh.map(deformed, q));
            }
            *doc.node_mut(*id).ok_or("the artwork is gone")? = n;
        }
        rest
    };
    let result = ids.iter().map(|id| doc.node_arc(*id).cloned()).collect::<Option<Vec<_>>>().ok_or("the artwork is gone")?;
    doc.puppet = Some(Arc::new(PuppetPins { resolution, ids: ids.to_vec(), rest, result, pins }));
    Ok(())
}

/// Within this many pixels of a selected pin (and not on it), Alt-dragging turns the art around it.
const TURN_REACH_PX: f64 = 24.0;
/// Radius (pixels) of the dotted circle shown around the pin the art would turn around.
const TURN_RING_PX: f64 = 16.0;
/// The feedback for a click off the mesh.
const OFF_MESH: &str = "Pins go on the artwork";
const WARN: [u8; 3] = [0xd9, 0x3f, 0x3f];

/// A drag in progress.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Gesture {
    /// The selected pins move by `to - from`.
    Move { from: Point, to: Point },
    /// Selected pins turn around `center`; `from` is the initial pointer angle,
    /// and `angle` the rotation since press. `pin` identifies the rotation handle.
    Turn { pin: usize, center: Point, from: f64, angle: f64 },
    /// A momentary return: restore the interaction snapshot on release.
    Peek { pin: usize },
}

/// What the cached pins were computed from (holding the objects keeps the pointers unique).
struct Key {
    resolution: usize,
    method: Method,
    ids: Vec<NodeId>,
    nodes: Vec<Arc<Node>>,
    puppet: Option<Arc<PuppetPins>>,
    expand: f64,
}

impl Key {
    fn of(cx: &ToolContext, expand: f64, resolution: usize) -> Option<Self> {
        let ids = cx.selection.objects.clone();
        let nodes = ids.iter().map(|id| cx.doc.node_arc(*id).cloned()).collect::<Option<_>>()?;
        Some(Self { resolution, method: cx.puppet_method, ids, nodes, puppet: cx.doc.puppet.clone(), expand })
    }
    fn same(&self, o: &Key) -> bool {
        let ptrs = |a: &[Arc<Node>], b: &[Arc<Node>]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y));
        let puppet = match (&self.puppet, &o.puppet) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        self.resolution == o.resolution
            && self.method == o.method
            && self.ids == o.ids
            && ptrs(&self.nodes, &o.nodes)
            && puppet
            && self.expand == o.expand
    }
}

struct Cached {
    key: Key,
    set: PinSet,
    mesh: BezPath,
}

pub struct PuppetWarpTool {
    resolution: usize,
    /// The objects the selected pins belong to.
    ids: Vec<NodeId>,
    /// Selected pins (indices into the pins).
    selected: Vec<usize>,
    drag: Option<Gesture>,
    /// The selected pins before the press that began the drag (Escape puts them back).
    before_drag: Vec<usize>,
    /// The pins as the drag began (each preview starts from them).
    start: Option<Arc<Cached>>,
    /// The pointer and the modifiers held while hovering (for the turn ring).
    hover: Option<(Point, Mods)>,
    /// Where a click off the mesh was (its feedback shows until the pointer moves on).
    off_mesh: Option<Point>,
    /// Control bar: Show Mesh.
    show_mesh: bool,
    /// Control bar: Expand Mesh (points, 0 allowed).
    expand: f64,
    /// The pins and mesh of the selection, recomputed when the art, its pins or Expand change
    /// (overlays ask every frame).
    cache: Mutex<Option<Arc<Cached>>>,
}

impl Default for PuppetWarpTool {
    fn default() -> Self {
        Self {
            resolution: 20,
            ids: vec![],
            selected: vec![],
            drag: None,
            before_drag: vec![],
            start: None,
            hover: None,
            off_mesh: None,
            show_mesh: true,
            expand: 3.0,
            cache: Mutex::new(None),
        }
    }
}

impl PuppetWarpTool {
    /// The pins on the selection (None: nothing selected).
    fn pins(&self, cx: &ToolContext) -> Option<Arc<Cached>> {
        let resolution = cx.doc.puppet.as_ref().filter(|p| p.ids == cx.selection.objects).map_or(self.resolution, |p| p.resolution);
        let key = Key::of(cx, self.expand, resolution).filter(|k| !k.ids.is_empty())?;
        let mut cache = self.cache.lock().ok();
        if let Some(c) = cache.as_deref().and_then(Option::as_ref).filter(|c| c.key.same(&key)) {
            return Some(c.clone());
        }
        let set = PinSet::of_resolution(cx.doc, &key.ids, self.expand, cx.puppet_method, resolution)?;
        let c = Arc::new(Cached { mesh: set.mesh_path(), key, set });
        if let Some(slot) = cache.as_deref_mut() {
            *slot = Some(c.clone());
        }
        Some(c)
    }
    /// The last pins computed (for `options`, which has no document).
    fn last_pins(&self) -> Option<Arc<Cached>> {
        self.cache.lock().ok().and_then(|c| c.clone())
    }
    /// A new selection starts with no pin selected.
    fn sync(&mut self, cx: &ToolContext) {
        if cx.selection.objects != self.ids {
            self.ids = cx.selection.objects.clone();
            self.selected.clear();
        }
    }
    fn pin_at(cx: &ToolContext, set: &PinSet, p: Point) -> Option<usize> {
        let tol = cx.tol(7.0);
        set.pins.iter().enumerate().map(|(i, q)| (i, q.at.distance(p))).filter(|(_, d)| *d <= tol).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
    }
    /// The selected pin the art would turn around with Alt held at `p`: near it, not on a pin.
    fn turn_pin_at(&self, cx: &ToolContext, set: &PinSet, p: Point) -> Option<usize> {
        if Self::pin_at(cx, set, p).is_some() {
            return None;
        }
        let reach = cx.tol(TURN_REACH_PX);
        self.selected
            .iter()
            .filter_map(|&i| Some((i, set.pins.get(i)?.at.distance(p))))
            .filter(|(_, d)| *d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }
    /// The pins during gesture `g`.
    fn targets(&self, set: &PinSet, g: Gesture) -> Vec<PuppetPin> {
        let mut pins = set.pins.clone();
        for (i, q) in pins.iter_mut().enumerate() {
            match g {
                Gesture::Move { from, to } if self.selected.contains(&i) => q.at += to - from,
                Gesture::Turn { center, angle, .. } if self.selected.contains(&i) => {
                    let (s, c) = angle.sin_cos();
                    let d = q.at - center;
                    q.at = center + vectorcraft_geom::Vec2::new(c * d.x - s * d.y, s * d.x + c * d.y);
                    q.angle = Some(set.turn_of(i) + angle);
                }
                Gesture::Peek { pin } if pin == i => {
                    q.at = q.birth;
                    q.angle = None;
                }
                _ => {}
            }
        }
        pins
    }
    /// Run `object.puppetWarp` with `pins`, then look at the pins it left.
    fn apply(&self, set: &PinSet, pins: &[PuppetPin]) -> Vec<Action> {
        vec![Action::Exec("object.puppetWarp".into(), set.params(pins, self.expand)), Action::Notify("pins".into())]
    }
    fn turn_center(&self, set: &PinSet, fallback: Point) -> Point {
        let points: Vec<_> = self.selected.iter().filter_map(|&i| set.pins.get(i).map(|q| q.at)).collect();
        if points.is_empty() {
            return fallback;
        }
        Point::new(points.iter().map(|p| p.x).sum::<f64>() / points.len() as f64, points.iter().map(|p| p.y).sum::<f64>() / points.len() as f64)
    }
    /// Select pin `i` (Shift: add it to the selection or take it out).  whether it is selected.
    fn pick(&mut self, i: usize, shift: bool) -> bool {
        match (shift, self.selected.iter().position(|s| *s == i)) {
            (true, Some(k)) => {
                self.selected.remove(k);
                false
            }
            (true, None) => {
                self.selected.push(i);
                true
            }
            // A press on one of several selected pins drags them all.
            (false, Some(_)) => true,
            (false, None) => {
                self.selected = vec![i];
                true
            }
        }
    }
}

impl Tool for PuppetWarpTool {
    fn id(&self) -> &'static str {
        "puppetWarp"
    }
    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        let p = ev.pos;
        match ev.kind {
            PointerKind::Move => {
                self.hover = Some((p, ev.mods));
                if self.off_mesh.is_some_and(|q| q.distance(p) > cx.tol(6.0)) {
                    self.off_mesh = None;
                }
                vec![]
            }
            PointerKind::Down => {
                self.sync(cx);
                self.off_mesh = None;
                let Some(c) = self.pins(cx) else {
                    // Click an object to select it: its pins appear at once.
                    if let Some(h) = vectorcraft_doc::hit::hit_test(cx.doc, p, cx.hit_options()) {
                        return vec![
                            Action::Exec("select.set".into(), json!({"ids": [h.top_object(cx.isolation).0]})),
                            Action::Notify("pins".into()),
                        ];
                    }
                    return vec![];
                };
                let set = &c.set;
                if let Some(i) = Self::pin_at(cx, set, p) {
                    if ev.mods.ctrl || ev.mods.cmd {
                        self.pick(i, false);
                        let mut pins = set.pins.clone();
                        pins[i].at = pins[i].birth;
                        pins[i].angle = None;
                        return self.apply(set, &pins);
                    }
                    if ev.mods.alt {
                        self.before_drag = self.selected.clone();
                        self.pick(i, false);
                        let g = Gesture::Peek { pin: i };
                        self.drag = Some(g);
                        self.start = Some(c.clone());
                        return vec![
                            Action::Begin("Puppet Warp Preview".into()),
                            Action::Preview("object.puppetWarp".into(), set.params(&self.targets(set, g), self.expand)),
                        ];
                    }
                }
                if ev.mods.alt
                    && let Some(i) = self.turn_pin_at(cx, set, p)
                    && let Some(q) = set.pins.get(i)
                {
                    let center = self.turn_center(set, q.at);
                    self.drag = Some(Gesture::Turn { pin: i, center, from: (p - center).atan2(), angle: 0.0 });
                    self.before_drag = self.selected.clone();
                    self.start = Some(c.clone());
                    return vec![Action::Begin("Puppet Warp".into())];
                }
                if let Some(i) = Self::pin_at(cx, set, p) {
                    let before = self.selected.clone();
                    if !self.pick(i, ev.mods.shift) {
                        return vec![];
                    }
                    self.drag = Some(Gesture::Move { from: p, to: p });
                    self.before_drag = before;
                    self.start = Some(c.clone());
                    return vec![Action::Begin("Puppet Warp".into())];
                }
                match set.rest_of(p) {
                    Some(rest) => {
                        let mut pins = set.pins.clone();
                        pins.push(PuppetPin { rest, at: p, birth: p, angle: None });
                        self.pick(pins.len() - 1, ev.mods.shift);
                        self.apply(set, &pins)
                    }
                    None => {
                        // Off the mesh: nothing to pin there (the feedback says so).
                        self.off_mesh = Some(p);
                        if !ev.mods.shift {
                            self.selected.clear();
                        }
                        vec![]
                    }
                }
            }
            PointerKind::Drag => {
                let (Some(mut g), Some(c)) = (self.drag, self.start.clone()) else { return vec![] };
                match &mut g {
                    Gesture::Move { to, .. } => *to = p,
                    Gesture::Turn { center, from, angle, .. } => {
                        *angle = (p - *center).atan2() - *from;
                    }
                    Gesture::Peek { .. } => return vec![],
                }
                self.drag = Some(g);
                vec![Action::Preview("object.puppetWarp".into(), c.set.params(&self.targets(&c.set, g), self.expand))]
            }
            PointerKind::Up => match self.drag.take() {
                Some(Gesture::Peek { .. }) => {
                    self.start = None;
                    vec![Action::Cancel, Action::Notify("pins".into())]
                }
                Some(_) => {
                    self.start = None;
                    vec![Action::Commit, Action::Notify("pins".into())]
                }
                None => vec![],
            },
            PointerKind::DoubleClick | PointerKind::TripleClick => vec![],
        }
    }
    /// Delete/Backspace remove the selected pins; with none selected they are the shortcut's
    /// (Clear deletes the selected objects).
    fn claims_key(&self, cx: &ToolContext, key: ToolKey) -> bool {
        if key == ToolKey::Escape && self.drag.is_some() {
            return true;
        }
        matches!(key, ToolKey::Delete | ToolKey::Backspace)
            && self.drag.is_none()
            && cx.selection.objects == self.ids
            && self.pins(cx).is_some_and(|c| self.selected.iter().any(|i| *i < c.set.pins.len()))
    }
    /// Escape during a pin drag or a turn cancels it: the art and its pins go back to the start of
    /// the drag, and the pins selected before the press are selected again.
    fn key(&mut self, cx: &ToolContext, key: ToolKey, _mods: Mods) -> Vec<Action> {
        if key == ToolKey::Escape && self.drag.take().is_some() {
            self.start = None;
            self.selected = std::mem::take(&mut self.before_drag);
            return vec![Action::Cancel, Action::Notify("pins".into())];
        }
        if !self.claims_key(cx, key) {
            return vec![];
        }
        let Some(c) = self.pins(cx) else { return vec![] };
        let gone = std::mem::take(&mut self.selected);
        let pins: Vec<PuppetPin> = c.set.pins.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, q)| *q).collect();
        self.apply(&c.set, &pins)
    }
    fn overlays(&self, cx: &ToolContext) -> Vec<Overlay> {
        let mut out = vec![];
        if let Some(c) = self.pins(cx) {
            if self.show_mesh {
                out.push(Overlay::Path { path: c.mesh.clone(), color: [0x9a, 0x9a, 0x9a], width: 0.5, dashed: false });
            }
            let r = cx.tol(5.0);
            let hovered = self.hover.and_then(|(p, _)| Self::pin_at(cx, &c.set, p));
            for (i, q) in c.set.pins.iter().enumerate() {
                let sel = self.selected.contains(&i) && cx.selection.objects == self.ids;
                let color = if hovered == Some(i) { [255, 196, 80] } else { BLUE };
                out.push(Overlay::Path {
                    path: super::ellipse_path(q.at, if hovered == Some(i) { r * 1.3 } else { r }, if hovered == Some(i) { r * 1.3 } else { r }, 0.0),
                    color,
                    width: if sel { 3.0 } else { 1.5 },
                    dashed: false,
                });
                out.push(Overlay::Anchor { p: q.at, color, filled: sel, size: 3.0 });
            }
            // The dotted circle of a turn: around the pin being turned, or the one Alt would turn.
            let ring = match (self.drag, self.hover) {
                (Some(Gesture::Turn { pin, .. }), _) => Some(pin),
                (None, Some((h, mods))) if mods.alt => self.turn_pin_at(cx, &c.set, h),
                _ => None,
            };
            if let Some(q) = ring.and_then(|i| c.set.pins.get(i)) {
                let rr = cx.tol(TURN_RING_PX);
                let center = self.turn_center(&c.set, q.at);
                out.push(Overlay::Path { path: super::ellipse_path(center, rr, rr, 0.0), color: BLUE, width: 1.0, dashed: true });
            }
        }
        if let Some(p) = self.off_mesh {
            out.push(Overlay::Label { p, text: OFF_MESH.into(), color: WARN });
        }
        out
    }
    fn cursor(&self, cx: &ToolContext, p: Point, mods: Mods) -> Cursor {
        let Some(c) = self.pins(cx) else { return Cursor::Arrow };
        if mods.alt && self.turn_pin_at(cx, &c.set, p).is_some() {
            Cursor::Rotate
        } else if Self::pin_at(cx, &c.set, p).is_some() {
            Cursor::Move
        } else if c.set.rest_of(p).is_some() {
            Cursor::PuppetPin
        } else {
            // Off the mesh: no pin goes there.
            Cursor::NotAllowed
        }
    }
    fn options(&self) -> Value {
        let cached = self.last_pins();
        let pins = cached.as_ref().map(|c| c.set.pins.iter().map(|q| json!([q.at.x, q.at.y])).collect::<Vec<_>>()).unwrap_or_default();
        let resolution = cached.as_ref().map_or(self.resolution, |c| c.set.resolution);
        let selected = if cached.as_ref().is_some_and(|c| c.key.ids == self.ids) { self.selected.clone() } else { Vec::new() };
        json!({"showMesh": self.show_mesh, "expand": self.expand, "resolution": resolution, "pins": pins, "selected": selected, "ids": crate::json_ids(&self.ids)})
    }
    fn set_option(&mut self, key: &str, value: &Value) {
        match key {
            "resolution" => {
                if let Some(v) = value.as_u64() {
                    self.resolution = v.clamp(8, 48) as usize;
                    if let Ok(mut cache) = self.cache.lock() {
                        *cache = None;
                    }
                }
            }
            "showMesh" => self.show_mesh = value.as_bool().unwrap_or(self.show_mesh),
            "expand" => {
                if let Some(v) = value.as_f64().filter(|v| v.is_finite()) {
                    self.expand = v.clamp(0.0, 1000.0);
                }
            }
            // Select All Pins (false: deselect them all).
            "selectAllPins" => {
                let n = self.last_pins().map_or(0, |c| c.set.pins.len());
                self.selected = if value.as_bool() == Some(false) { vec![] } else { (0..n).collect() };
            }
            _ => {}
        }
    }
    /// `showMesh`, `selectAllPins` and `expand`; `pins` and `selected` are read only.
    fn check_option(&self, key: &str, value: &Value) -> Result<(), String> {
        use crate::option_check as c;
        match key {
            "showMesh" | "selectAllPins" => c::boolean(key, value),
            "expand" => c::number(key, value, 0.0, 1000.0),
            _ => Err(c::unknown(key)),
        }
    }
    fn busy(&self) -> bool {
        self.drag.is_some()
    }
    fn notify(&mut self, cx: &ToolContext, _what: &str) {
        self.sync(cx);
        // Pick up the pins the command left (and drop selected pins that are gone).
        let n = self.pins(cx).map_or(0, |c| c.set.pins.len());
        self.selected.retain(|i| *i < n);
    }
    fn deactivate(&mut self, _cx: &ToolContext) -> Vec<Action> {
        self.selected.clear();
        self.hover = None;
        self.off_mesh = None;
        if let Ok(mut c) = self.cache.lock() {
            *c = None;
        }
        self.start = None;
        match self.drag.take() {
            Some(Gesture::Peek { .. }) => vec![Action::Cancel],
            Some(_) => vec![Action::Commit],
            None => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;
    use vectorcraft_doc::Selection;

    fn alt() -> Mods {
        Mods { alt: true, ..Default::default() }
    }

    fn shift() -> Mods {
        Mods { shift: true, ..Default::default() }
    }

    /// The tool on a document, running the `object.puppetWarp` actions it emits the way the
    /// engine does (previews on the snapshot taken at Begin).
    struct Rig {
        doc: Document,
        sel: Selection,
        base: Option<Document>,
        tool: PuppetWarpTool,
        /// The params of the last command run.
        last: Value,
    }

    impl Rig {
        fn new() -> Self {
            let (doc, id) = doc_with_rect();
            Self { doc, sel: Selection { objects: vec![id], ..Default::default() }, base: None, tool: PuppetWarpTool::default(), last: Value::Null }
        }
        fn run(&mut self, p: &Value) {
            let pts = |k: &str| -> Vec<Point> {
                p[k].as_array().unwrap().iter().map(|q| Point::new(q[0].as_f64().unwrap(), q[1].as_f64().unwrap())).collect()
            };
            let angles = p["angles"].as_array().unwrap().iter().map(|a| a.as_f64().map(f64::to_radians));
            let births = pts("births");
            let pins = pts("pins")
                .into_iter()
                .zip(pts("moved"))
                .zip(angles)
                .enumerate()
                .map(|(i, ((rest, at), angle))| PuppetPin { rest, at, birth: births[i], angle })
                .collect();
            let ids: Vec<NodeId> = p["ids"].as_array().unwrap().iter().map(|i| NodeId(i.as_u64().unwrap())).collect();
            assert_eq!(p["rest"], json!(true));
            warp_from_rest_with_resolution(
                &mut self.doc,
                &ids,
                pins,
                p["expand"].as_f64().unwrap(),
                Method::Basic,
                p["resolution"].as_u64().unwrap() as usize,
            )
            .unwrap();
            self.last = p.clone();
        }
        fn apply(&mut self, acts: Vec<Action>) -> Vec<Action> {
            for a in &acts {
                match a {
                    Action::Begin(_) => self.base = Some(self.doc.clone()),
                    Action::Preview(_, p) => {
                        self.doc = self.base.clone().unwrap();
                        self.run(p);
                    }
                    Action::Commit => self.base = None,
                    Action::Cancel => {
                        if let Some(base) = self.base.take() {
                            self.doc = base;
                        }
                    }
                    Action::Exec(c, p) if c == "object.puppetWarp" => self.run(p),
                    Action::Notify(w) => {
                        let p = paint();
                        self.tool.notify(&cx(&self.doc, &self.sel, &p), w);
                    }
                    _ => {}
                }
            }
            acts
        }
        fn ev(&mut self, kind: PointerKind, x: f64, y: f64, mods: Mods) -> Vec<Action> {
            let p = paint();
            let acts = self.tool.pointer(&cx(&self.doc, &self.sel, &p), &PointerEvent::new(kind, x, y).with_mods(mods));
            self.apply(acts)
        }
        fn click(&mut self, x: f64, y: f64, mods: Mods) -> Vec<Action> {
            let mut a = self.ev(PointerKind::Down, x, y, mods);
            a.extend(self.ev(PointerKind::Up, x, y, mods));
            a
        }
        fn drag(&mut self, from: (f64, f64), to: (f64, f64), mods: Mods) -> Vec<Action> {
            let mut a = self.ev(PointerKind::Down, from.0, from.1, mods);
            a.extend(self.ev(PointerKind::Drag, (from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0, mods));
            a.extend(self.ev(PointerKind::Drag, to.0, to.1, mods));
            a.extend(self.ev(PointerKind::Up, to.0, to.1, mods));
            a
        }
        fn key(&mut self, k: ToolKey) -> Vec<Action> {
            let p = paint();
            let acts = self.tool.key(&cx(&self.doc, &self.sel, &p), k, Mods::default());
            self.apply(acts)
        }
        fn claims(&self, k: ToolKey) -> bool {
            let p = paint();
            self.tool.claims_key(&cx(&self.doc, &self.sel, &p), k)
        }
        fn overlays(&self) -> Vec<Overlay> {
            let p = paint();
            self.tool.overlays(&cx(&self.doc, &self.sel, &p))
        }
        fn cursor(&self, x: f64, y: f64, mods: Mods) -> Cursor {
            let p = paint();
            self.tool.cursor(&cx(&self.doc, &self.sel, &p), Point::new(x, y), mods)
        }
        fn pins(&self) -> Vec<PuppetPin> {
            self.doc.puppet.as_ref().map(|p| p.pins.clone()).unwrap_or_default()
        }
        fn bounds(&self) -> Rect {
            self.doc.node(self.sel.objects[0]).unwrap().geometric_bounds().unwrap()
        }
    }

    #[test]
    fn puppet_tool_autopins_adds_and_drags() {
        let mut r = Rig::new();
        // The automatic pins show as soon as there is art selected.
        assert_eq!(r.overlays().iter().filter(|o| matches!(o, Overlay::Anchor { .. })).count(), 3, "3 automatic pins");
        // Click inside the rect away from them: adds a pin (one command, the pins kept in the document).
        let acts = r.click(130.0, 170.0, Mods::default());
        assert!(matches!(&acts[0], Action::Exec(c, _) if c == "object.puppetWarp"), "{acts:?}");
        assert_eq!(r.pins().len(), 4, "3 auto pins + 1");
        assert_eq!(r.tool.options()["selected"], json!([3]));
        // Drag the new pin.
        assert_eq!(r.ev(PointerKind::Down, 130.0, 170.0, Mods::default()), vec![Action::Begin("Puppet Warp".into())]);
        let acts = r.ev(PointerKind::Drag, 120.0, 190.0, Mods::default());
        let Action::Preview(cmd, v) = &acts[0] else { panic!("{acts:?}") };
        assert_eq!(cmd, "object.puppetWarp");
        assert_eq!(v["moved"][3], json!([120.0, 190.0]));
        assert_eq!(v["pins"][3], json!([130.0, 170.0]));
        assert_eq!(r.ev(PointerKind::Up, 120.0, 190.0, Mods::default())[0], Action::Commit);
        // Alt-click on a pin doesn't delete it (Alt turns the art around a pin): Delete does.
        r.click(120.0, 190.0, alt());
        assert_eq!(r.pins().len(), 4);
        assert!(r.claims(ToolKey::Delete));
        r.key(ToolKey::Delete);
        assert_eq!(r.pins().len(), 3);
        assert!(!r.claims(ToolKey::Delete), "nothing selected: Delete is Clear's");
    }

    #[test]
    fn shift_click_selects_several_pins_that_move_together() {
        let mut r = Rig::new();
        // Two new pins, the second Shift-added to the selection.
        r.click(110.0, 110.0, Mods::default());
        r.click(190.0, 110.0, shift());
        let (a, b) = (r.pins().len() - 2, r.pins().len() - 1);
        assert_eq!(r.tool.selected, vec![a, b]);
        // Dragging one moves both.
        r.ev(PointerKind::Down, 110.0, 110.0, Mods::default());
        let acts = r.ev(PointerKind::Drag, 110.0, 100.0, Mods::default());
        let Action::Preview(_, v) = &acts[0] else { panic!("{acts:?}") };
        assert_eq!((v["moved"][a].clone(), v["moved"][b].clone()), (json!([110.0, 100.0]), json!([190.0, 100.0])));
        assert_eq!(v["moved"][0], v["pins"][0], "unselected pins stay");
        r.ev(PointerKind::Up, 110.0, 100.0, Mods::default());
        // Shift-click takes a pin out of the selection without dragging.
        assert!(r.ev(PointerKind::Down, 190.0, 100.0, shift()).is_empty());
        assert_eq!(r.tool.selected, vec![a]);
        // Select All Pins, then delete them all: the art stays as it is.
        let before = r.bounds();
        r.tool.set_option("selectAllPins", &json!(true));
        assert_eq!(r.tool.selected, (0..r.pins().len()).collect::<Vec<_>>());
        r.key(ToolKey::Backspace);
        assert!(r.pins().is_empty());
        assert_eq!(r.bounds(), before);
    }

    #[test]
    fn escape_cancels_a_pin_drag_or_a_turn_and_selects_the_pins_selected_before_it() {
        let mut r = Rig::new();
        r.click(110.0, 110.0, Mods::default());
        r.click(190.0, 110.0, Mods::default());
        let b = r.pins().len() - 1;
        assert_eq!(r.tool.selected, vec![b]);
        assert!(r.key(ToolKey::Escape).is_empty(), "no drag: Escape is the shortcut's");
        let (pins, art) = (r.pins(), r.doc.node(r.sel.objects[0]).cloned().unwrap());
        // A press on the unselected pin selects it and drags it; Escape puts everything back.
        for (what, press, to, mods) in [("move", (110.0, 110.0), (130.0, 140.0), Mods::default()), ("turn", (205.0, 110.0), (190.0, 125.0), alt())] {
            assert_eq!(r.ev(PointerKind::Down, press.0, press.1, mods), vec![Action::Begin("Puppet Warp".into())], "{what}");
            r.ev(PointerKind::Drag, to.0, to.1, mods);
            assert_ne!(r.doc.node(r.sel.objects[0]), Some(&art), "{what}: the drag warps the art");
            assert_eq!(r.key(ToolKey::Escape), vec![Action::Cancel, Action::Notify("pins".into())], "{what}");
            assert_eq!(r.doc.node(r.sel.objects[0]), Some(&art), "{what}: Escape puts the art back");
            assert_eq!(r.pins(), pins, "{what}: and the pins");
            assert_eq!(r.tool.selected, vec![b], "{what}: and the pins selected before the press");
            assert!(!r.tool.busy(), "{what}");
            // The rest of the drag does nothing.
            assert!(r.ev(PointerKind::Drag, to.0 + 10.0, to.1, mods).is_empty(), "{what}");
            assert!(r.ev(PointerKind::Up, to.0 + 10.0, to.1, mods).is_empty(), "{what}");
            assert_eq!(r.pins(), pins, "{what}");
        }
    }

    #[test]
    fn alt_drag_near_a_selected_pin_turns_the_art_around_it() {
        let mut r = Rig::new();
        r.click(110.0, 150.0, Mods::default());
        let i = r.pins().len() - 1;
        // Alt near (not on) the selected pin: the turn ring and cursor.
        r.ev(PointerKind::Move, 125.0, 150.0, alt());
        assert_eq!(r.cursor(125.0, 150.0, alt()), Cursor::Rotate);
        assert!(r.overlays().iter().any(|o| matches!(o, Overlay::Path { dashed: true, .. })), "dotted ring");
        assert_ne!(r.cursor(125.0, 150.0, Mods::default()), Cursor::Rotate, "only with Alt");
        // Drag a quarter turn around it.
        assert_eq!(r.ev(PointerKind::Down, 125.0, 150.0, alt()), vec![Action::Begin("Puppet Warp".into())]);
        let acts = r.ev(PointerKind::Drag, 110.0, 165.0, alt());
        let Action::Preview(cmd, v) = &acts[0] else { panic!("{acts:?}") };
        assert_eq!(cmd, "object.puppetWarp");
        assert!((v["angles"][i].as_f64().unwrap() - 90.0).abs() < 1e-6, "{v}");
        assert_eq!(v["moved"][i], v["pins"][i], "the pin stays put");
        assert_eq!(v["angles"][0], Value::Null, "other pins turn freely");
        r.ev(PointerKind::Up, 110.0, 165.0, alt());
        // The turned pin keeps its turn through the next warp.
        let q = r.pins()[0].at;
        r.drag((q.x, q.y), (q.x + 5.0, q.y), Mods::default());
        assert!((r.last["angles"][i].as_f64().unwrap() - 90.0).abs() < 1e-6, "{}", r.last);
    }

    #[test]
    fn show_mesh_is_on_by_default_and_expand_may_be_zero() {
        let mut t = PuppetWarpTool::default();
        assert_eq!((t.options()["showMesh"].clone(), t.options()["expand"].clone()), (json!(true), json!(3.0)));
        t.set_option("expand", &json!(0));
        assert_eq!(t.options()["expand"], json!(0.0));
        t.set_option("expand", &json!(f64::NAN));
        t.set_option("expand", &json!("x"));
        assert_eq!(t.options()["expand"], json!(0.0));
    }

    #[test]
    fn warps_start_from_the_rest_shape() {
        let mut r = Rig::new();
        let rest = r.doc.node(r.sel.objects[0]).cloned().unwrap();
        r.click(190.0, 190.0, Mods::default());
        // Two drags out and back: the second starts from where the first left the pin.
        r.drag((190.0, 190.0), (230.0, 230.0), Mods::default());
        assert!(r.bounds().x1 > 215.0, "{:?}", r.bounds());
        r.drag((230.0, 230.0), (190.0, 190.0), Mods::default());
        // Back where it started: the original shape, not a warp of a warp.
        let back = r.doc.node(r.sel.objects[0]).unwrap();
        let (a, b) = (rest.path_data().unwrap(), back.path_data().unwrap());
        let worst = a.subpaths[0].anchors.iter().zip(&b.subpaths[0].anchors).map(|(x, y)| x.p.distance(y.p)).fold(0.0, f64::max);
        assert!(worst < 0.01, "{worst}");
    }

    #[test]
    fn a_click_off_the_mesh_places_no_pin_and_says_so() {
        let mut r = Rig::new();
        assert_eq!(r.cursor(130.0, 170.0, Mods::default()), Cursor::PuppetPin, "on the mesh, away from the pins");
        r.click(130.0, 170.0, Mods::default());
        assert_eq!(r.cursor(400.0, 400.0, Mods::default()), Cursor::NotAllowed);
        assert!(r.click(400.0, 400.0, Mods::default()).is_empty());
        assert_eq!(r.pins().len(), 4);
        assert!(r.tool.selected.is_empty(), "the click deselects the pins");
        assert!(r.overlays().iter().any(|o| matches!(o, Overlay::Label { text, .. } if text == OFF_MESH)));
        r.ev(PointerKind::Move, 450.0, 450.0, Mods::default());
        assert!(!r.overlays().iter().any(|o| matches!(o, Overlay::Label { .. })), "gone once the pointer moves on");
        // The command refuses a pin off the mesh.
        let ids = r.sel.objects.clone();
        let off = PuppetPin { rest: Point::new(400.0, 400.0), at: Point::new(400.0, 400.0), birth: Point::new(400.0, 400.0), angle: None };
        assert!(warp_from_rest(&mut r.doc, &ids, vec![off], 3.0).unwrap_err().contains("off the artwork"));
    }

    #[test]
    fn puppet_interaction_ctrl_reset_and_alt_peek_preserve_birth_and_restore_snapshot() {
        let mut r = Rig::new();
        r.click(130.0, 170.0, Mods::default());
        let i = r.pins().len() - 1;
        r.drag((130.0, 170.0), (145.0, 185.0), Mods::default());
        let before = r.doc.clone();
        let pins = r.pins();
        let acts = r.ev(PointerKind::Down, 145.0, 185.0, alt());
        assert!(matches!(acts.first(), Some(Action::Begin(_))));
        assert_eq!(r.pins()[i].at, Point::new(130.0, 170.0));
        assert_eq!(r.pins()[i].birth, Point::new(130.0, 170.0));
        r.ev(PointerKind::Drag, 170.0, 200.0, alt());
        assert_eq!(r.pins()[i].at, Point::new(130.0, 170.0));
        r.ev(PointerKind::Up, 170.0, 200.0, Mods::default());
        assert_eq!(r.pins(), pins);
        assert!(Arc::ptr_eq(r.doc.node_arc(r.sel.objects[0]).unwrap(), before.node_arc(r.sel.objects[0]).unwrap()));
        r.ev(PointerKind::Down, 145.0, 185.0, alt());
        r.key(ToolKey::Escape);
        assert_eq!(r.pins(), pins);
        r.click(145.0, 185.0, Mods { ctrl: true, cmd: true, ..Default::default() });
        assert_eq!(r.pins()[i].at, r.pins()[i].birth);
        assert_eq!(r.pins()[i].angle, None);
    }

    #[test]
    fn puppet_interaction_birth_is_creation_position_on_already_deformed_art() {
        let mut r = Rig::new();
        r.click(130.0, 170.0, Mods::default());
        r.drag((130.0, 170.0), (145.0, 185.0), Mods::default());
        r.click(160.0, 165.0, Mods::default());
        let i = r.pins().len() - 1;
        assert_eq!(r.pins()[i].birth, Point::new(160.0, 165.0));
        assert!(r.pins()[i].rest.distance(r.pins()[i].birth) > 0.1);
        r.drag((160.0, 165.0), (170.0, 175.0), Mods::default());
        r.click(170.0, 175.0, Mods { ctrl: true, ..Default::default() });
        assert_eq!(r.pins()[i].at, Point::new(160.0, 165.0));
    }

    #[test]
    fn puppet_interaction_group_rotation_and_hover_feedback() {
        let mut r = Rig::new();
        r.click(110.0, 110.0, Mods::default());
        r.click(190.0, 110.0, shift());
        let (a, b) = (r.pins().len() - 2, r.pins().len() - 1);
        r.ev(PointerKind::Move, 110.0, 110.0, Mods::default());
        assert!(r.overlays().iter().any(|o| matches!(o, Overlay::Anchor { color: [255, 196, 80], .. })));
        // Rotate around (150,110), starting just outside the second pin's hit radius.
        r.drag((205.0, 110.0), (150.0, 165.0), alt());
        let pins = r.pins();
        assert!(pins[a].at.distance(Point::new(150.0, 70.0)) < 1e-6);
        assert!(pins[b].at.distance(Point::new(150.0, 150.0)) < 1e-6);
        for i in [a, b] {
            assert!((pins[i].angle.unwrap() - std::f64::consts::FRAC_PI_2).abs() < 0.02);
        }
        assert_eq!(pins[0].at, pins[0].birth);
    }

    #[test]
    fn puppet_interaction_resolution_changes_mesh_and_keeps_pin_data() {
        let mut r = Rig::new();
        r.click(130.0, 170.0, Mods::default());
        let before = r.pins();
        let low = PinSet::of_resolution(&r.doc, &r.sel.objects, 3.0, Method::Arap, 8).unwrap();
        let high = PinSet::of_resolution(&r.doc, &r.sel.objects, 3.0, Method::Arap, 32).unwrap();
        assert!(high.mesh.tris.len() > low.mesh.tris.len());
        assert_eq!(high.pins, before);
        let params = high.params(&high.pins, 3.0);
        r.run(&params);
        assert_eq!(r.doc.puppet.as_ref().unwrap().resolution, 32);
        assert_eq!(r.pins(), before);
        assert_eq!(r.overlays().iter().filter(|o| matches!(o, Overlay::Anchor { .. })).count(), before.len());
    }
}
