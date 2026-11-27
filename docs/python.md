# Embedded Python (desktop preview)

`vc.resolve_objects(layers=None, add=None, exclude=None, visible_only=True)` prepares
[raster object filters](raster-object-filter.md) for the `objects=` argument of
`rasterize_region` and `rasterize_region_async`, with layer/group-qualified names.

Creation commands accept an [object name at creation](creation-names.md), for example
`vc.execute("shape.rectangle", {"name":"Result","x":0,"y":0,"width":100,"height":50})`.
Use `objectName` for `file.place`; its `name` remains the source filename.

> **Last updated:** 2026-11-26. **Change:** VC.033 adds a local interactive Python console and a Home screen revision marker.

See [Python UI icons and owned windows](python-ui.md) for `VECTORCRAFT_ASSETS`,
`status_icon`, menu icon options and `parent_external_window_to_main(winid)`.

Build with `scripts/build-python.ps1 -PythonHome C:\Python\3.14.6` from a Visual Studio developer shell. This enables the optional `python` Cargo feature. Ordinary builds and WebAssembly do not load CPython. The directory currently supplied for development contains CPython 3.14.10 despite its name; the host requires the 3.14 ABI.

The script stages python314.dll, python3.dll, python314._pth and vectorcraft_bootstrap.py beside the executable. The standard library and installed packages remain in the supplied Python installation. Keep that installation available; this is not a self-contained Python distribution. The ._pth file deliberately isolates imports from unrelated installations. The public Python facade loads from vectorcraft_bootstrap.py when present, with a compiled-in fallback; the native functions remain embedded. To refresh the facade/runtime without rebuilding, run the build script with -StageOnly. The desktop executable uses optimization level 3 and ThinLTO; dependency artifacts are shared with the workspace's release profile.

## Startup

Startup runs once, on the UI thread, after a completed interface pass and completion of initial document loads. VECTORCRAFT_SCRIPTS_DIR is an ordered semicolon-separated list of primary scripts directories (a single directory still works). If unset, empty, or containing only empty entries, the default is scripts beside the executable, otherwise the developer repository's scripts directory. First userSetup.py directly in each existing primary directory runs in list order. Then userSetup.py directly in each nonempty directory of PYTHON_PATH runs, in environment-list order (semicolon-separated on Windows). Empty entries and missing directories are skipped. This is PYTHON_PATH, with an underscore, as requested, not the standard PYTHONPATH variable. Aliases of a startup file execute once. Directories are added to sys.path in this same order. Each script has its own globals and __file__; imports are shared in the persistent interpreter. An exception is logged and later startup files still run.

These are trusted local Python scripts with the current user's permissions, not sandboxed plug-ins. Opening a document does not execute Python stored in that document. The application does not finalize CPython while Qt may still own Python objects.

For startup path diagnosis, open the Python log or query `python.info`.
The startup revision marker logs the running executable, working directory, both
environment variables, each primary directory and its userSetup.py status,
and the resolved search directories and startup files.

## Host module

`import vectorcraft as vc` imports the in-process module; no connection to port 7979 is needed. API calls belong on the application's UI thread. Returned dictionaries are detached snapshots; editing a dictionary does not edit the document.

- `vc.get_object_tree()` returns the active document's nested layer/object dictionaries, or an empty list without a document.
- `vc.get_document()` returns the document summary including its layers and artboards.
- `vc.get_menus()` lists Menu handles, with English path components in each handle's path.
- `vc.find_menu("File/Export")` finds an existing menu; unknown paths return None.
- `vc.add_menu("Python", before="Help")` creates a top-level menu before an existing built-in title. Lists of components create nested menus under an existing parent.
- `menu.add_menu("Utilities")` creates a submenu.
- `menu.add_item(label, callback, icon="", bold=False, italic=False, color=None, enabled=True)` adds a callback. icon is a glyph or local image path; color is an RGB tuple of integers from 0 to 255. The returned integer identifies the item. Repeat startup registration is not performed automatically.
- `vc.log(text)` writes the bounded Python log; print and tracebacks go there too. `vc.show_log()` opens the log window.

The included scripts/userSetup.py creates Python before Help and demonstrates formatting and querying the object tree.

## Qt menus

Call `vc.qt_application()` before constructing widgets. It returns/creates the one QApplication and keeps it alive. Do not call QApplication.exec(); the host services Qt events in its UI loop, including timers and deferred deletion, and schedules frames while Qt is active. On Windows, winit dispatches the shared native message queue (including Qt window/timer messages), and the host flushes Qt's posted events and deferred deletions. Re-entering the native queue through QApplication.processEvents from a winit redraw would starve redraws and is deliberately avoided.

`menu.add_qmenu("Qt tools…", qmenu)` attaches a real QMenu to an item. `vc.add_qmenu(qmenu, path="Qt tools", before="Help")` attaches it to a custom top-level title. QAction icons, fonts, checked state, submenus and signals remain native Qt behavior. QMenu callbacks and Python menu callbacks keep their Python objects alive for the session. Python windows can be created by those callbacks; docking QWidget panels into egui is a later feature.

Custom titles are currently implemented in the in-window menu bar (the Windows path used for this preview). The macOS system-menu integration is not part of this first version. Icons, bold/italic and RGB colors are supported in egui items; arbitrary Qt formatting belongs in an attached QMenu.

Keep a Python reference to standalone windows and give empty layout-based frames a useful size before showing them (for example, `widget.resize(640, 480)`). An empty `pgw.HFrame()` can report `isVisible() == True` while its client area is 0 x 0. `widget.raise_()` and `widget.activateWindow()` request foreground presentation after `show()`. A host-window parent is not required for an independent Qt window. The 2026-10-29 native regression reproduced the zero-sized HFrame and verified the corrected 640 x 480 window with `QWindow.isExposed()` and a native-window screenshot using the existing executable and event pump.

## Automation and diagnosis

The existing control channel exposes python.info (version, attempted startup files and log), python.showLog, and python.invoke {id} for a registered item. It does not accept arbitrary Python source. A local control client capable of invoking a registered callback can cause that trusted callback to run with Python's user permissions. Use the control port with clients you trust.

The mutation and subscription APIs are described below. QWidget docking remains follow-up work.

## Interactive console (VC.033)

Choose **Window > Python Console** or search for **Python Console**. The non-modal, resizable egui window is available independently of userSetup.py. It uses CPython's `code.InteractiveConsole` with its own persistent locals in the existing interpreter; both `vectorcraft` and `vc` refer to the installed native host module. Startup scripts retain their own globals. Imports and module state are shared across the interpreter.

Enter submits, Shift+Enter inserts a newline, Up/Down recall history for single-line input, and Escape cancels unsubmitted input or a pending compound statement. A blank Enter completes an indented block; tabs are suggested after a colon. The transcript captures expression results, stdout and stderr, including ANSI SGR colors and Unicode supported by installed UI fonts. Clear output (Ctrl+L) retains variables and history; Copy transcript strips ANSI control sequences. History and variables last for the application session, including when the window closes and reopens. Asynchronous output outside a submitted command goes to the existing Python Log. The console is a local GUI, not a new remote arbitrary-code execution endpoint.

Submissions execute at the next host tick with the existing session ownership guard, so `vectorcraft.execute`, document queries and event subscriptions work on the UI thread. Long synchronous Python calls can block the editor; Escape resets input, not already-running Python code. `SystemExit` is caught in the console. Use trusted local Python only. The revision is shown on Home and returned by `python.info`.

The console UI and ANSI transcript formatting are adapted from ComposeCraft CC.050 (`apps/natron-rust/src/gui.rs`, `python.rs`, `console_ansi.rs`).

Do not synchronously call the editor's TCP control channel from a Python UI callback: its requests need the same UI thread that would be waiting for the reply. The existing TCP helpers remain suitable for external applications. Embedded callbacks should use the in-process host queries and `execute()` / `execute_async()` described below.


## Raster exchange and JSON metadata (2026-10-30)

The primary methods are synchronous. Use them in startup scripts, VectorCraft menu callbacks, or Qt handlers connected with `vc.qt_callback(handler)`. That wrapper runs a normal Python function on the next host tick, when it can access the engine safely. It avoids nested event loops and TCP calls back into the same UI thread. A heavy synchronous render keeps the UI busy until it finishes. Calling engine methods from a worker thread, or an unwrapped native Qt callback outside a host tick, reports an error.

```python
import vectorcraft as vc

def exchange():
	png_bytes = vc.rasterize_region("AREA", width=1024, height=768, exclude=True)
	image = vc.png_to_qimage(png_bytes)
	# Process image here; replace the pixels of an existing image object:
	vc.replace_raster(123, vc.qimage_to_png(image))
	metadata = vc.get_metadata()
	metadata["pipeline"] = {"task": 42, "ready": True, "tags": ["MATISSE"]}
	vc.set_metadata(metadata)
	return

vc.add_menu("Exchange", before="Help").add_item("Exchange pixels", exchange)
# For a Qt button whose clicked signal carries a bool:
# button.clicked.connect(vc.qt_callback(lambda checked=False: exchange()))
```

`rasterize_region(name, width, height, exclude=False)` finds exactly one object with that exact name and renders its geometric bounding box directly to the requested pixel dimensions, with independent X/Y scale and transparent background. Excluding the object (including its subtree) only changes a detached render snapshot: no document edit or Undo entry. PNG output is straight RGBA8. Duplicate/missing names, empty bounds and oversized images are errors. Dimensions are 1..16384, with at most 16,777,216 pixels.

`replace_raster(object_id, png_bytes)` changes an existing image object's pixels and embeds the replacement. Identity, stacking, appearance and geometry remain; the image's pixel-to-document transform compensates for changed pixel dimensions. Other objects sharing the old image resource keep their pixels. Vector shapes and containers are rejected; target the image inside a group/envelope. One Undo step.

`qimage_to_png(image)` returns immutable encoded PNG bytes; `png_to_qimage(bytes)` returns a detached `QImage.Format_RGBA8888`. No raw pointers, row-stride assumptions or external buffer lifetime requirements. The bytes can be marshalled directly, or base64 encoded for a JSON-only channel. Engine commands `document.rasterRegion`, `image.replaceBytes` use `dataBase64`; the TCP transport retains its independent 4 MiB request limit, which does not apply to these in-process methods.

`get_metadata()` / `set_metadata(dict)` read/replace the document's JSON object. `update_metadata(dict)` updates its top-level keys. JSON objects, arrays, strings, numbers, booleans and null are accepted; NaN, Infinity and arbitrary Python/Qt objects are rejected. Limit: 4 MiB of JSON. Data is saved in native documents under the reserved `vectorcraft.userMetadata` extension key, preserved by native serialization, and participates in dirty tracking and Undo/Redo. Exporting an interchange image does not preserve this native metadata store.

Optional `execute_async`, `rasterize_region_async`, `replace_raster_async`, `get_metadata_async`, `set_metadata_async` return Futures/coroutines. Start scripts with `vc.run(coroutine)` or register an `async def` menu handler. Queued requests remember the document identity, so switching documents before execution refuses the request. Pending requests can be cancelled; an operation already running cannot be interrupted safely.

`run_steps(name, [(step_name, callable), ...], reset=False)` runs ordinary synchronous Python steps and records completed steps in metadata under `_scriptCheckpoints`. Calling it again skips completed steps. Changed step lists require `reset=True`. Save the document to retain checkpoints across application restarts. A failed step is retried; make steps idempotent if they have external side effects, because interruption between a side effect and its checkpoint can repeat that step. Arbitrary blocked Python/native code cannot be resumed at an instruction pointer.

## Object subscriptions (2026-10-30)

`vc.subscribe(callback, objects=None, *, exclude=(), events=("created", "changed", "deleted"), document_id=None, pause_on_error=True)` returns a subscription handle. Register it in startup, a menu callback or a `vc.qt_callback` handler. It binds to the active document at registration; switching documents does not move it to another document. An explicit `document_id` is the open session document's UID, not an object ID.

```python
import vectorcraft as vc

def changed(event):
	for change in event.get("changes", []):
		vc.log(f'{change["type"]}: {change["id"]}, {change["fields"]}')
	return

# Observe selected objects; integers are IDs, strings are exact names.
selected = vc.subscribe(changed, objects=[123, "AREA"])
# Observe the document except these objects.
document = vc.subscribe(changed, exclude=[456, "OUTPUT"])

# selected.pause(); selected.resume()
# selected.update(objects=[789], exclude=["HELPER"], events="changed")
# selected.unsubscribe()  # or vc.unsubscribe(selected.id)
```

Omit `objects` (or pass `None`) for all objects; an empty list matches none. Include and exclude may mix IDs and names; exclusions take precedence. Names match both the old and new name for a rename, and all matching objects if names are duplicated. IDs remain the reliable choice when an object is renamed. These filters select individual objects, not descendant subtrees. Creation/deletion and reparenting/order changes are reported as well as properties, geometry, appearance and image pixels. Selection changes and unchanged queries do not notify. Undo and Redo notify when objects actually change.

Callbacks run synchronously on the UI thread after observation, outside an engine borrow. An `objectsChanged` event contains `documentId`, `revision`, `sequence`, `subscriptionId`, `origin`, and `changes`. Each change contains `id`, `type` (`created`, `changed`, `deleted`), `fields`, and compact `before`/`after` summaries (null for a missing side). Summaries include name, kind, parent ID, order, visibility, lock and opacity; use the document APIs to query full object data. Multiple edits can be coalesced between UI observations; this is a change notification mechanism, not a durable command journal.

Callbacks may call synchronous engine methods. Engine queries and edits still target the active document; receiving an event for another document does not activate it. A causal subscription chain is carried through callback edits and queued engine requests; a subscription is skipped when it already appears in that chain, preventing feedback loops. Unrelated later edits still notify. Arbitrary work scheduled independently by user code does not inherit this causal chain. Each callback receives a detached payload. A callback exception is logged and pauses that subscription by default; inspect `last_error`, then `resume()` to continue, or set `pause_on_error=False`. Coroutine callbacks are rejected.

`pause()` skips delivery; `resume()` and `update(...)` start at the current observation sequence and do not replay pending history. `vc.subscriptions()` lists handles. Unsubscribe is idempotent. Closing a document sends `documentClosed` and removes its subscriptions, including paused ones. Subscriptions are runtime state and are not saved in documents.

The observer queue retains at most 128 document deltas and delivers eight per tick. Overflow emits `resync` with `reason="queueOverflow"`; re-query the document. An event includes at most 4096 object changes; `truncated=True` likewise means the subscriber must re-query, even when its filtered `changes` is empty. The native object summaries never include raster bytes. There are at most 512 subscriptions and 4096 selectors per filter.

Subscription verification: all five observer integration tests passed, including actual engine Undo/Redo/deletion, image-byte replacement and closure surviving queue overflow. The standalone facade suite passed selectors/exclusions, rename, lifecycle, pause/resume/update, error isolation, late registration, truncation and causal suppression. Native startup and deferred Qt/UI-tick tests passed with two selected-object notifications, two all-except notifications and one reactive callback; editing the excluded object produced none. The isolated native test instance is terminated after writing its result, so this smoke does not assert graceful shutdown. Formatting, WebAssembly and the 28-crate layering check passed. Strict Clippy remains blocked by existing automation/Hydra/Properties/Services warnings; no full workspace CI pass is claimed. Evidence: `target/subscriptions-work/` logs and `smoke/result.json`. Run `scripts/subscriptions-work.cmd` to repeat the staged checks/build/native test; it uses four jobs and the existing offline cache.

The final optimized release build and its repeated deferred native smoke both passed on 2026-10-30; `target/subscriptions-work/status.json` records completed `build` and `smoke` stages. Runtime is staged beside `target/release/vectorcraft.exe`. The existing unresolved merge index for `apps/vectorcraft/Cargo.toml` was preserved; this increment is not committed.

## Build checkpoints

Run `scripts/automation-work.cmd` to start a background worker with four Cargo jobs. Status is `target/automation-work/status.json`; check, test and build have separate logs. After resolving a failure, `scripts/automation-work.cmd -From test` or `-From build` resumes from that stage. Cargo reuses completed compilation artifacts. A named mutex prevents two release workers from replacing the same executable. Existing workers are left running.

## Automation indicator and updates

The application bar's former Discord slot now shows **API off** or **API :port**. Its menu enables a loopback listener on a selected port, reports binding errors and disables access without restarting. The command `vectorcraft-cli mcp --connect 127.0.0.1:PORT` connects an MCP client to that listener; bridge availability is distinct from a currently connected MCP client. CLI `--control` uses the same listener and status. Existing automation-root restrictions remain in effect. `automation.status`, `automation.start {port}`, `automation.stop` are UI commands.

Automatic update checks continue in the background but never open the update dialog at startup. An **Update available** button opens it explicitly; Help > Check for Updates remains available.

## Verification (2026-10-29)

2026-10-30 extension: all three engine integration tests passed (metadata serialization/Undo, exact-size/excluded raster without document edits, replacement geometry/Undo). The final optimized 0.18.0 Windows executable passed native checks using a persistent TCP connection: synchronous engine methods, QImage straight RGBA8 PNG roundtrip, image replacement, JSON metadata and resumed steps, optional async cancellation, synchronous Qt signal handler via qt_callback, control-port stop/restart without app restart, screenshots and graceful process exit 0. Application and Qt-window PNGs were inspected. Dependency layers and diff checks passed. The build worker now writes a heartbeat every five seconds and reads native exit codes through a retained process handle. Accepted TCP sockets explicitly return to blocking mode on Windows; connection workers retain bounded read/write deadlines. Runtime staging compares DLLs using .NET SHA256 and skips identical loaded files. Full workspace CI and a new WebAssembly check are not claimed for this increment.

The compiled Windows preview passed native tests for in-process Python PID, primary/PYTHON_PATH startup order and canonical deduplication, continuing after a startup exception, current object-tree dictionaries, decorated/nested menus, PySide6 main-thread timers and QAction signals, native QMenu capture and normal application shutdown. Both overridden test directories and the ordinary project scripts/userSetup.py were checked. Application and Qt-menu PNGs were inspected. Isolated host unit tests, dependency layers and WebAssembly with the feature enabled passed. Full Clippy remains blocked by pre-existing NURBS warnings (geom and panels/nurbs.rs); the isolated host check passed. A full workspace CI run is not claimed.

## Upstream 0.18 verification (2026-10-29)

The preceding preview evidence describes the pre-merge build. The checked
upstream merge is `38446b7a`; its local runner passed all 12 standard CI steps
before restoring the Python/Qt stash. The restored manifest retains `python`
and follows upstream's removal of the Windows 7 feature. Python menu callbacks
use a qualified JSON macro after upstream narrowed the menu module's imports.

Strict Clippy passed for every workspace target with `vectorcraft/python`
enabled, and both Python host unit tests passed. All 12 standard CI steps for
the restored working tree passed, including 10,638 workspace tests (14 skipped).
The interrupted CI was completed using its unchanged-source saved results and
the remaining original xtask commands; the successful logs are
`target/validate/python-restored-ci.log` and `python-restored-ci-tail.log`.

On 2026-10-30 the offline release build completed and staged its Python runtime.
The new executable passed native checks for in-process Python PID, a visible
and exposed Qt window, Qt UI-thread execution, a timer-delivered QAction,
document queries, application/Qt captures, native save and clean shutdown.
Evidence: `target/validate/python-release-final.log`,
`target/validate/python-release-smoke.log`, and
`target/turn-python-upstream-20261029-1845/native-python-qt.json`.

For future builds, run `scripts/build-python-background.cmd` directly in Windows.
Its independent hidden PowerShell process runs the release build offline with
four Cargo jobs and the existing private Cargo cache when available. It writes
`target/validate/release-background.log` and
`target/validate/release-background-status.json` (`running`, `passed`, or `failed`).
An ordinary chat disconnect does not require restarting a build launched by
the user outside the chat. A stale `running` record after an OS/process failure
must be checked against its PID and process start time. Re-running the launcher
reuses completed Cargo artifacts; a mutex prevents duplicate runner builds.

| Date | Change | Summary |
|---|---|---|
| 2026-10-29 | minor | Restore the existing Python/Qt integration after upstream 0.18; reconcile the manifest and callback macro. Strict workspace Clippy with Python passed; remaining verification pending. |
| 2026-10-30 | minor | Complete restored-tree CI, Python host tests, release build and native Python/Qt smoke; add an offline four-job background build runner and four-job Cargo default. |
| 2026-10-30 | minor | Add document-scoped object subscriptions with mixed ID/name selectors, exclusions, pause/resume/update and lifecycle-safe overflow handling. |

## Revision history

- 2026-11-07: NAMING.1 documents names at creation and file.place objectName; source checks only, compilation/tests pending.

- 2026-11-07: RASTER.1 adds resolve_objects and objects= to sync/async rasterize_region. Thirteen Python checks passed; Rust compilation/render checks pending.
