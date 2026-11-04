//! Copy-on-write document observations. Never serialize raster pixels or retain live borrows.
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use serde_json::{Value, json};
use vectorcraft_doc::{Document, Node};
use vectorcraft_engine::Session;

const MAX_PENDING: usize = 128;
const MAX_CHANGES: usize = 4096;

struct Watched {
    doc: Arc<Document>,
    revision: u64,
}

struct Delta {
    sequence: u64,
    uid: u64,
    revision: u64,
    before: Arc<Document>,
    after: Option<Arc<Document>>,
    origin: Vec<u64>,
}

// Lifecycle messages must survive a change-queue overflow. Keep only small metadata,
// so closing a large document does not retain its raster resources until delivery.
struct Closed {
    sequence: u64,
    uid: u64,
    origin: Vec<u64>,
}

#[derive(Default)]
pub(super) struct Observer {
    watched: BTreeMap<u64, Watched>,
    pending: VecDeque<Delta>,
    closed: VecDeque<Closed>,
    overflow: bool,
    pub origin: Vec<u64>,
    pub sequence: u64,
}

impl Observer {
    pub fn watch(&mut self, session: &Session, uid: u64) -> Result<(), String> {
        let doc = session.documents().iter().find(|d| d.uid == uid).ok_or("document is not open")?;
        // Adding a second subscription must not discard changes queued for the first.
        self.watched.entry(uid).or_insert_with(|| Watched { doc: doc.doc.clone(), revision: doc.revision });
        Ok(())
    }

    pub fn unwatch(&mut self, uid: u64) {
        self.watched.remove(&uid);
        self.pending.retain(|d| d.uid != uid);
        self.closed.retain(|d| d.uid != uid);
    }

    pub fn observe(&mut self, session: &Session) {
        let mut closed = Vec::new();
        for (&uid, old) in &mut self.watched {
            let current = session.documents().iter().find(|d| d.uid == uid);
            if current.is_some_and(|d| Arc::ptr_eq(&old.doc, &d.doc)) {
                continue;
            }
            self.sequence = self.sequence.saturating_add(1);
            if current.is_none() {
                self.closed.push_back(Closed { sequence: self.sequence, uid, origin: self.origin.clone() });
                closed.push(uid);
                continue;
            }
            if self.pending.len() >= MAX_PENDING {
                // Explicit resync notification instead of an unbounded backlog of undo snapshots.
                self.pending.clear();
                self.overflow = true;
            }
            self.pending.push_back(Delta {
                sequence: self.sequence,
                uid,
                revision: current.map_or(old.revision, |d| d.revision),
                before: old.doc.clone(),
                after: current.map(|d| d.doc.clone()),
                origin: self.origin.clone(),
            });
            if let Some(doc) = current {
                old.doc = doc.doc.clone();
                old.revision = doc.revision;
            }
        }
        for uid in closed {
            self.watched.remove(&uid);
        }
    }

    pub fn take(&mut self) -> Value {
        let mut events = Vec::new();
        if std::mem::take(&mut self.overflow) {
            events.push(json!({"type":"resync", "reason":"queueOverflow"}));
        }
        // Fairness: Python returns to the application between bounded batches.
        for _ in 0..8 {
            if self.closed.front().is_some_and(|c| self.pending.front().is_none_or(|d| c.sequence < d.sequence)) {
                if let Some(closed) = self.closed.pop_front() {
                    events.push(json!({"type":"documentClosed", "documentId":closed.uid,"origin":closed.origin,"sequence":closed.sequence}));
                }
                continue;
            }
            let Some(delta) = self.pending.pop_front() else { break };
            let (changes, total) = changes(&delta.before, delta.after.as_deref());
            if total > 0 {
                events.push(json!({"type":"objectsChanged", "documentId":delta.uid,"revision":delta.revision,"sequence":delta.sequence,
                    "origin":delta.origin, "changes":changes, "total":total,"truncated":total > MAX_CHANGES}));
            }
        }
        json!({"events":events,"pending":self.pending()})
    }

    pub fn pending(&self) -> bool {
        self.overflow || !self.pending.is_empty() || !self.closed.is_empty()
    }
}

struct Entry<'a> {
    node: &'a Arc<Node>,
    parent: Option<u64>,
    index: usize,
}

fn flatten<'a>(nodes: &'a [Arc<Node>], parent: Option<u64>, entries: &mut BTreeMap<u64, Entry<'a>>) {
    // Document nesting is input data; do not spend native call-stack space per group.
    let mut pending: Vec<_> = nodes.iter().enumerate().map(|(index, node)| (node, parent, index)).collect();
    while let Some((node, parent, index)) = pending.pop() {
        entries.insert(node.id.0, Entry { node, parent, index });
        if let Some(children) = node.children() {
            pending.extend(children.iter().enumerate().map(|(index, child)| (child, Some(node.id.0), index)));
        }
        if let Some(mask) = &node.extras().mask {
            pending.push((&mask.art, Some(node.id.0), 0));
        }
    }
}

fn state(entry: &Entry<'_>) -> Value {
    let n = entry.node;
    json!({"id":n.id.0,"name":n.display_name(),"kind":n.kind_label(),"parentId":entry.parent,
        "index":entry.index,"visible":n.visible,"locked":n.locked,"opacity":n.opacity})
}

fn fields(a: &Entry<'_>, b: &Entry<'_>) -> Vec<&'static str> {
    let mut out = Vec::new();
    if a.parent != b.parent {
        out.push("parent");
    }
    if a.index != b.index {
        out.push("order");
    }
    if Arc::ptr_eq(a.node, b.node) {
        return out;
    }
    let (a, b) = (&**a.node, &**b.node);
    if a.name != b.name {
        out.push("name");
    }
    if a.visible != b.visible {
        out.push("visible");
    }
    if a.locked != b.locked {
        out.push("locked");
    }
    if a.opacity != b.opacity {
        out.push("opacity");
    }
    if a.blend != b.blend {
        out.push("blend");
    }
    if a.isolate != b.isolate {
        out.push("isolate");
    }
    if a.knockout != b.knockout || a.knockout_shape != b.knockout_shape {
        out.push("knockout");
    }
    if a.appearance != b.appearance {
        out.push("appearance");
    }
    if a.bbox_angle != b.bbox_angle {
        out.push("rotation");
    }
    if a.extras != b.extras {
        out.push("extras");
    }
    if !a.children().into_iter().flatten().map(|n| n.id).eq(b.children().into_iter().flatten().map(|n| n.id)) {
        out.push("children");
    }
    // Comparing a container recursively would notify every ancestor of an excluded object.
    // Compare only its own kind parameters; its actual children get their own events.
    let (mut ak, mut bk) = (a.clone(), b.clone());
    if let Some(children) = ak.children_mut() {
        children.clear();
    }
    if let Some(children) = bk.children_mut() {
        children.clear();
    }
    if ak.kind != bk.kind {
        out.push("geometry");
    }
    out
}

fn changes(before: &Document, after: Option<&Document>) -> (Vec<Value>, usize) {
    let mut a = BTreeMap::new();
    let mut b = BTreeMap::new();
    flatten(&before.layers, None, &mut a);
    if let Some(doc) = after {
        flatten(&doc.layers, None, &mut b);
    }
    let resources = after.is_some_and(|d| {
        before.swatches != d.swatches
            || before.symbols != d.symbols
            || before.patterns != d.patterns
            || before.char_styles != d.char_styles
            || before.para_styles != d.para_styles
    });
    let mut out = Vec::new();
    let mut total = 0;
    for id in a.keys().chain(b.keys().filter(|id| !a.contains_key(id))) {
        let (old, new) = (a.get(id), b.get(id));
        let mut properties = match (old, new) {
            (Some(old), Some(new)) => fields(old, new),
            _ => vec![],
        };
        // Image blobs are document resources; replacing bytes can keep the node unchanged.
        let pixels = match (old, new, after) {
            (Some(old), Some(new), Some(doc)) => match (&old.node.kind, &new.node.kind) {
                (vectorcraft_doc::NodeKind::Image(a), vectorcraft_doc::NodeKind::Image(b)) => before.images.get(&a.key) != doc.images.get(&b.key),
                _ => false,
            },
            _ => false,
        };
        if pixels {
            properties.push("pixels");
        }
        if resources && new.is_some_and(|n| !n.node.is_container()) {
            properties.push("resources");
        }
        if old.is_some() && new.is_some() && properties.is_empty() {
            continue;
        }
        total += 1;
        if out.len() < MAX_CHANGES {
            out.push(json!({"id":id,"type":if old.is_none() {"created"} else if new.is_none() {"deleted"} else {"changed"},
                "fields":properties,"before":old.map(state),"after":new.map(state)}));
        }
    }
    (out, total)
}
