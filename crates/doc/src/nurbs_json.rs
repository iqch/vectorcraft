//! Host adapters for the standard Craft NURBS CurveFile; no private file schema.
use crate::nurbs_bridge::Bridge;
use crate::nurbs_debris::{Debris, DisplayMode, Phase};
use crate::{Appearance, AppearanceItem, Document, FillLayer, LiveShape, Node, NodeId, NodeKind, StrokeLayer};
use craft_nurbs::model::{Appearance as NativeAppearance, Curve, StrokeStyle};
use craft_nurbs::{CurveFile, CurveRecord, DebrisBinding, DebrisDisplay, DebrisPhase};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use vectorcraft_color::Paint;
use vectorcraft_geom::{FillRule, PathData};

pub const MAX_JSON_BYTES: usize = craft_nurbs::curve_file::MAX_JSON_BYTES;

fn native(node: &Node) -> Result<Curve, String> {
    let Some(LiveShape::Nurbs { curve, xf, color_stroke, preview }) = node.live_shape() else {
        return Err(format!("Object {} is not a native NURBS source", node.id));
    };
    if !curve.is_periodic() && preview.is_closed() {
        return Err("The curve has a legacy straight closure not represented by its native NURBS model".into());
    }
    let appearance = &node.appearance;
    if !appearance.effects.is_empty()
        || appearance.items.iter().filter(|i| i.is_fill()).count() > 1
        || appearance.items.iter().filter(|i| !i.is_fill()).count() > 1
    {
        return Err("Curve JSON supports one basic fill and stroke; appearance stacks and effects require the document format".into());
    }
    let fill = if let Some(fill) = appearance.fill() {
        if *fill != FillLayer::new(fill.paint.clone()) {
            return Err("Curve JSON cannot represent the fill's extra appearance settings".into());
        }
        fill.paint.to_nurbs()
    } else {
        Paint::None.to_nurbs()
    };
    let mut stroke = StrokeStyle::new(Paint::None.to_nurbs(), 0.0);
    if let Some(value) = appearance.stroke() {
        let mut basic = StrokeLayer::new(value.paint.clone(), value.width);
        basic.cap = value.cap;
        basic.join = value.join;
        basic.miter_limit = value.miter_limit;
        if *value != basic {
            return Err("Curve JSON cannot represent dashed, brushed or extended stroke appearance settings".into());
        }
        stroke = StrokeStyle { paint: value.paint.to_nurbs(), width: value.width, cap: value.cap, join: value.join, miter_limit: value.miter_limit };
    }
    let colored = color_stroke.as_ref().map(|v| craft_nurbs::colored::ColorStroke {
        interpolation: v.interpolation,
        width_domain: v.width_domain,
        offset_domain: v.offset_domain,
        gradient_domain: v.gradient_domain,
        width: v.width.clone(),
        offset: v.offset.clone(),
        offset_amount: v.offset_amount,
        opacity: v.opacity.clone(),
    });
    Ok(Curve { path: curve.clone(), xf: *xf, appearance: NativeAppearance { fill, stroke }, colored, opacity: node.opacity, visible: node.visible })
}

/// Collect native dependencies and attached live debris, then let the library validate/encode.
pub fn encode(doc: &Document, root: NodeId) -> Result<String, String> {
    let root_node = doc.node(root).ok_or("Select a native NURBS curve")?;
    let root_curve = native(root_node)?;
    let mut attachments: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    doc.walk(|node| {
        if let Some(debris) = node.extras().nurbs_debris.as_deref()
            && let Some(base) = debris.base
        {
            attachments.entry(base).or_default().push(node.id);
        }
    });
    let mut seen = BTreeSet::new();
    let mut pending = VecDeque::from([root]);
    while let Some(id) = pending.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > 1024 {
            return Err("Curve JSON exceeds 1024 records".into());
        }
        let node = doc.node(id).ok_or_else(|| format!("NURBS dependency {id} is missing"))?;
        if let Some(debris) = node.extras().nurbs_debris.as_deref() {
            pending.push_back(debris.base.ok_or("A debris binding has no base curve")?);
            pending.extend(debris.phases.iter().map(|p| p.source));
        } else {
            native(node)?;
            pending.extend(attachments.get(&id).into_iter().flatten().copied());
        }
    }
    let ids: BTreeMap<_, _> = seen.iter().enumerate().map(|(i, id)| (*id, craft_nurbs::NodeId(i as u64 + 1))).collect();
    let mapped = |id: NodeId| ids.get(&id).copied().ok_or_else(|| format!("Missing NURBS dependency {id}"));
    let mut file = CurveFile::new(root_curve);
    file.root = mapped(root)?;
    file.curves.clear();
    for id in seen {
        let node = doc.node(id).ok_or("NURBS source disappeared")?;
        let name = node.name.clone().unwrap_or_default();
        if let Some(debris) = node.extras().nurbs_debris.as_deref() {
            let phases = debris
                .phases
                .iter()
                .map(|p| {
                    Ok(DebrisPhase {
                        key: p.key,
                        source: mapped(p.source)?,
                        reference: p.reference.clone(),
                        bind_scale: p.bind_scale,
                        bind_offset: p.bind_offset,
                        bind_map: p.bind_map,
                        anchors: p.anchors.clone(),
                        signature: p.signature,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            file.debris.push(DebrisBinding {
                id: mapped(id)?,
                name,
                base: mapped(debris.base.ok_or("A debris binding has no base")?)?,
                phases,
                blend: debris.blend,
                scale: debris.scale,
                offset: debris.offset,
                map: debris.map,
                display: match debris.display {
                    DisplayMode::Normal => DebrisDisplay::Normal,
                    DisplayMode::Mute => DebrisDisplay::Mute,
                    DisplayMode::Outline => DebrisDisplay::Outline,
                },
            });
        } else {
            file.curves.push(CurveRecord { id: mapped(id)?, name, curve: native(node)? });
        }
    }
    file.to_json().map_err(|e| e.to_string())
}

/// Fully decode before the engine changes a document. IDs remain file-local until insertion.
pub fn decode(text: &str) -> Result<(NodeId, Vec<Node>), String> {
    let file = CurveFile::from_json(text).map_err(|e| e.to_string())?;
    let mut nodes = Vec::new();
    for record in file.curves {
        let curve = record.curve;
        let mut appearance = Appearance::default();
        appearance.items.clear();
        if !matches!(curve.appearance.fill, craft_nurbs::color::Paint::None) {
            appearance.items.push(AppearanceItem::Fill(FillLayer::new(Paint::from_nurbs(&curve.appearance.fill))));
        }
        let stroke = curve.appearance.stroke;
        if !matches!(stroke.paint, craft_nurbs::color::Paint::None) || stroke.width != 0.0 {
            let mut value = StrokeLayer::new(Paint::from_nurbs(&stroke.paint), stroke.width);
            value.cap = stroke.cap;
            value.join = stroke.join;
            value.miter_limit = stroke.miter_limit;
            appearance.items.push(AppearanceItem::Stroke(value));
        }
        let preview = PathData::from_bezpath(&curve.path.to_bezpath(0.05).map_err(|e| e.to_string())?);
        let path = preview.transformed(curve.xf);
        let holes = curve.path.has_closed_pastes();
        let color_stroke = curve.colored.map(|v| {
            Box::new(crate::nurbs_color::ColorStroke {
                interpolation: v.interpolation,
                width_domain: v.width_domain,
                offset_domain: v.offset_domain,
                gradient_domain: v.gradient_domain,
                width: v.width,
                offset: v.offset,
                offset_amount: v.offset_amount,
                opacity: v.opacity,
            })
        });
        let mut node = Node::path(NodeId(record.id.0), path, appearance);
        if let NodeKind::Path { live, rule, .. } = &mut node.kind {
            *live = Some(Box::new(LiveShape::Nurbs { curve: curve.path, xf: curve.xf, preview, color_stroke }));
            if holes {
                *rule = FillRule::EvenOdd;
            }
        }
        node.name = (!record.name.is_empty()).then_some(record.name);
        node.opacity = curve.opacity;
        node.visible = curve.visible;
        nodes.push(node);
    }
    for binding in file.debris {
        let mut node = Node::group(NodeId(binding.id.0), vec![]);
        node.name = (!binding.name.is_empty()).then_some(binding.name);
        node.extras_mut().nurbs_debris = Some(Box::new(Debris {
            base: Some(NodeId(binding.base.0)),
            phases: binding
                .phases
                .into_iter()
                .map(|p| Phase {
                    key: p.key,
                    source: NodeId(p.source.0),
                    reference: p.reference,
                    bind_scale: p.bind_scale,
                    bind_offset: p.bind_offset,
                    bind_map: p.bind_map,
                    anchors: p.anchors,
                    signature: p.signature,
                })
                .collect(),
            blend: binding.blend,
            scale: binding.scale,
            offset: binding.offset,
            map: binding.map,
            display: match binding.display {
                DebrisDisplay::Normal => DisplayMode::Normal,
                DebrisDisplay::Mute => DisplayMode::Mute,
                DebrisDisplay::Outline => DisplayMode::Outline,
            },
            error: None,
        }));
        nodes.push(node);
    }
    Ok((NodeId(file.root.0), nodes))
}
