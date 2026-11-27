# Interactive input over the control channel

Status: implemented in source, 2026-11-07; compilation and runtime checks pending the owner's manual build.

This is the application-side input contract, version 1, for a future browser thin
client. It uses the existing loopback JSON-lines control channel. It does not add
WebSocket/HTTP, video encoding, browser code, an Elixir service or a host process.
A Chromium client needs a delivery bridge to the local TCP channel.

## Dedicated remote sessions

SESSION.1 / FRAME.1 adds a separate opt-in authenticated endpoint with socket-loss reset, surface revisions and a PNG frame channel. See [remote UI session](remote-ui-session.md). The legacy control-channel ownership behavior described below is unchanged. Remote session requests additionally carry surfaceRevision; standalone reset remains unconditional.

## Scope and ownership

The only supported surface is `"window":"root"`, which can be omitted. Coordinates
are logical egui points relative to the main window's client content, including
menus and panels; they are not desktop pixels or document coordinates. A future
host must map its displayed stream into those coordinates, accounting for DPI,
resizing and letterboxing. Non-root windows are explicitly rejected. PySide,
native dialogs and floating OS windows require separate adapters.

The first atomic event takes logical control of the root input surface. Native
input events on that surface are suppressed while it is owned (the ordered native
IME reset-completion control is preserved). The server window does not need OS
keyboard focus. One interactive controller per application instance is supported;
there is no per-connection ownership negotiation yet.

The delivery host MUST send `ui.input.reset` when its browser disconnects, loses
control or cancels capture. The current TCP server does not associate the held
input with a socket, so closing a socket alone does not reset it. Client blur can
use `ui.input.focus` with `focused:false`. Reset or focus loss relinquishes control
after its release events reach a UI pass. The local keyboard and mouse then work
normally. `ui.pointer.leave` alone deliberately does not release held buttons;
captured drags may continue outside the displayed surface.
Reset releases input rather than undoing document edits; a tool can finish its
current drag on button release, just as it would for ordinary user input.

Legacy `ui.click`, `ui.drag`, `ui.move`, `ui.key` and direct-tool `ui.pointer` keep
their previous behavior. They cannot interleave with an active interactive input
sequence: reset and drain the sequence first. Conversely, start interactive input
after legacy synthetic input has drained. Engine commands remain available.
Existing `ui.text` and `ui.wheel` use the stateful path while interactive input is
active, and keep their legacy path otherwise. They can always be placed in a batch.

## Atomic methods

All fields below are in `params`. Optional `modifiers` is a complete snapshot
`{"shift":false,"ctrl":false,"alt":false,"meta":false}`; omitted flags in a
snapshot are false. Omitting the whole snapshot preserves the previous state.
`ctrl` sets egui's command modifier on non-macOS servers; `meta` does so on macOS.

| Method | Fields | Behavior |
|---|---|---|
| `ui.mouse.move` | `x`, `y`, optional `modifiers` | Move without synthesizing a button transition. |
| `ui.mouse.button` | `button`, `pressed`, optional paired `x`,`y`, `modifiers` | Separate press/release. Without coordinates uses the last position. Buttons: `left`, `right`, `middle`, `back`, `forward`. |
| `ui.key.event` | `key`, `pressed`, optional `code`, `repeat`, `modifiers` | Separate keyboard transition; no text is synthesized. |
| `ui.modifiers.set` | `modifiers` | Set held modifiers, including while the pointer is still. |
| `ui.pointer.leave` | none | Clear hover; retain holds. |
| `ui.text` | `text` | Insert committed Unicode text independently of key layout. |
| `ui.wheel` | `x`,`y`,`dx`,`dy`, optional `unit`, `modifiers` | Wheel/trackpad delta; interactive default unit is `point`, other choices `line` and `page`. |
| `ui.ime.event` | `kind`, `text` for `preedit`/`commit` | Forward IME `preedit`, `commit` or `cancel`; cancel needs no text. |
| `ui.input.focus` | `focused` | Logical surface focus; false releases all holds and cancels composition. Does not call OS SetFocus. |
| `ui.input.reset` | none | Drop unsent input and release already injected keys/buttons/modifiers and composition. Works even when the queue is full. |
| `ui.input.inspect` | none | Version, root scope, limits, ownership, pending event count and injected held keys/buttons. |

Boolean fields must be actual JSON booleans. Coordinates/deltas must be finite
numbers within +/-10,000,000. Negative coordinates are permitted for captured
drags. A button press requires a known position. A duplicate press is rejected;
keyboard autorepeat must use `repeat:true` while that key is already held.

`key` accepts egui key names and common DOM key values such as `a`, `Escape`,
`ArrowLeft` and a space. `code` accepts egui-supported physical names, including
`KeyA`, `Digit1`, `BracketLeft`, etc. These are mapped to egui's key vocabulary,
not arbitrary OS scan codes. An unsupported logical character can fall back to a
recognized physical code for shortcuts; send its actual text separately. A keyup
with a physical code releases the original logical key even if Shift changed
its DOM `key` value in the meantime. `Shift`, `Control`, `Alt` and `Meta` are
handled as modifier transitions. A supplied modifier snapshot is authoritative,
including when another left/right modifier remains held.

Browser wheel deltas have the opposite vertical scroll convention to egui's
positive-up delta: the host should map signs and DOM `deltaMode`, rather than
forward DOM values blindly. Browser IME-processed key events should not also
insert text. Forward a composition commit once, avoiding a second insertion from
the corresponding `beforeinput`. This endpoint forwards basic composition events;
browser caret/selection exchange and ownership-bound native IME reset negotiation
are not implemented by a delivery host yet.

## Ordered batches and accumulation

`ui.input.batch` takes `events`, an array of 1..256 event objects. Each object
uses `type` in place of a method name; the remaining fields are the atomic params.
Types are `mouse.move`, `mouse.button`, `key`, `modifiers`, `pointer.leave`,
`text`, `wheel`, `ime`, `focus`, `reset`. Full atomic method names are also
accepted in `type`. Nested batches and engine commands are not accepted.

```json
{"id":1,"method":"ui.input.batch","params":{"window":"root","events":[{"type":"mouse.button","button":"left","pressed":true,"x":120,"y":180},{"type":"mouse.move","x":130,"y":190},{"type":"mouse.move","x":145,"y":210},{"type":"mouse.button","button":"left","pressed":false}]}}
```

The whole request is validated against a projected held state before admission.
A malformed event, invalid state transition or exceeded budget rejects the whole
batch without changing queued work or held state. Admission is ordered across
successive requests and held input survives idle frames.

Compatible consecutive motion or keyboard packets are drained together, normally
up to 256 raw events per settled UI pass. All drawing samples are retained.
Button edges, modifier changes, focus, wheel and IME packets form pass boundaries;
a press, accumulated drag samples and release therefore remain distinct phases.
The first event that establishes logical focus also forms a boundary. This avoids
the old one-frame-per-movement backlog without collapsing an entire gesture into
a single click. Reset is a bounded release packet and may include multiple releases.

An unapplied frame waits for an actual settled UI pass before another batch is
injected; minimized logic-only ticks do not drain or replay more input. Frames
carrying interactive input retain the existing automation file-access confinement.
A document/dialog/focus change before an injected pass settles discards the stale
batch, drops its unsent continuation and schedules a safety release.

The pending queue holds at most 1,024 raw events. Text/IME strings are capped at
65,536 UTF-8 bytes each, with at most 262,144 queued text bytes. No partial
gesture is appended on overflow. Standalone `ui.input.reset` is urgent and clears
unsent work; a `reset` item inside a batch is ordered with the other items.

Success means admission, not display or document-edit completion:

```json
{"id":1,"ok":true,"result":{"acceptedEvents":7,"queuedEvents":7,"applied":false}}
```

Counts are raw egui events, including focus/position/modifier companions, so they
can exceed the number of input objects. `ui.input.inspect` reports injected holds
and queued work, not a presented-frame acknowledgement. Transport sequence IDs,
frame acknowledgements, video timestamps and reconnection belong to the future
host/session protocol.

## Manual verification

Build the current editor without starting a separate test-profile dependency build:

```powershell
.\scripts\build.ps1
```

For explicit focused Rust checks, `scripts/build.ps1 -InputTests` additionally
runs the new input tests and existing automation input tests. This is opt-in: a
Cargo test build has its own artifacts/dev-dependencies and can be expensive.
No Python/Qt tests or model checks are part of that option.

Unit/headless cases in `crates/ui-egui/src/control/input.rs` cover bursts and
gesture phases, atomic rejection, malformed-input sweeps, queue/text limits,
physical key/repeat/modifier handling, reset, idle holds, hidden-pass settlement,
stale input cancellation and legacy input ordering. They were added but not run
automatically. Application verification should include a UI drag, a held shortcut,
text/IME in a field, blur/reset during a drag and resuming local input.

## Revision history

- 2026-11-07: INPUT.1 initial root-window atomic input and bounded accumulation.
  Source formatting checked; manual compilation, tests and runtime confirmation pending.

- 2026-11-08: linked SESSION.1 remote host integration; INPUT.1 semantics unchanged.
