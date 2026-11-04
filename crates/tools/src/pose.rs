//! Pose point editor; all edits go through commands and normal preview/commit.
use crate::{Action, Cursor, Mods, Overlay, PointerEvent, PointerKind, Tool, ToolContext, ToolKey};
use serde_json::json;
use vectorcraft_doc::{
    NodeId,
    pose::{self, Pose},
};
use vectorcraft_geom::Point;

#[derive(Default)]
pub struct PoseTool {
    owner: Option<NodeId>,
    doc: u64,
    selected: Vec<(usize, usize)>,
    start: Option<Point>,
}
impl PoseTool {
    fn selected_pose<'a>(&self, cx: &'a ToolContext) -> Option<(NodeId, &'a Pose)> {
        let id = cx.selection.objects.first().and_then(|id| pose::owner(cx.doc, *id))?;
        Some((id, cx.doc.node(id)?.extras().pose.as_deref()?))
    }
    fn point_at(pose: &Pose, p: Point, tol: f64) -> Option<(usize, usize)> {
        (0..4)
            .flat_map(|part| {
                pose.joints(part).into_iter().flat_map(move |j| j.iter().enumerate().map(move |(i, j)| (part, i, (pose.frame * j.p).distance(p))))
            })
            .filter(|(part, i, d)| pose.edit_visible(*part, *i) && *d <= tol)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(part, i, _)| (part, i))
    }
    fn preview(&self, p: Point, mods: Mods) -> Vec<Action> {
        match (self.owner, self.start) {
            (Some(id), Some(start)) => {
                let mode = if mods.alt {
                    "axial"
                } else if mods.ctrl || mods.cmd {
                    "translate"
                } else {
                    "rotate"
                };
                vec![Action::Preview("pose.gesture".into(), json!({"id":id.0,"joints":self.selected,"mode":mode,"dx":p.x-start.x,"dy":p.y-start.y}))]
            }
            _ => vec![],
        }
    }
}
impl Tool for PoseTool {
    fn id(&self) -> &'static str {
        "poseEdit"
    }
    fn pointer(&mut self, cx: &ToolContext, event: &PointerEvent) -> Vec<Action> {
        match event.kind {
            PointerKind::Down => {
                if self.doc != cx.revision.0 {
                    self.selected.clear();
                    self.owner = None;
                    self.start = None;
                    self.doc = cx.revision.0;
                }
                let selected = self.selected_pose(cx).map(|(id, _)| id);
                let hit = vectorcraft_doc::hit::hit_test(cx.doc, event.pos, cx.hit_options()).and_then(|h| pose::owner(cx.doc, h.leaf));
                let candidate = selected
                    .filter(|id| {
                        cx.doc
                            .node(*id)
                            .and_then(|n| n.extras().pose.as_deref())
                            .is_some_and(|pose| Self::point_at(pose, event.pos, cx.tol(9.)).is_some())
                    })
                    .or(hit)
                    .or(selected);
                let Some(id) = candidate.filter(|id| cx.doc.is_editable(*id)) else { return vec![] };
                if self.owner != Some(id) {
                    self.selected.clear();
                    self.owner = Some(id);
                }
                let Some(pose) = cx.doc.node(id).and_then(|n| n.extras().pose.as_deref()) else { return vec![] };
                let mut actions = if selected != Some(id) { vec![Action::Exec("select.set".into(), json!({"ids":[id.0]}))] } else { vec![] };
                if let Some(point) = Self::point_at(pose, event.pos, cx.tol(9.)) {
                    if event.mods.shift {
                        if let Some(i) = self.selected.iter().position(|j| *j == point) {
                            self.selected.remove(i);
                            return actions;
                        }
                        self.selected.push(point);
                    } else if !self.selected.contains(&point) {
                        self.selected = vec![point];
                    }
                    self.start = Some(event.pos);
                    actions.push(Action::Begin("Move Pose Joints".into()));
                } else if !event.mods.shift {
                    self.selected.clear();
                }
                actions
            }
            PointerKind::Drag => self.preview(event.pos, event.mods),
            PointerKind::Up => {
                if self.start.is_some() {
                    let mut actions = self.preview(event.pos, event.mods);
                    self.start = None;
                    actions.push(Action::Commit);
                    actions
                } else {
                    vec![]
                }
            }
            _ => vec![],
        }
    }
    fn key(&mut self, cx: &ToolContext, key: ToolKey, _mods: Mods) -> Vec<Action> {
        if key == ToolKey::Escape {
            if self.start.take().is_some() {
                return vec![Action::Cancel];
            }
            self.selected.clear();
        }
        if matches!(key, ToolKey::Delete | ToolKey::Backspace)
            && !self.selected.is_empty()
            && self.start.is_none()
            && let Some((id, _)) = self.selected_pose(cx)
        {
            let joints = std::mem::take(&mut self.selected);
            return vec![Action::Exec("pose.hide".into(), json!({"id":id.0,"joints":joints}))];
        }
        vec![]
    }
    fn claims_key(&self, cx: &ToolContext, key: ToolKey) -> bool {
        matches!(key, ToolKey::Delete | ToolKey::Backspace)
            && self.start.is_none()
            && !self.selected.is_empty()
            && self.doc == cx.revision.0
            && self.selected_pose(cx).is_some_and(|(id, _)| self.owner == Some(id))
    }
    fn overlays(&self, cx: &ToolContext) -> Vec<Overlay> {
        let Some((id, pose)) = self.selected_pose(cx) else { return vec![] };
        let mut out = vec![];
        for part in 0..4 {
            if let Some(joints) = pose.joints(part) {
                for (i, joint) in joints.iter().enumerate() {
                    if pose.edit_visible(part, i) {
                        let p = pose.frame * joint.p;
                        out.push(Overlay::CurvePoint {
                            p,
                            color: [90, 170, 255],
                            filled: self.owner == Some(id) && self.doc == cx.revision.0 && self.selected.contains(&(part, i)),
                            size: 7.,
                        });
                        if self.selected.contains(&(part, i))
                            && let Some((parent_part, parent_index)) = pose.parent(part, i)
                            && let Some(parent) = pose.joints(parent_part).and_then(|j| j.get(parent_index))
                        {
                            out.push(Overlay::Line { a: pose.frame * parent.p, b: p, color: [90, 170, 255], dashed: true });
                        }
                        if part == 0 && pose.parent(part, i).is_none() {
                            out.push(Overlay::Label { p, text: "Root".into(), color: [230, 230, 230] });
                        }
                        if pose.labels {
                            out.push(Overlay::Label {
                                p,
                                text: if part == 0 { pose::BODY_NAMES.get(i).copied().unwrap_or("Joint").into() } else { format!("{part}:{i}") },
                                color: [230, 230, 230],
                            });
                        }
                    }
                }
            }
        }
        out
    }
    fn cursor(&self, cx: &ToolContext, p: Point, mods: Mods) -> Cursor {
        if let Some((_, pose)) = self.selected_pose(cx)
            && let Some(joint) = Self::point_at(pose, p, cx.tol(9.))
        {
            if !mods.ctrl && !mods.cmd && !mods.alt && pose.parent(joint.0, joint.1).is_some() { Cursor::Rotate } else { Cursor::Move }
        } else {
            Cursor::Arrow
        }
    }
    fn busy(&self) -> bool {
        self.start.is_some()
    }
    fn deactivate(&mut self, _cx: &ToolContext) -> Vec<Action> {
        self.selected.clear();
        if self.start.take().is_some() { vec![Action::Commit] } else { vec![] }
    }
}
