# VectorCraft remote UI: handoff to Matisse TI

Status: SESSION.1 / FRAME.1 confirmed working by the owner, 2026-11-08.
Registered QWidget composition was added afterward: five offscreen Qt checks and
five existing Python UI checks passed; its Rust compilation and live browser
verification await the owner's manual release build.

## Responsibility and scope

Matisse owns one child process per user session and retains that process handle
outside the page lifecycle. Reloading or reconnecting the page must reuse this
session. Never find an arbitrary process by name, attach to port 7979, or terminate
other VectorCraft instances. Matisse authenticates the browser and authorizes its
access. VectorCraft binds only to IPv4 loopback; this first version assumes the
delivery server and VectorCraft run on the same machine/network namespace.

VectorCraft produces full images of its root client area, including its own
menus, panels and embedded floating panels. OS titlebar decorations, other
applications, unregistered PySide windows and native dialogs are outside the surface. Floating
egui viewports are embedded in root in this mode. Native file pickers are disabled;
attempts report an English status message. Printing does not open the system
printer dialog. Registered PySide QWidget windows are composited as described below.
No browser clipboard/file-upload bridge,
audio, browser IME caret geometry, or video codec is included.

Native mouse/keyboard input to root is suppressed for the entire session, including
while disconnected. Shared UI preferences are neither loaded nor saved; default
shared recovery setup and startup update checks are skipped. The host must supply
any persistence/recovery workflow it needs. This is not an OS security sandbox.

## Build and local verification

For the registered PySide-window changes, use `scripts/build-remote-qt.ps1`.
It delegates to the existing release build with six jobs, logs and exit status,
stages the matching Python facade, and runs no tests automatically.

Normal release build, six Cargo jobs, existing logs and exit-code recording:

```powershell
.\scripts\build.ps1
```

After it succeeds, run the saved smoke client (CPython standard library only):

```powershell
python .\scripts\tests\remote_session.py --exe .\target\release\vectorcraft.exe
```

Use the executable path printed by the build script if CARGO_TARGET_DIR differs.
The probe creates its own instance and closes it with explicit `discard`; never
point it at a valuable existing session. It records `process.log`, `report.json`,
`root.png` and `resized.png` under a new `target/remote-session-*` directory. On
failure it terminates only its own child, records its exit code and prints the
exception. Inspect the PNGs to verify the whole UI, menus and panels, not just art.

The probe checks running protocol versions, first PNG, stale-coordinate rejection,
atomic held key, disconnect release, reconnect to the same PID, resize and close.
It does not implement or test the Matisse/browser bridge.

Optional source regression tests, with a separate Cargo test-profile compilation:

```powershell
.\scripts\build.ps1 -RemoteSessionTests
```

Lightweight parser checks alone (no application or Cargo):

```powershell
python .\scripts\tests\remote_session.py --self-test
```

## Process launch and discovery

Set these variables **only in the child environment**:

| Variable | Required value |
|---|---|
| `VECTORCRAFT_REMOTE_SESSION` | Unique public ID, 1..128 ASCII letters/digits/`-`/`_` |
| `VECTORCRAFT_REMOTE_TOKEN` | Fresh cryptographically random secret, 32..256 printable ASCII characters; e.g. 32 random bytes encoded as 64 hex characters |
| `VECTORCRAFT_REMOTE_READY` | Absolute path to a new discovery JSON file; parent must already exist |

Start the normal executable with any initial document path. This mode forces a new
instance and in-window menus. Do not pass `--control`, and remove any inherited
`VECTORCRAFT_CONTROL_PORT`: combining the two modes is an error. Existing
`--automation-read-root` / `--automation-write-root` options remain available.
Capture stdout/stderr, retain the process handle, monitor exit and bound startup
time. The secret must stay on the Matisse server, not in browser URLs or logs.

The process writes discovery once it has bound both ports, without the secret:

```json
{"sessionId":"matisse-example","pid":12345,"host":"127.0.0.1","controlPort":50101,"framePort":50102,"protocols":{"session":1,"input":1,"frame":1},"ready":false}
```

Retry an incomplete JSON read during creation. Verify PID against the child handle
and sessionId against the launch request. Discovery is not overwritten and normally
is removed on shutdown; crashes can leave a stale file. A new launch gets a new
path/session ID/token. **The file means endpoints exist, not that a frame is ready.**

## Control connection

Connect to `controlPort`. UTF-8 JSON lines, one request/response per line. One
controller is supported; do not open extra connections for heartbeat. Maintain one
ordered request queue, with one outstanding request. First request within two seconds:

```json
{"id":1,"method":"session.hello","params":{"sessionId":"matisse-example","token":"SERVER_SECRET","version":1}}
```

Successful response uses the existing `{id,ok:true,result}` envelope. Its result
includes `sessionId`, `pid`, `connectionEpoch`, `protocols`, `buildVersion`, `ready`,
`window:"root"`, `surfaceRevision`, `logicalWidth`, `logicalHeight`,
`pixelsPerPoint`, `heartbeatTimeoutMs:5000`, `maxFps:15`, and `captureError`.
Authentication/version failure closes the socket without executing commands.
An additional connection is not a second owner; it may remain in the OS backlog.

Call `ui.input.inspect` and verify `result.version == 1`. Subscribe to frames next;
enable browser interaction only after receiving and presenting a valid first frame.
`session.inspect` and `session.heartbeat` return the same current status as hello.
Send heartbeat about once a second while idle. Any complete control request renews
the five-second read deadline; partial JSON lines do not renew it. Maximum line:
512 KiB, in addition to INPUT.1's own event/text limits.

Only SESSION.1 methods and INPUT.1 atomic methods are exposed on this dedicated
endpoint. Engine commands, legacy click/drag, screenshot and rasterRegion are not
exposed. The independent neural-image workflow keeps its own integration.
`_remoteEpoch` is reserved internal transport metadata; clients must not use it.

| Method | Params and result |
|---|---|
| `session.inspect`, `session.heartbeat` | `{}`; status described above |
| `session.resize` | `{width,height}` in logical points, each finite and 64..4096; `{requested:true}` means submitted to window system, not completed |
| `session.setDoubleClickDelay` | `{delayMs:500}`, integer 1–2000. Sets the egui double-click threshold for this session. The default is 500 ms and session status reports `doubleClickDelayMs`. |

`ui.mouse.doubleClick` takes root logical `x`, `y` and the current
`surfaceRevision`. It sends one explicit primary double-click to the target,
including egui controls and registered PySide widgets. In `ui.input.batch` use
`type:"mouse.doubleClick"`. Release any held buttons first. For a gesture
sent this way, the client should avoid also forwarding both ordinary click pairs.
| `session.close` | Explicit `{policy:"refuseDirty"}` or `{policy:"discard"}`; dirty documents reject refuseDirty; success `{closing:true}` means closure requested |
| INPUT.1 | Existing [atomic input contract](interactive-input.md), plus current `surfaceRevision` on input events/batches |

Close does not implicitly save. The host should save through an agreed workflow
before `refuseDirty`, or obtain the user's intent to discard and send `discard`.
Observe the child exit independently of the close reply: the process may exit
before the reply reaches the socket. On a shutdown timeout the owner decides
whether to terminate its own process. A hung Python/native destructor is not
something the network protocol can guarantee to finish.

`ui.input.reset`, `ui.input.inspect`, and standalone `ui.input.focus` with
`focused:false` do not require a surface revision and remain usable during resize.
All other input requires the current revision and a successful root capture.
After stale-revision rejection, reset and start a fresh gesture on the current
frame; do not retry an old press at new coordinates. An INPUT.1 success still means
admission, not presentation. Frame IDs do not acknowledge input execution.

## Frame connection and binary framing

Open a separate TCP connection to `framePort`. Authenticate within two seconds:

```json
{"id":2,"method":"stream.subscribe","params":{"sessionId":"matisse-example","token":"SERVER_SECRET","version":1,"connectionEpoch":1}}
```

Use `connectionEpoch` returned by the active control handshake. The first reply is
one JSON line with `{id,ok:true,result:{version:1,streamEpoch,codec:"png",maxHeaderBytes:16384,maxPayloadBytes:67108864}}`.
All subsequent bytes are binary packets, not JSON lines:

| Order | Encoding |
|---|---|
| 1 | 4-byte unsigned big-endian JSON-header length |
| 2 | 4-byte unsigned big-endian image-payload length |
| 3 | Exactly header-length bytes of UTF-8 JSON |
| 4 | Exactly payload-length bytes of PNG |

TCP may split or combine packets arbitrarily. Preserve any bytes read beyond the
subscription reply's newline. Validate lengths before allocation. EOF mid-packet
discards that whole packet. No messages or acknowledgements are sent back on this
socket after subscribing. Each image is independently decodable; no keyframe request
is needed. Future codecs require explicit negotiation, not silently changing png.

Header fields:

| Field | Meaning |
|---|---|
| `sessionId`, `window` | Expected session and `root` |
| `streamEpoch` | New generation on every frame subscription |
| `frameId` | Increasing capture counter within the process; gaps are normal |
| `timestampUs` | Monotonic microseconds since session startup at capture issuance; not wall-clock or browser time |
| `pixelWidth`, `pixelHeight` | PNG pixel dimensions |
| `logicalWidth`, `logicalHeight` | Root dimensions in input points |
| `pixelsPerPoint` | Server render scale, including egui zoom |
| `surfaceRevision` | Coordinate-space generation; changes on resize/DPI changes |
| `codec` | `png` |
| `cursor` | egui CursorIcon name, e.g. `Default`, `Text`, `Crosshair`, `None`, `ResizeHorizontal`; map to CSS, unknown values to default |

The OS pointer is not part of readback. Some tool cursors are painted by the app;
respect `None` rather than adding a second browser cursor. A cursor change also
causes a packet even if pixels are unchanged.

## Delivery and browser behavior

Matisse relays controls and images on separate WebSockets. Serialize a complete
FRAME.1 packet into one binary WebSocket message if convenient; the TCP packet
parser still has to assemble it first. Browser code only decodes/draws images and
forwards input. Do not queue an unlimited series of PNG decodes or outbound frames.

For an image displayed inside a CSS rectangle `(left,top,width,height)`, excluding
letterbox margins, convert pointer coordinates:

```text
x = (clientX - left) * logicalWidth / width
y = (clientY - top)  * logicalHeight / height
```

Use dimensions and `surfaceRevision` of the **displayed** frame. Do not multiply by
browser devicePixelRatio again; it affects backing-store allocation, not this CSS
coordinate mapping. Capture the pointer for drags, allowing negative/outside
coordinates, release on pointerup/cancel. Follow INPUT.1's wheel signs, modifier
snapshots, physical codes, Unicode text and IME commit rules. Prevent browser
shortcuts/default scrolling where appropriate; some reserved OS/browser shortcuts
cannot be intercepted.

On resize: reset held input, request logical size, wait for a frame with current
geometry, replace displayed metadata and resume input. The window system may clamp
or refuse a size; use the reported dimensions, not the requested ones. Root readback
has a 64 MiB RGBA budget (16,777,216 pixels); high DPI can exceed it even when the
logical size request is valid. Inspect `captureError`, reduce size and retry.

Capture is polled at up to ~15 fps while subscribed. PNG encoding, pixel comparison
and network writes run off the UI thread. There is one readback in flight, one latest
raw frame waiting, one frame being encoded/sent, and the previous comparison image.
Unchanged pixels/geometry/cursor are not transmitted, but polling still costs GPU
readback. Animated UI indicators can make otherwise idle frames differ.

The writer has a two-second whole-packet deadline; frames already over two seconds
old before/after encoding are dropped. This bounds application backlog, not total
end-to-end latency: OS buffers, Matisse and browser queues also matter. Matisse must
continuously drain upstream, retain only the latest complete pending frame, and
bound browser outbound backlog (e.g. browser presentation acknowledgements on the
web-side control channel). Never drop arbitrary bytes from a partial TCP packet.

## Disconnect, reconnect and failure policy

Browser disconnect/blur/capture cancel: Matisse sends urgent standalone
`ui.input.reset` immediately, without waiting for images. Keep the process for the
server's configured reconnect grace period. The instance is not killed by closing
a tab or either socket. If the Matisse control connection fails or stops sending
complete requests, VectorCraft invalidates its connection epoch and schedules a
reset directly, outside the request queue. Release still requires the UI to run;
a blocked UI cannot process events. UI reply timeout is three seconds: the queued
request is withdrawn when possible, otherwise the outcome is unknown, and the
connection closes. Never blindly replay an uncertain command.

Control reconnect: hello again, new connectionEpoch, subscribe again and obtain a
fresh full frame. Old queued control requests are rejected by epoch. Old media
connections end when their control epoch changes. Media reconnect alone gets a
new streamEpoch; discard the old stream's pending browser decodes and frames.

Media stall must not delay key releases: reset on the control connection and show a
disconnected/frozen state. Idle unchanged images are normal; absence of frames alone
does not mean a dead session. Use heartbeat status and transport errors. Capture
errors are reported in session status, not as fake image frames.

## Acceptance matrix for the web branch

1. Launch while a manual and an agent instance already run: only the child PID is
   used; their documents and processes remain untouched. Page reload retains PID.
2. Open menus, drag panels, select/draw objects; confirm whole-root pictures and
   input alignment at 100%, 150%, 200% DPI and browser zoom/letterboxing.
3. Drag outside the image; test button release, repeat, modifiers, text, Unicode,
   IME, wheel and focus loss. Check that text is not committed twice.
4. Hold a key/button and disconnect the browser, then the control socket; inspect
   released holds after reconnect. Test heartbeat expiry without a clean TCP FIN.
5. Throttle/stop image reading while controls continue; reset must remain prompt,
   memory bounded, and reconnect must deliver a current complete frame.
6. Resize during a held drag; old revision is rejected, reset works, new geometry
   agrees with PNG dimensions. Exercise malformed JSON, oversize lengths, wrong
   token/session/version/connectionEpoch and wrong root window.
7. Test clean and dirty document close with both explicit policies; check child
   exit. Kill the child and verify stale discovery never attaches to another app.
8. Test minimized, occluded and locked desktop separately on the target host.
   RequestPaintWhileHidden is used, but no headless/offscreen renderer was added.
   A usable graphics/window session is still required; locked-desktop capture is
   not yet qualified. On failure show capture status instead of pretending ready.

## Implementation map and revision history

### Registered PySide QWidget windows (2026-11-08)

The existing `vectorcraft.parent_external_window_to_main(int(window.winId()))`
registration now also opts a QWidget into remote composition when the process is
in remote-session mode. No new Python registration call or browser transport is
required. `session.hello`/inspect reports
`capabilities.registeredQtWidgets:true` in a build with Python support.

The native QWidget is kept alive offscreen and its rendered contents are drawn
inside an egui window in root. Movement/resizing/close controls belong to this
root window; its contents, signals and callbacks remain Qt. Hide removes the
surface; show restores it with the same registration ID; destruction removes it.
Qt child popups such as QComboBox lists and QMenu submenus are included when they
belong to a registered widget. Independent dialogs must be registered separately.
Do not run blocking `exec()` dialog loops; use `show()`/`open()` and callbacks.

INPUT.1 still targets `window:"root"`. VectorCraft maps content hits to Qt-local
coordinates, maintains mouse capture during drags, and forwards keys/text/basic
IME/wheel to Qt. Qt-focused input is removed before root shortcuts process it.
Session reset, blur, resize and disconnect release Qt holds as well as root holds.
No new browser surface IDs, frame parser or coordinate mapping are required.

Only ordinary QWidget rendering is supported, including QWidget-based controls
and QGraphicsView with a raster viewport, including SVG views. Embedded
QWebEngineView and QQuickWidget use QWidget capture. Standalone QWindow surfaces
and QOpenGLWidget are outside this capture path.
Do not add them later to a registered widget. Native OS decorations are replaced
by the streamed egui frame. Browser clipboard and native IME caret integration
remain separate work. Modality across the Qt and egui interfaces is not provided;
registered windows should be modeless tools.

Limits: 16 Qt surfaces including popups; at most 4096 logical points per widget
axis and 64 MiB of captured RGBA across Qt surfaces per sample. Oversized surfaces
are omitted. Sampling is approximately 15 fps, with an extra sample on resize.
All Qt calls stay on its host thread; no Qt painting is performed by the socket
or PNG-encoding worker.

Focused checks: `python scripts/tests/python_remote_qt.py` (offscreen, no build).
After building, use a registered tool containing a button, text field, slider and
combo box. Verify pixels, click callbacks, typing/IME, selection, wheel, dragging,
popup selection, resizing, close/reopen and disconnect with a held button. Confirm
Qt typing does not trigger VectorCraft shortcuts and unregistered windows are
absent. The end-to-end egui composition/input path still needs this live check.

- `crates/ui-egui/src/remote_session.rs`: UI session, readiness, geometry, captures.
- `crates/ui-egui/src/remote_session/transport.rs`: authentication, deadlines,
  separate sockets, worker encoding and latest-frame queue.
- `crates/ui-egui/src/control/input.rs`: unchanged INPUT.1 event semantics.
- `apps/vectorcraft/src/main.rs`: explicit remote startup and process separation.
- `scripts/tests/remote_session.py`: independent binary-protocol reader and smoke probe.
- 2026-11-08: SESSION.1 / FRAME.1 first PNG implementation and web-branch handoff.
