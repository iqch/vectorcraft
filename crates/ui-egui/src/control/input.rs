//! Stateful, bounded input for an interactive controller. Legacy gesture automation is separate.
use std::collections::VecDeque;

use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use serde_json::{Value, json};

use super::{MAX_SYNTHETIC_EVENTS, err, key_from, ok};
use crate::VectorcraftApp;

const MAX_ITEMS: usize = 256;
const MAX_FRAME_EVENTS: usize = 256;
const MAX_TEXT_BYTES: usize = 65536;
const MAX_QUEUE_TEXT_BYTES: usize = 262144;

#[derive(Clone, Default)]
struct Held {
    active: bool,
    modifiers: Modifiers,
    keys: Vec<(Key, Option<Key>)>,
    buttons: Vec<PointerButton>,
    position: Option<Pos2>,
    composing: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Motion,
    Keyboard,
    Barrier,
}

struct Packet {
    events: Vec<Event>,
    double_click: bool,
    text_bytes: usize,
    after: Held,
    class: Class,
}

#[derive(Default)]
pub(crate) struct Input {
    pending: VecDeque<Packet>,
    count: usize,
    text_bytes: usize,
    planned: Held,
    applied: Held,
    pub(crate) double_click: bool,
    previous_click_delay: Option<f64>,
}

impl Input {
    pub(crate) fn click_delay(&self, ctx: &egui::Context) -> f64 {
        self.previous_click_delay.unwrap_or_else(|| ctx.options(|o| o.input_options.max_double_click_delay))
    }

    pub(crate) fn set_click_delay(&mut self, ctx: &egui::Context, delay: f64) {
        if let Some(previous) = &mut self.previous_click_delay {
            *previous = delay;
        } else {
            ctx.options_mut(|o| o.input_options.max_double_click_delay = delay);
        }
    }

    pub(crate) fn isolate_double_click(&mut self, ctx: &egui::Context) {
        // Both injected clicks share a timestamp. Ignore click history from
        // earlier passes so egui cannot reinterpret the pair as a triple click.
        self.previous_click_delay = Some(ctx.options_mut(|o| std::mem::replace(&mut o.input_options.max_double_click_delay, f64::EPSILON)));
    }

    pub(crate) fn restore_click_delay(&mut self, ctx: &egui::Context) {
        if let Some(delay) = self.previous_click_delay.take() {
            ctx.options_mut(|o| o.input_options.max_double_click_delay = delay);
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.planned.active || self.applied.active || !self.pending.is_empty()
    }

    pub(crate) fn pending(&self) -> bool {
        !self.pending.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn holds_buttons(&self) -> bool {
        !self.applied.buttons.is_empty()
    }

    pub(crate) fn modifiers(&self) -> Modifiers {
        self.applied.modifiers
    }

    pub(crate) fn inspect(&self) -> Value {
        json!({"version":1, "window":"root", "active": self.active(), "queuedEvents": self.count,
            "limits":{"batchItems":MAX_ITEMS,"queuedEvents":MAX_SYNTHETIC_EVENTS,"frameEvents":MAX_FRAME_EVENTS,
                "textBytes":MAX_TEXT_BYTES,"queuedTextBytes":MAX_QUEUE_TEXT_BYTES},
            "heldKeys": self.applied.keys.iter().map(|(k, _)| format!("{k:?}")).collect::<Vec<_>>(),
            "heldButtons": self.applied.buttons.iter().map(|b| format!("{b:?}")).collect::<Vec<_>>()})
    }

    fn enqueue(&mut self, method: &str, params: &Value) -> Result<usize, String> {
        let items: Vec<(&str, &Value)> = if method == "ui.input.batch" {
            let events = params.get("events").and_then(Value::as_array).ok_or("`events` must be an array")?;
            if events.is_empty() || events.len() > MAX_ITEMS {
                return Err(format!("Give 1..{MAX_ITEMS} input events"));
            }
            events
                .iter()
                .map(|v| Ok((v.get("type").and_then(Value::as_str).ok_or("Each event needs a string `type`")?, v)))
                .collect::<Result<_, String>>()?
        } else {
            vec![(method, params)]
        };
        let mut held = self.planned.clone();
        let mut packets = Vec::new();
        let mut count = 0;
        let mut text_bytes = 0;
        for (method, item) in items {
            let packet = parse(method, item, &mut held)?;
            count += packet.events.len();
            text_bytes += packet.text_bytes;
            if count > MAX_SYNTHETIC_EVENTS.saturating_sub(self.count) {
                return Err(format!("Input queue limit ({MAX_SYNTHETIC_EVENTS} events); retry after input drains"));
            }
            if text_bytes > MAX_QUEUE_TEXT_BYTES.saturating_sub(self.text_bytes) {
                return Err(format!("Input text queue exceeds {MAX_QUEUE_TEXT_BYTES} UTF-8 bytes"));
            }
            packets.push(packet);
        }
        self.pending.try_reserve(packets.len()).map_err(|e| e.to_string())?;
        self.pending.extend(packets);
        self.count += count;
        self.text_bytes += text_bytes;
        self.planned = held;
        Ok(count)
    }

    /// Urgent reset drops unsent work and releases only input already handed to egui.
    pub(crate) fn reset(&mut self) {
        self.double_click = false;
        #[cfg(all(feature = "python", not(target_arch = "wasm32")))]
        crate::python::remote::reset();
        let mut held = self.applied.clone();
        let events = release(&mut held);
        self.pending.clear();
        self.count = events.len();
        self.text_bytes = 0;
        self.planned = held.clone();
        self.pending.push_back(Packet { events, double_click: false, text_bytes: 0, after: held, class: Class::Barrier });
    }

    /// Keep gesture edges in separate settled passes, but drain motion/key bursts together.
    /// Motion samples are retained for drawing tools; no curve points are coalesced away.
    pub(crate) fn take_frame(&mut self) -> Vec<Event> {
        self.double_click = false;
        let Some(first) = self.pending.front() else { return Vec::new() };
        let class = first.class;
        let mut events = Vec::new();
        while let Some(next) = self.pending.front() {
            if !events.is_empty() && (class == Class::Barrier || next.class != class || events.len() + next.events.len() > MAX_FRAME_EVENTS) {
                break;
            }
            let Some(packet) = self.pending.pop_front() else { break };
            self.count = self.count.saturating_sub(packet.events.len());
            self.text_bytes = self.text_bytes.saturating_sub(packet.text_bytes);
            events.extend(packet.events);
            self.double_click = packet.double_click;
            self.applied = packet.after;
        }
        events
    }
}

pub(crate) fn is_stateful(method: &str, params: &Value) -> bool {
    matches!(
        method,
        "ui.input.inspect"
            | "ui.input.reset"
            | "ui.mouse.move"
            | "ui.mouse.button"
            | "ui.mouse.doubleClick"
            | "ui.key.event"
            | "ui.modifiers.set"
            | "ui.pointer.leave"
            | "ui.input.batch"
            | "ui.ime.event"
            | "ui.input.focus"
    ) || matches!(method, "ui.text" | "ui.wheel") && (params.get("window").is_some() || params.get("surfaceRevision").is_some())
}
pub(crate) fn handle(app: &mut VectorcraftApp, ctx: &egui::Context, method: &str, params: &Value) -> craft::automation::Reply {
    if let Err(e) = root(params) {
        return err(e);
    }
    if method == "ui.input.inspect" {
        return ok(app.remote_input.inspect());
    }
    if !craft::ui::runtime::windows::WindowHost::of(ctx).injected_idle() && !app.is_remote_session() {
        return err("Legacy synthetic input is still pending; retry after it drains");
    }
    let result = if method == "ui.input.reset" {
        app.remote_input.reset();
        Ok(app.remote_input.count)
    } else {
        app.remote_input.enqueue(method, params)
    };
    match result {
        Ok(accepted) => {
            ctx.request_repaint();
            ok(json!({"acceptedEvents": accepted, "queuedEvents": app.remote_input.count, "applied": false}))
        }
        Err(e) => err(e),
    }
}

fn root(p: &Value) -> Result<(), String> {
    if !p.is_object() {
        return Err("Input params must be an object".into());
    }
    if p.get("window").is_some_and(|v| v.as_str() != Some("root")) {
        return Err("Only window `root` is supported; native Qt and floating windows need a host adapter".into());
    }
    Ok(())
}

fn boolean(p: &Value, key: &str, default: bool) -> Result<bool, String> {
    p.get(key).map_or(Ok(default), |v| v.as_bool().ok_or_else(|| format!("`{key}` must be boolean")))
}

fn required_bool(p: &Value, key: &str) -> Result<bool, String> {
    p.get(key).and_then(Value::as_bool).ok_or_else(|| format!("`{key}` must be boolean"))
}

fn number(p: &Value, key: &str) -> Result<f32, String> {
    let value = p.get(key).and_then(Value::as_f64).ok_or_else(|| format!("`{key}` must be a finite number"))?;
    if !value.is_finite() || value.abs() > 10_000_000.0 {
        return Err(format!("`{key}` must be finite and within +/-10000000"));
    }
    Ok(value as f32)
}

fn text(p: &Value) -> Result<String, String> {
    let text = p.get("text").and_then(Value::as_str).ok_or("`text` must be a string")?;
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!("Text exceeds {MAX_TEXT_BYTES} UTF-8 bytes"));
    }
    Ok(text.into())
}

fn read_modifiers(p: &Value, held: Modifiers) -> Result<Modifiers, String> {
    let Some(m) = p.get("modifiers") else { return Ok(held) };
    if !m.is_object() {
        return Err("`modifiers` must be an object".into());
    }
    let ctrl = boolean(m, "ctrl", false)?;
    let meta = boolean(m, "meta", false)?;
    Ok(Modifiers {
        alt: boolean(m, "alt", false)?,
        shift: boolean(m, "shift", false)?,
        ctrl,
        mac_cmd: meta && cfg!(target_os = "macos"),
        command: if cfg!(target_os = "macos") { meta } else { ctrl },
    })
}

fn input_key(name: &str) -> Option<Key> {
    // KeyboardEvent.key names, plus the common physical KeyboardEvent.code forms.
    let name = name.strip_prefix("Key").filter(|n| n.len() == 1).or_else(|| name.strip_prefix("Digit").filter(|n| n.len() == 1)).unwrap_or(name);
    key_from(name)
}

fn release(held: &mut Held) -> Vec<Event> {
    let mut events = Vec::new();
    for (key, physical_key) in held.keys.drain(..) {
        events.push(Event::Key { key, physical_key, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    }
    if let Some(pos) = held.position {
        for button in held.buttons.drain(..) {
            events.push(Event::PointerButton { pos, button, pressed: false, modifiers: Modifiers::NONE });
        }
    }
    if held.composing {
        events.push(Event::Ime(egui::ImeEvent::Preedit { text: String::new(), active_range_chars: None }));
    }
    events.extend([Event::ModifiersChanged(Modifiers::NONE), Event::PointerGone]);
    *held = Held::default();
    events
}

fn parse(method: &str, p: &Value, held: &mut Held) -> Result<Packet, String> {
    root(p)?;
    let mut events = Vec::new();
    let mut class = Class::Barrier;
    let mut double_click = false;
    if !held.active && !matches!(method, "reset" | "ui.input.reset" | "focus" | "ui.input.focus") {
        events.push(Event::WindowFocused(true));
    }
    held.active = true;
    let modifiers = read_modifiers(p, held.modifiers)?;
    if modifiers != held.modifiers {
        events.push(Event::ModifiersChanged(modifiers));
        held.modifiers = modifiers;
    }
    let companion = !events.is_empty();
    match method {
        "mouse.move" | "ui.mouse.move" => {
            let pos = Pos2::new(number(p, "x")?, number(p, "y")?);
            events.push(Event::PointerMoved(pos));
            held.position = Some(pos);
            class = Class::Motion;
        }
        "mouse.button" | "ui.mouse.button" => parse_button(p, held, &mut events, modifiers)?,
        "mouse.doubleClick" | "ui.mouse.doubleClick" => {
            if !held.buttons.is_empty() {
                return Err("Release held mouse buttons before a double click".into());
            }
            let pos = Pos2::new(number(p, "x")?, number(p, "y")?);
            held.position = Some(pos);
            events.push(Event::PointerMoved(pos));
            // egui measures both clicks at the same input-pass timestamp.
            events.extend([true, false, true, false].map(|pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }));
            double_click = true;
        }
        "key" | "ui.key.event" => class = parse_key(p, held, &mut events, modifiers)?,
        "modifiers" | "ui.modifiers.set" => {
            if p.get("modifiers").is_none() {
                return Err("`modifiers` is required".into());
            }
            events.push(Event::ModifiersChanged(modifiers));
        }
        "pointer.leave" | "ui.pointer.leave" => events.push(Event::PointerGone),
        "text" | "ui.text" => {
            events.push(Event::Text(text(p)?));
            class = Class::Keyboard;
        }
        "wheel" | "ui.wheel" => parse_wheel(p, held, &mut events, modifiers)?,
        "focus" | "ui.input.focus" => {
            let focused = required_bool(p, "focused")?;
            if !focused {
                events.extend(release(held));
            }
            events.push(Event::WindowFocused(focused));
        }
        "reset" | "ui.input.reset" => events.extend(release(held)),
        "ime" | "ui.ime.event" => parse_ime(p, held, &mut events)?,
        _ => return Err(format!("Unsupported atomic input type: {method}")),
    }
    let text_bytes = events
        .iter()
        .map(|e| match e {
            Event::Text(text) | Event::Ime(egui::ImeEvent::Commit(text)) | Event::Ime(egui::ImeEvent::Preedit { text, .. }) => text.len(),
            _ => 0,
        })
        .sum();
    Ok(Packet { events, double_click, text_bytes, after: held.clone(), class: if companion { Class::Barrier } else { class } })
}

fn parse_button(p: &Value, held: &mut Held, events: &mut Vec<Event>, modifiers: Modifiers) -> Result<(), String> {
    let button = match p.get("button").and_then(Value::as_str).ok_or("`button` is required")? {
        "left" => PointerButton::Primary,
        "right" => PointerButton::Secondary,
        "middle" => PointerButton::Middle,
        "back" => PointerButton::Extra1,
        "forward" => PointerButton::Extra2,
        _ => return Err("Unknown mouse button".into()),
    };
    let pressed = required_bool(p, "pressed")?;
    let pos = if p.get("x").is_some() || p.get("y").is_some() {
        Pos2::new(number(p, "x")?, number(p, "y")?)
    } else {
        held.position.ok_or("Send a mouse position before a button event")?
    };
    if pressed && !held.buttons.contains(&button) {
        held.buttons.push(button);
    } else if !pressed {
        held.buttons.retain(|b| *b != button);
    } else {
        return Err("Mouse button is already pressed".into());
    }
    held.position = Some(pos);
    events.extend([Event::PointerMoved(pos), Event::PointerButton { pos, button, pressed, modifiers }]);
    Ok(())
}

fn parse_key(p: &Value, held: &mut Held, events: &mut Vec<Event>, modifiers: Modifiers) -> Result<Class, String> {
    let mut class = Class::Barrier;
    let name = p.get("key").and_then(Value::as_str).ok_or("`key` is required")?;
    if name.len() > 128 || p.get("code").and_then(Value::as_str).is_some_and(|code| code.len() > 128) {
        return Err("Key names/codes must be at most 128 UTF-8 bytes".into());
    }
    let pressed = required_bool(p, "pressed")?;
    let repeat = boolean(p, "repeat", false)?;
    if repeat && !pressed {
        return Err("Only a key press can repeat".into());
    }
    if matches!(name, "Shift" | "Control" | "Alt" | "Meta") {
        let mut m = modifiers;
        if p.get("modifiers").is_none() {
            match name {
                "Shift" => m.shift = pressed,
                "Control" => m.ctrl = pressed,
                "Alt" => m.alt = pressed,
                _ => m.mac_cmd = pressed && cfg!(target_os = "macos"),
            }
        }
        m.command = if cfg!(target_os = "macos") { m.mac_cmd } else { m.ctrl };
        held.modifiers = m;
        events.push(Event::ModifiersChanged(m));
    } else {
        let physical_key = p.get("code").map(|v| v.as_str().and_then(input_key).ok_or("Unsupported physical key code")).transpose()?;
        let reported = input_key(name).or(physical_key).ok_or_else(|| format!("Unsupported key: {name}"))?;
        let existing = held.keys.iter().position(|(k, code)| physical_key.map_or(*k == reported, |physical| *code == Some(physical)));
        // Releasing Shift can change KeyboardEvent.key before this physical key's keyup.
        let key = existing.and_then(|i| held.keys.get(i)).map_or(reported, |(key, _)| *key);
        if pressed {
            if repeat && existing.is_none() {
                return Err("A repeating key must already be pressed".into());
            }
            if existing.is_none() {
                held.keys.push((key, physical_key));
            } else if !repeat {
                return Err("Key is already pressed; set repeat=true for autorepeat".into());
            }
        } else {
            held.keys.retain(|(k, _)| *k != key);
        }
        events.push(Event::Key { key, physical_key, pressed, repeat, modifiers });
        class = Class::Keyboard;
    }
    Ok(class)
}

fn parse_wheel(p: &Value, held: &mut Held, events: &mut Vec<Event>, modifiers: Modifiers) -> Result<(), String> {
    let pos = Pos2::new(number(p, "x")?, number(p, "y")?);
    let unit = match p.get("unit").and_then(Value::as_str).unwrap_or("point") {
        "point" => egui::MouseWheelUnit::Point,
        "line" => egui::MouseWheelUnit::Line,
        "page" => egui::MouseWheelUnit::Page,
        _ => return Err("Wheel unit must be point, line or page".into()),
    };
    events.extend([
        Event::PointerMoved(pos),
        Event::MouseWheel {
            unit,
            delta: egui::vec2(number(p, "dx")?, number(p, "dy")?),
            phase: egui::TouchPhase::Move,
            modifiers,
            source: egui::MouseWheelSource::Unknown,
        },
    ]);
    held.position = Some(pos);
    Ok(())
}

fn parse_ime(p: &Value, held: &mut Held, events: &mut Vec<Event>) -> Result<(), String> {
    let kind = p.get("kind").and_then(Value::as_str).ok_or("IME `kind` is required")?;
    let event = match kind {
        "preedit" => {
            let text = text(p)?;
            held.composing = !text.is_empty();
            egui::ImeEvent::Preedit { text, active_range_chars: None }
        }
        "commit" => {
            held.composing = false;
            egui::ImeEvent::Commit(text(p)?)
        }
        "cancel" => {
            held.composing = false;
            egui::ImeEvent::Preedit { text: String::new(), active_range_chars: None }
        }
        _ => return Err("IME kind must be preedit, commit or cancel".into()),
    };
    events.push(Event::Ime(event));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> VectorcraftApp {
        VectorcraftApp::new(vectorcraft_engine::Session::new(), Default::default())
    }

    fn request(app: &mut VectorcraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
        let (request, _) = craft::automation::ControlRequest::new(method, params);
        match super::super::handle(app, ctx, &request) {
            craft::automation::Reply::Done(v) => v,
            craft::automation::Reply::AfterInput => json!({"ok":true}),
            _ => panic!("Unexpected capture request"),
        }
    }

    fn frame(app: &mut VectorcraftApp, ctx: &egui::Context) -> egui::RawInput {
        let mut raw = egui::RawInput::default();
        app.raw_input(ctx, &mut raw);
        let mut output = ctx.run_ui(raw.clone(), |_| {});
        output.textures_delta.clear();
        raw
    }

    #[test]
    fn burst_moves_preserve_samples_without_one_frame_per_sample() {
        let mut input = Input::default();
        input.enqueue("ui.mouse.button", &json!({"button":"left","pressed":true,"x":10,"y":20})).unwrap();
        for x in 11..211 {
            input.enqueue("ui.mouse.move", &json!({"x":x,"y":20})).unwrap();
        }
        input.enqueue("ui.mouse.button", &json!({"button":"left","pressed":false})).unwrap();
        let down = input.take_frame();
        assert!(down.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })));
        let moves = input.take_frame();
        assert_eq!(moves.iter().filter(|e| matches!(e, Event::PointerMoved(_))).count(), 200);
        assert!(input.holds_buttons());
        let up = input.take_frame();
        assert!(up.iter().any(|e| matches!(e, Event::PointerButton { pressed: false, .. })));
        assert!(!input.pending() && !input.holds_buttons());
    }

    #[test]
    fn rejected_batch_never_changes_queue_or_held_state() {
        let mut input = Input::default();
        let invalid = json!({"events":[
            {"type":"key","key":"A","pressed":true},
            {"type":"mouse.move","x":1e100,"y":2}
        ]});
        assert!(input.enqueue("ui.input.batch", &invalid).is_err());
        assert!(!input.active() && input.count == 0 && input.planned.keys.is_empty());
        for bad in [Value::Null, json!([]), json!({"events":[]}), json!({"events":[{"type":"unknown"}]})] {
            assert!(input.enqueue("ui.input.batch", &bad).is_err());
            assert!(!input.active());
        }
        assert!(input.enqueue("ui.mouse.move", &json!({"window":"qt","x":1,"y":2})).is_err());
    }

    #[test]
    fn malformed_atomic_method_sweep_preserves_state_on_rejection() {
        let corpus = [
            Value::Null,
            json!(true),
            json!([]),
            json!({}),
            json!({"x":null,"y":[]}),
            json!({"key":[],"pressed":true}),
            json!({"pressed":"true"}),
            json!({"modifiers":{"ctrl":1}}),
            json!({"window":"other"}),
            json!({"x":1e100,"y":-1e100}),
            json!({"kind":"preedit","text":[]}),
        ];
        for method in [
            "ui.mouse.move",
            "ui.mouse.button",
            "ui.key.event",
            "ui.modifiers.set",
            "ui.pointer.leave",
            "ui.text",
            "ui.wheel",
            "ui.input.focus",
            "ui.ime.event",
            "ui.input.batch",
        ] {
            for params in &corpus {
                let mut input = Input::default();
                input.enqueue("ui.mouse.move", &json!({"x":1,"y":2})).unwrap();
                let before = input.inspect();
                let modifiers = input.planned.modifiers;
                if input.enqueue(method, params).is_err() {
                    assert_eq!(input.inspect(), before, "{method}: {params}");
                    assert_eq!(input.planned.modifiers, modifiers);
                    assert_eq!(input.planned.position, Some(Pos2::new(1.0, 2.0)));
                }
            }
        }
    }

    #[test]
    fn queue_limits_are_atomic_and_reset_always_has_room() {
        let mut input = Input::default();
        while input.enqueue("ui.mouse.move", &json!({"x":1,"y":2})).is_ok() {}
        let count = input.count;
        assert!(count <= MAX_SYNTHETIC_EVENTS);
        assert!(input.enqueue("ui.key.event", &json!({"key":"A","pressed":true})).is_err());
        assert!(input.planned.keys.is_empty());
        assert_eq!(input.count, count);
        input.reset();
        input.take_frame();
        assert!(!input.active());
        let text = "x".repeat(MAX_TEXT_BYTES);
        for _ in 0..4 {
            input.enqueue("ui.text", &json!({"text":text})).unwrap();
        }
        assert!(input.enqueue("ui.text", &json!({"text":"x"})).is_err());
        assert_eq!(input.text_bytes, MAX_QUEUE_TEXT_BYTES);
    }

    #[test]
    fn browser_key_codes_modifiers_and_repeat_are_preserved() {
        let mut input = Input::default();
        input.enqueue("ui.key.event", &json!({"key":"\u{444}","code":"KeyA","pressed":true,"modifiers":{"ctrl":true}})).unwrap();
        let first = input.take_frame();
        assert!(first.iter().any(|e| matches!(e, Event::Key { key: Key::A, physical_key: Some(Key::A), pressed: true, .. })));
        input.enqueue("ui.key.event", &json!({"key":"a","code":"KeyA","pressed":true,"repeat":true})).unwrap();
        let repeated = input.take_frame();
        assert!(repeated.iter().any(|e| matches!(e, Event::Key {repeat:true,modifiers,..} if modifiers.ctrl)));
        assert!(input.applied.modifiers.ctrl);
        input.enqueue("ui.input.focus", &json!({"focused":false})).unwrap();
        let released = input.take_frame();
        assert!(released.iter().any(|e| matches!(e, Event::Key { pressed: false, .. })));
        assert!(released.contains(&Event::WindowFocused(false)));
        assert!(!input.active());
    }

    #[test]
    fn physical_key_release_matches_the_press_after_shift_changes() {
        let mut input = Input::default();
        input.enqueue("ui.key.event", &json!({"key":"!","code":"Digit1","pressed":true,"modifiers":{"shift":true}})).unwrap();
        input.take_frame();
        input.enqueue("ui.key.event", &json!({"key":"1","code":"Digit1","pressed":false,"modifiers":{"shift":false}})).unwrap();
        let released = input.take_frame();
        assert!(input.applied.keys.is_empty());
        assert!(released.iter().any(|e| matches!(e, Event::Key { key: Key::Exclamationmark, pressed: false, .. })));
    }

    #[test]
    fn composition_reset_cancels_preedit_without_committing_text() {
        let mut input = Input::default();
        input.enqueue("ui.ime.event", &json!({"kind":"preedit","text":"candidate"})).unwrap();
        assert!(input.take_frame().iter().any(|e| matches!(e, Event::Ime(egui::ImeEvent::Preedit {text,..}) if text == "candidate")));
        input.reset();
        let reset = input.take_frame();
        assert!(reset.iter().any(|e| matches!(e, Event::Ime(egui::ImeEvent::Preedit {text,..}) if text.is_empty())));
        assert!(!reset.iter().any(|e| matches!(e, Event::Text(_) | Event::Ime(egui::ImeEvent::Commit(_)))));
        assert!(!input.active() && !input.applied.composing);
    }

    #[test]
    fn atomic_buttons_stay_held_between_requests_and_reset_releases_them() {
        let (mut app, ctx) = (app(), egui::Context::default());
        let r = request(&mut app, &ctx, "ui.mouse.button", json!({"x":20,"y":30,"button":"left","pressed":true}));
        assert_eq!(r["ok"], true, "{r}");
        frame(&mut app, &ctx);
        assert!(ctx.input(|i| i.pointer.primary_down()));
        frame(&mut app, &ctx);
        assert!(!app.remote_input.pending(), "No input remains queued");
        frame(&mut app, &ctx);
        assert!(ctx.input(|i| i.pointer.primary_down()));
        let r = request(&mut app, &ctx, "ui.input.reset", json!({}));
        assert_eq!(r["ok"], true);
        frame(&mut app, &ctx);
        assert!(!ctx.input(|i| i.pointer.primary_down()));
        assert!(!app.remote_input.active());
    }

    #[test]
    fn unapplied_remote_frames_wait_for_settlement_and_stale_text_is_cancelled() {
        let (mut app, ctx) = (app(), egui::Context::default());
        request(
            &mut app,
            &ctx,
            "ui.input.batch",
            json!({"events":[
                {"type":"text","text":"first"}, {"type":"text","text":"stale"}
            ]}),
        );
        let mut raw = egui::RawInput::default();
        app.raw_input(&ctx, &mut raw);
        assert!(app.remote_batch.is_some());
        let queued = app.remote_input.count;
        let mut hidden = egui::RawInput::default();
        app.raw_input(&ctx, &mut hidden);
        assert!(hidden.events.is_empty());
        assert_eq!(app.remote_input.count, queued);
        app.run("file.new", json!({"width":100,"height":100})).unwrap();
        app.raw_input(&ctx, &mut raw);
        assert!(!raw.events.iter().any(|e| matches!(e, Event::Text(_))));
        assert!(!app.remote_input.pending(), "Only the safety reset was injected");
    }

    #[test]
    fn legacy_gestures_and_interactive_input_cannot_reorder_each_other() {
        let (mut app, ctx) = (app(), crate::testing::ui_context());
        let _ = crate::testing::app_frame(&mut app, &ctx, Default::default());
        assert_eq!(request(&mut app, &ctx, "ui.move", json!({"x":1,"y":2}))["ok"], true);
        assert_eq!(request(&mut app, &ctx, "ui.mouse.move", json!({"x":3,"y":4}))["ok"], false);
        let _ = crate::testing::app_frame(&mut app, &ctx, Default::default());
        let _ = crate::testing::app_frame(&mut app, &ctx, Default::default());
        assert_eq!(request(&mut app, &ctx, "ui.mouse.move", json!({"x":3,"y":4}))["ok"], true);
        assert_eq!(request(&mut app, &ctx, "ui.click", json!({"x":3,"y":4}))["ok"], false);
    }
}
#[test]
fn explicit_double_click_is_not_promoted_by_recent_click_history() {
    let ctx = egui::Context::default();
    let mut input = Input::default();
    for time in [1.0, 1.1] {
        input.enqueue("ui.mouse.doubleClick", &json!({"x":20,"y":30})).unwrap();
        let events = input.take_frame();
        input.isolate_double_click(&ctx);
        ctx.run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
            assert!(ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)));
            assert!(!ui.input(|i| i.pointer.button_triple_clicked(PointerButton::Primary)));
        })
        .textures_delta
        .clear();
        input.restore_click_delay(&ctx);
    }
}
