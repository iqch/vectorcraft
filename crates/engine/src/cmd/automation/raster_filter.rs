//! Exact object whitelist for raster exchange; visibility changes affect only the render copy.
use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::Value;
use vectorcraft_doc::{Document, Node, NodeId, NodeKind};

use super::super::{Result, bad};

const COMMAND: &str = "document.rasterRegion";
const MAX_NODES: usize = 100000;
const MAX_PATH: usize = 16384;
const MAX_BYTES: usize = 16 * 1024 * 1024;

struct Entry {
    id: NodeId,
    name: String,
    path: String,
    object_path: String,
}

fn part(name: &str) -> String {
    if name.is_empty() {
        return "%EMPTY".into();
    }
    let mut result = String::new();
    for (index, ch) in name.chars().enumerate() {
        if matches!(ch, '%' | '.' | '/' | '#' | '*' | '?' | '@') || ch.is_ascii_control() || index == 0 && ch == '-' {
            use std::fmt::Write as _;
            // Writing to a String cannot fail.
            let _ = write!(result, "%{:02X}", u32::from(ch));
        } else {
            result.push(ch);
        }
    }
    result
}

fn joined(parent: &str, name: &str) -> String {
    if parent.is_empty() { name.into() } else { format!("{parent}.{name}") }
}

#[derive(Default)]
struct Index {
    entries: Vec<Entry>,
    bytes: usize,
    nodes: usize,
}

impl Index {
    fn visit(&mut self, node: &Node, layer: &str, object: &str, depth: usize) -> Result<()> {
        self.nodes += 1;
        if depth > 128 || self.nodes > MAX_NODES {
            return Err(bad(COMMAND, "object filtering supports at most 100000 nodes and depth 128"));
        }
        let name = node.display_name();
        let segment = part(&name);
        let is_layer = matches!(node.kind, NodeKind::Layer { .. });
        let (layer, object) = if is_layer { (joined(layer, &segment), String::new()) } else { (layer.to_string(), joined(object, &segment)) };
        let path = format!("#{layer}/{object}");
        self.bytes += path.len();
        if path.len() > MAX_PATH || self.bytes > MAX_BYTES {
            return Err(bad(COMMAND, "qualified object paths exceed filtering size limits"));
        }
        if !is_layer {
            self.entries.push(Entry { id: node.id, name, path, object_path: object.clone() });
        }
        if let Some(children) = node.children() {
            for child in children {
                self.visit(child, &layer, &object, depth + 1)?;
            }
        }
        Ok(())
    }

    fn build(doc: &Document) -> Result<Self> {
        let mut index = Self::default();
        for layer in &doc.layers {
            index.visit(layer, "", "", 0)?;
        }
        Ok(index)
    }
}

pub(super) fn apply(doc: &mut Document, value: &Value) -> Result<()> {
    let values = value.as_array().filter(|v| v.len() <= MAX_NODES).ok_or_else(|| bad(COMMAND, "objects must be an array of at most 100000 names"))?;
    let mut bytes = 0;
    let mut qualified = BTreeSet::new();
    let mut names = BTreeSet::new();
    for value in values {
        let name = value
            .as_str()
            .filter(|name| name.len() <= MAX_PATH)
            .ok_or_else(|| bad(COMMAND, "object names must be strings of at most 16384 UTF-8 bytes"))?;
        bytes += name.len();
        if bytes > MAX_BYTES {
            return Err(bad(COMMAND, "object name list exceeds 16 MiB"));
        }
        if name.starts_with('#') {
            qualified.insert(name);
        } else {
            names.insert(name);
        }
    }
    if values.is_empty() {
        for layer in &mut doc.layers {
            Arc::make_mut(layer).visible = false;
        }
        return Ok(());
    }
    let index = Index::build(doc)?;
    let selected: BTreeSet<NodeId> = index
        .entries
        .iter()
        .filter(|entry| {
            names.contains(entry.name.as_str())
                || names.contains(entry.object_path.as_str())
                || qualified.contains(entry.path.as_str())
                || qualified.contains(format!("{}@{}", entry.path, entry.id.0).as_str())
        })
        .map(|entry| entry.id)
        .collect();
    let mut keep = selected.clone();
    for id in &selected {
        if let Some(ancestors) = doc.ancestry(*id) {
            keep.extend(ancestors);
        }
    }
    // The index checked the recursion budget before mutating the detached render tree.
    for layer in &mut doc.layers {
        flags(layer, &selected, &keep, false);
    }
    // Compound-member pruning changes index paths. Never use the old lookup cache.
    doc.drop_lookup_cache();
    Ok(())
}

fn flags(node: &mut Arc<Node>, selected: &BTreeSet<NodeId>, keep: &BTreeSet<NodeId>, mask_geometry: bool) {
    if node.children().is_none() && node.visible == keep.contains(&node.id) && (!mask_geometry || selected.contains(&node.id)) {
        return;
    }
    let node = Arc::make_mut(node);
    let clips = node.clips();
    let compound = matches!(node.kind, NodeKind::Compound { .. });
    node.visible = keep.contains(&node.id);
    if mask_geometry && !selected.contains(&node.id) {
        // Its shape still clips selected art, but an unlisted mask must not add paint.
        for item in &mut node.appearance.items {
            *item.paint_mut() = vectorcraft_color::Paint::None;
        }
        if let NodeKind::Text(text) = &mut node.kind {
            for run in &mut text.runs {
                run.style.fill = vectorcraft_color::Paint::None;
                run.style.stroke = vectorcraft_color::Paint::None;
            }
        }
    }
    if let Some(children) = node.children_mut() {
        // Compound paths paint one combined geometry, which otherwise ignores member visibility.
        // A clipping compound's geometry is a structural dependency and stays intact.
        if compound && !mask_geometry {
            children.retain(|child| keep.contains(&child.id));
        }
        for (index, child) in children.iter_mut().enumerate() {
            flags(child, selected, keep, mask_geometry || clips && index == 0);
        }
    }
}
