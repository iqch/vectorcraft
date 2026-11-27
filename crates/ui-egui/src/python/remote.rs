//! Registered QWidget surfaces composited into root. Python/Qt runs only in the host tick;
//! UI passes draw cached textures and enqueue input, never enter a Qt event loop.
use std::cell::RefCell;
use std::time::{Duration, Instant};

use egui::{Event, Pos2, Rect};
use pyo3::prelude::*;
use serde_json::{Value, json};

type Snapshot = (u64, String, u32, u32, u32, u32, Vec<u8>, u64, i32, i32);

struct Surface {
    id: u64,
    title: String,
    size: egui::Vec2,
    texture: egui::TextureHandle,
    parent: u64,
    offset: egui::Vec2,
    rect: Option<Rect>,
    layer: Option<egui::LayerId>,
}

#[derive(Default)]
struct Runtime {
    surfaces: Vec<Surface>,
    commands: Vec<Value>,
    command_bytes: usize,
    focus: Option<u64>,
    capture: Option<u64>,
    buttons: u8,
    pointer: Option<Pos2>,
    hover: Option<u64>,
    sampled: Option<Instant>,
}

thread_local! { static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::default()); }

impl Runtime {
    fn push(&mut self, command: Value) {
        let bytes = command.to_string().len();
        if self.commands.len() >= 1023 || self.command_bytes.saturating_add(bytes) > 262144 {
            self.reset();
            log::warn!("Remote Qt input budget exceeded; input reset");
            return;
        }
        self.command_bytes += bytes;
        self.commands.push(command);
    }

    fn reset(&mut self) {
        self.commands.clear();
        self.commands.push(json!({"type":"reset"}));
        self.command_bytes = 32;
        self.focus = None;
        self.capture = None;
        self.buttons = 0;
        self.hover = None;
    }

    fn hit(&self, ctx: &egui::Context, point: Pos2) -> Option<u64> {
        let layer = ctx.layer_id_at(point);
        self.surfaces.iter().rev().find(|s| s.layer == layer && s.rect.is_some_and(|r| r.contains(point))).map(|s| s.id)
    }

    fn root(&self, mut id: u64) -> u64 {
        for _ in 0..16 {
            let Some(parent) = self.surfaces.iter().find(|s| s.id == id).map(|s| s.parent).filter(|p| *p != 0) else { break };
            id = parent;
        }
        id
    }

    fn pointer_event(&mut self, id: u64, pos: Pos2, mut command: Value) {
        let Some(surface) = self.surfaces.iter().find(|s| s.id == id) else { return };
        let Some(rect) = surface.rect.filter(|r| r.width() > 0.0 && r.height() > 0.0) else { return };
        command["window"] = json!(id);
        command["x"] = json!((pos.x - rect.left()) * surface.size.x / rect.width());
        command["y"] = json!((pos.y - rect.top()) * surface.size.y / rect.height());
        self.push(command);
    }
}

pub(crate) fn reset() {
    RUNTIME.with(|r| {
        if let Ok(mut r) = r.try_borrow_mut() {
            r.reset();
        }
    });
}

/// Must run once before root shortcuts/canvas input. Only content hits are consumed;
/// egui continues to own the frame/titlebar, close button and resize handles.
pub(crate) fn route(ctx: &egui::Context, double_click: bool) {
    RUNTIME.with(|cell| {
        let Ok(mut r) = cell.try_borrow_mut() else { return };
        let modifiers = ctx.input(|i| i.modifiers);
        let mods = json!({"shift":modifiers.shift,"ctrl":modifiers.ctrl,"alt":modifiers.alt,"meta":modifiers.mac_cmd});
        let events = ctx.input(|input| input.events.clone());
        let mut click_count = 0;
        let events = events
            .into_iter()
            .filter(|event| {
                match event {
                    Event::PointerMoved(pos) => {
                        r.pointer = Some(*pos);
                        let target = r.capture.or_else(|| r.hit(ctx, *pos));
                        if target.is_none() && r.hover.take().is_some() {
                            r.push(json!({"type":"leave"}));
                        }
                        r.hover = target;
                        if let Some(id) = target {
                            r.pointer_event(id, *pos, json!({"type":"move","modifiers":mods}));
                            return false;
                        }
                    }
                    Event::PointerButton { pos, button, pressed, .. } => {
                        if double_click && *pressed {
                            click_count += 1;
                        }
                        r.pointer = Some(*pos);
                        let target = r.capture.or_else(|| r.hit(ctx, *pos));
                        let focus = target.map(|id| r.root(id));
                        if *pressed && r.focus != focus {
                            r.push(json!({"type":"reset"}));
                            r.focus = focus;
                        }
                        if let Some(id) = target {
                            let bit = match button {
                                egui::PointerButton::Primary => 1,
                                egui::PointerButton::Secondary => 2,
                                egui::PointerButton::Middle => 4,
                                egui::PointerButton::Extra1 => 8,
                                egui::PointerButton::Extra2 => 16,
                            };
                            if *pressed {
                                r.capture = Some(id);
                                r.buttons |= bit;
                            } else {
                                r.buttons &= !bit;
                            }
                            r.pointer_event(
                                id,
                                *pos,
                                json!({"type":"button","button":format!("{button:?}"),"pressed":pressed,"modifiers":mods,"clickCount":click_count}),
                            );
                            if r.buttons == 0 {
                                r.capture = None;
                            }
                            return false;
                        }
                    }
                    Event::MouseWheel { unit, delta, .. } => {
                        if let Some(pos) = r.pointer
                            && let Some(id) = r.hit(ctx, pos)
                        {
                            r.pointer_event(id, pos, json!({"type":"wheel","unit":format!("{unit:?}"),"dx":delta.x,"dy":delta.y,"modifiers":mods}));
                            return false;
                        }
                    }
                    Event::WindowFocused(false) => r.reset(),
                    Event::PointerGone => {
                        r.pointer = None;
                        r.hover = None;
                        r.push(json!({"type":"leave"}));
                    }
                    Event::Key { key, pressed, repeat, .. } => {
                        if let Some(id) = r.focus {
                            r.push(json!({"type":"key","window":id,"key":format!("{key:?}"),"pressed":pressed,"repeat":repeat,"modifiers":mods}));
                            return false;
                        }
                    }
                    Event::Text(text) => {
                        if let Some(id) = r.focus {
                            r.push(json!({"type":"text","window":id,"text":text,"modifiers":mods}));
                            return false;
                        }
                    }
                    Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                        if let Some(id) = r.focus {
                            r.push(json!({"type":"ime","window":id,"preedit":text}));
                            return false;
                        }
                    }
                    Event::Ime(egui::ImeEvent::Commit(text)) => {
                        if let Some(id) = r.focus {
                            r.push(json!({"type":"ime","window":id,"commit":text}));
                            return false;
                        }
                    }
                    _ => {}
                }
                true
            })
            .collect();
        ctx.input_mut(|input| {
            input.events = events;
            if r.focus.is_some() {
                input.keys_down.clear();
                input.modifiers = egui::Modifiers::NONE;
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_focused_keys_and_text_do_not_reach_root_shortcuts() {
        let ctx = egui::Context::default();
        RUNTIME.with(|r| *r.borrow_mut() = Runtime { focus: Some(7), ..Default::default() });
        ctx.input_mut(|i| {
            i.events = vec![
                Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::CTRL },
                Event::Text("test".into()),
            ];
            i.keys_down.insert(egui::Key::A);
            i.modifiers = egui::Modifiers::CTRL;
        });
        route(&ctx, false);
        assert!(ctx.input(|i| i.events.is_empty() && i.keys_down.is_empty() && i.modifiers == egui::Modifiers::NONE));
        RUNTIME.with(|r| {
            let r = r.borrow();
            assert_eq!(r.commands.len(), 2);
            assert_eq!(r.commands[0]["window"], 7);
            assert_eq!(r.commands[0]["modifiers"]["ctrl"], true);
            assert_eq!(r.commands[1]["text"], "test");
        });
        RUNTIME.with(|r| *r.borrow_mut() = Runtime::default());
    }

    #[test]
    fn overload_replaces_backlog_with_release_and_drops_focus() {
        let mut r = Runtime { focus: Some(1), capture: Some(1), buttons: 1, ..Default::default() };
        r.push(json!({"type":"text","text":"x".repeat(262145)}));
        assert_eq!(r.commands, vec![json!({"type":"reset"})]);
        assert_eq!(r.focus, None);
        assert_eq!(r.capture, None);
        assert_eq!(r.buttons, 0);
    }
}

/// Called inside Python's existing with_session scope, after its regular Qt pump.
pub(super) fn tick(ctx: &egui::Context) {
    let work = RUNTIME.with(|cell| {
        let mut r = cell.try_borrow_mut().ok()?;
        let capture = r.sampled.is_none_or(|t| t.elapsed() >= Duration::from_millis(67)) || r.commands.iter().any(|c| c["type"] == "resize");
        if !capture && r.commands.is_empty() {
            return None;
        }
        if capture {
            r.sampled = Some(Instant::now());
        }
        r.command_bytes = 0;
        Some((std::mem::take(&mut r.commands), capture))
    });
    let Some((commands, capture)) = work else { return };
    Python::attach(|py| {
        let result = py.import("vectorcraft").and_then(|m| m.call_method1("_remote_qt_step", (json!(commands).to_string(), capture)));
        let snapshots: Vec<Snapshot> = match result {
            Ok(value) if value.is_none() => return,
            Ok(value) => match value.extract() {
                Ok(v) => v,
                Err(e) => {
                    super::error(py, e);
                    return;
                }
            },
            Err(e) => {
                super::error(py, e);
                return;
            }
        };
        RUNTIME.with(|cell| {
            let Ok(mut r) = cell.try_borrow_mut() else { return };
            let mut valid = Vec::new();
            let mut budget = 64usize * 1024 * 1024;
            for (id, title, w, h, pw, ph, bytes, parent, x, y) in snapshots.into_iter().take(16) {
                let expected = (pw as usize).checked_mul(ph as usize).and_then(|n| n.checked_mul(4));
                if w == 0 || h == 0 || w > 4096 || h > 4096 || pw == 0 || ph == 0 || expected != Some(bytes.len()) || bytes.len() > budget {
                    continue;
                }
                budget -= bytes.len();
                let image = egui::ColorImage::from_rgba_unmultiplied([pw as usize, ph as usize], &bytes);
                if let Some(surface) = r.surfaces.iter_mut().find(|s| s.id == id) {
                    surface.texture.set(image, egui::TextureOptions::LINEAR);
                    surface.title = title;
                    surface.size = egui::vec2(w as f32, h as f32);
                    surface.offset = egui::vec2(x as f32, y as f32);
                } else {
                    let texture = ctx.load_texture(format!("remote-qt-{id}"), image, egui::TextureOptions::LINEAR);
                    r.surfaces.push(Surface {
                        id,
                        title,
                        size: egui::vec2(w as f32, h as f32),
                        texture,
                        parent,
                        offset: egui::vec2(x as f32, y as f32),
                        rect: None,
                        layer: None,
                    });
                }
                valid.push(id);
            }
            r.surfaces.retain(|s| valid.contains(&s.id));
            if r.focus.is_some_and(|id| !valid.contains(&id)) || r.capture.is_some_and(|id| !valid.contains(&id)) {
                r.reset();
            }
        });
        ctx.request_repaint();
    });
}

pub(crate) fn show(ctx: &egui::Context) {
    RUNTIME.with(|cell| {
        let Ok(mut r) = cell.try_borrow_mut() else { return };
        let mut actions = Vec::new();
        // Roots first so popups can map Qt coordinates to the displayed parent content.
        r.surfaces.sort_by_key(|s| s.parent != 0);
        let mut parents = Vec::new();
        for surface in &mut r.surfaces {
            let id = egui::Id::unique(("remote-qt", surface.id));
            let mut open = true;
            if surface.parent == 0 {
                egui::Window::new(&surface.title).id(id).open(&mut open).default_size(surface.size).resizable(true).show(ctx, |ui| {
                    let size = ui.available_size().max(egui::vec2(64.0, 40.0)).min(egui::vec2(4096.0, 4096.0));
                    let response =
                        ui.add(egui::Image::new((surface.texture.id(), surface.size)).fit_to_exact_size(size).sense(egui::Sense::click_and_drag()));
                    surface.rect = Some(response.rect);
                    surface.layer = Some(response.layer_id);
                    if response.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::Default);
                    }
                    parents.push((surface.id, response.rect, surface.size));
                    if (size - surface.size).length_sq() > 4.0 {
                        actions.push(json!({"type":"resize","window":surface.id,"width":size.x.round(),"height":size.y.round()}));
                    }
                });
                if !open {
                    actions.push(json!({"type":"close","window":surface.id}));
                }
            } else if let Some((_, rect, logical)) = parents.iter().find(|(id, _, _)| *id == surface.parent) {
                let scale = rect.size() / *logical;
                let pos = rect.min + surface.offset * scale;
                egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
                    let response = ui.add(
                        egui::Image::new((surface.texture.id(), surface.size))
                            .fit_to_exact_size(surface.size * scale)
                            .sense(egui::Sense::click_and_drag()),
                    );
                    surface.rect = Some(response.rect);
                    surface.layer = Some(response.layer_id);
                    if response.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::Default);
                    }
                    parents.push((surface.id, response.rect, surface.size));
                });
            }
        }
        for action in actions {
            r.push(action);
        }
    });
}
