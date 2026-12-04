//! The local console owns its namespace and UI state. No Python runs inside an egui draw pass.
use std::cell::RefCell;

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::console_ansi;
use crate::VectorcraftApp;

const HISTORY_LIMIT: usize = 256;
const OUTPUT_LIMIT: usize = 256 * 1024;
const INPUT_LIMIT: usize = 256 * 1024;

#[derive(Default)]
struct Repl {
    open: bool,
    focus: bool,
    input: String,
    output: String,
    continuation: bool,
    history: Vec<String>,
    history_index: Option<usize>,
    draft: String,
    pending: Option<Action>,
    namespace: Option<Py<PyDict>>,
}

enum Action {
    Push(String),
    Reset,
}

thread_local! { static REPL: RefCell<Repl> = RefCell::new(Repl::default()); }

pub(super) fn new_namespace(py: Python<'_>) -> PyResult<Py<PyDict>> {
    let globals = PyDict::new(py);
    let code = std::ffi::CString::new(include_str!("repl.py")).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    py.run(&code, Some(&globals), None)?;
    Ok(globals.unbind())
}

pub(super) fn open() {
    REPL.with(|r| {
        let mut r = r.borrow_mut();
        r.open = true;
        r.focus = true;
    });
}

impl Repl {
    fn append(&mut self, text: &str) {
        self.output.push_str(text);
        if self.output.len() > OUTPUT_LIMIT {
            let mut start = self.output.len() - OUTPUT_LIMIT;
            while !self.output.is_char_boundary(start) {
                start += 1;
            }
            if let Some(end) = self.output.get(start..).and_then(|tail| tail.find('\n')) {
                start += end + 1;
            }
            drop(self.output.drain(..start));
        }
    }

    fn history_step(&mut self, up: bool) {
        if self.history.is_empty() {
            return;
        }
        if up && self.history_index.is_none() {
            self.draft = self.input.clone();
        }
        let current = self.history_index.unwrap_or(self.history.len());
        if !up && current.saturating_add(1) >= self.history.len() {
            if self.history_index.take().is_some() {
                self.input = std::mem::take(&mut self.draft);
            }
            return;
        }
        let next = if up { current.saturating_sub(1) } else { current + 1 };
        if let Some(value) = self.history.get(next) {
            self.history_index = Some(next);
            self.input = value.clone();
        }
    }

    fn submit(&mut self) {
        if self.pending.is_some() {
            return;
        }
        if self.input.len() > INPUT_LIMIT {
            self.append("Input exceeds the console size limit.\n");
            return;
        }
        let mut source = std::mem::take(&mut self.input);
        if source.trim().is_empty() {
            if !self.continuation {
                return;
            }
            // The indentation suggested by the editor is not a statement.
            source.clear();
        } else {
            if self.history.len() >= HISTORY_LIMIT {
                self.history.remove(0);
            }
            self.history.push(source.clone());
        }
        self.history_index = None;
        self.draft.clear();
        self.pending = Some(Action::Push(source));
    }
}

/// Called after startup, while the real engine session can be lent to Python.
pub(super) fn tick(app: &mut VectorcraftApp, ctx: &egui::Context) {
    let action = REPL.with(|r| r.borrow_mut().pending.take());
    let Some(action) = action else { return };
    super::refresh(app);
    let result = super::with_session(app, || {
        Python::attach(|py| -> PyResult<(String, bool)> {
            // Take the reference out of RefCell before running arbitrary Python.
            let namespace = REPL.with(|r| r.borrow().namespace.as_ref().map(|ns| ns.clone_ref(py)));
            let namespace = match namespace {
                Some(ns) => ns,
                None => {
                    let ns = new_namespace(py)?;
                    REPL.with(|r| r.borrow_mut().namespace = Some(ns.clone_ref(py)));
                    ns
                }
            };
            let globals = namespace.bind(py);
            let name = match &action {
                Action::Push(_) => "_push",
                Action::Reset => "_reset",
            };
            let function = globals.get_item(name)?.ok_or_else(|| pyo3::exceptions::PyRuntimeError::new_err("Missing console helper"))?;
            match &action {
                Action::Push(source) => function.call1((source.as_str(),))?.extract(),
                Action::Reset => {
                    function.call0()?;
                    Ok(("KeyboardInterrupt\n".into(), false))
                }
            }
        })
    });
    app.sync_views();
    super::observe_session(&app.session);
    super::refresh(app);
    REPL.with(|r| {
        let mut r = r.borrow_mut();
        match result {
            Ok((output, more)) => {
                r.append(&output);
                r.continuation = more;
                if more && let Action::Push(source) = action {
                    let tail = source.rsplit('\n').next().unwrap_or_default();
                    r.input = tail.chars().take_while(|c| *c == ' ' || *c == '\t').take(64).collect();
                    if tail.trim_end().ends_with(':') {
                        r.input.push('\t');
                    }
                }
            }
            Err(error) => {
                r.append(&format!("{error}\n"));
                r.continuation = false;
                // A failed helper must not leave the displayed prompt out of sync.
                r.namespace = None;
            }
        }
    });
    ctx.request_repaint();
}

pub(super) fn show(ctx: &egui::Context, ready: bool) {
    REPL.with(|state| {
        let mut r = state.borrow_mut();
        if !r.open {
            return;
        }
        let mut open = r.open;
        egui::Window::new("Python Console")
            .id(egui::Id::unique("vectorcraft-python-console"))
            .open(&mut open)
            .default_size([740.0, 420.0])
            .min_width(260.0)
            .min_height(200.0)
            .show(ctx, |ui| {
                draw(ui, &mut r, ready);
            });
        r.open = open;
    });
}

fn draw(ui: &mut egui::Ui, r: &mut Repl, ready: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("Python 3.14  •  Interactive Console").small().weak());
        if ui.small_button("Clear output").on_hover_text("Keep variables and command history (Ctrl+L)").clicked() {
            r.output.clear();
        }
        if ui.small_button("Copy transcript").clicked() {
            ui.ctx().copy_text(console_ansi::plain_text(&r.output));
        }
        ui.label(egui::RichText::new("Enter: run  •  Shift+Enter: newline  •  ↑/↓: history  •  Esc: cancel").small().weak());
    });
    ui.separator();
    if !ready {
        ui.label("Python is not initialized. See Window > Python Log.");
        return;
    }
    let free = ui.available_height().max(130.0);
    egui::ScrollArea::vertical()
        .id_salt("vectorcraft-repl-output")
        .auto_shrink([false, false])
        .max_height((free * 0.37).clamp(55.0, (free - 85.0).max(55.0)))
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for job in console_ansi::layout_lines(&r.output) {
                ui.add(egui::Label::new(job).selectable(true));
            }
        });
    let prompt = if r.continuation { "... " } else { ">>> " };
    let editor_height = (ui.available_height() - 5.0).max(70.0);
    let response = ui
        .horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.add_space(11.0);
                ui.label(egui::RichText::new(prompt).monospace().color(egui::Color32::from_rgb(118, 170, 255)));
            });
            let width = ui.available_width().max(80.0);
            ui.add_sized(
                [width, editor_height],
                egui::TextEdit::multiline(&mut r.input)
                    .id_salt("vectorcraft-repl-input")
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(8)
                    .desired_width(width)
                    .return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter))
                    .char_limit(INPUT_LIMIT)
                    .lock_focus(true)
                    .hint_text("vectorcraft / vc — Python code"),
            )
        })
        .inner;
    handle_input(ui, r, &response);
}

fn handle_input(ui: &egui::Ui, r: &mut Repl, response: &egui::Response) {
    if r.focus {
        response.request_focus();
        r.focus = false;
    }
    let focused = response.has_focus();
    let active = focused || response.lost_focus();
    let (submit, up, down, cancel, clear) = ui.input(|i| {
        (
            active && i.key_pressed(egui::Key::Enter) && !i.modifiers.shift && !i.modifiers.command && !i.modifiers.alt,
            focused && i.key_pressed(egui::Key::ArrowUp) && !r.input.contains('\n'),
            focused && i.key_pressed(egui::Key::ArrowDown) && !r.input.contains('\n'),
            active && i.key_pressed(egui::Key::Escape),
            focused && i.modifiers.command && i.key_pressed(egui::Key::L),
        )
    });
    if response.changed() {
        r.history_index = None;
    }
    if clear {
        r.output.clear();
    }
    if submit || cancel {
        response.request_focus();
    }
    if cancel && (r.continuation || !r.input.is_empty()) {
        r.input.clear();
        r.history_index = None;
        r.draft.clear();
        r.pending = Some(Action::Reset);
    } else if up || down {
        r.history_step(up);
    } else if submit {
        r.submit();
    }
    if r.pending.is_some() {
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_restores_draft_and_blank_continuation_terminates() {
        let mut repl = Repl { input: "first".into(), ..Default::default() };
        repl.submit();
        assert!(matches!(repl.pending.take(), Some(Action::Push(s)) if s == "first"));
        repl.input = "draft".into();
        repl.history_step(true);
        assert_eq!(repl.input, "first");
        repl.history_step(false);
        assert_eq!(repl.input, "draft");
        repl.continuation = true;
        repl.input = "\t".into();
        repl.submit();
        assert!(matches!(repl.pending.take(), Some(Action::Push(s)) if s.is_empty()));
    }

    #[test]
    fn output_limit_keeps_utf8_valid() {
        let mut repl = Repl::default();
        repl.append(&"🦋".repeat(OUTPUT_LIMIT));
        assert!(repl.output.len() <= OUTPUT_LIMIT);
        assert!(repl.output.ends_with('🦋'));
    }
}
