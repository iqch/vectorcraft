# Python UI icons and owned windows

Updated 2026-11-08. Applies to the optional desktop Python integration, including
VectorCraft 0.21. No models or ONNX worker changes are required.

In a remote SESSION.1 instance, `parent_external_window_to_main` also registers
ordinary QWidget windows for interactive composition into the root frame. Normal
desktop ownership behavior is unchanged. See [remote QWidget composition](remote-ui-session.md#registered-pyside-qwidget-windows-2026-11-08)
for supported controls, limits, modeless-window requirements and manual checks.
Build this change with `scripts/build-remote-qt.ps1`; it stages the Python facade.

## Asset directory

Set `VECTORCRAFT_ASSETS` to one directory before launching VectorCraft:

```powershell
$env:VECTORCRAFT_ASSETS = 'C:\MyPipeline\assets'
```

Icons are resolved inside its `icons` subdirectory. An icon name without an
extension gets `.png`; use an explicit `.svg` for SVG. Names cannot contain a
directory. `vc.asset_icon_path("busy.svg")` returns the resolved existing file
path or raises an exception. Missing files are reported rather than silently
replaced. Without the variable, the host uses `assets` beside the executable,
then the repository's `assets` directory in a developer checkout.

Static PNG/SVG icons need no PySide6. Icons are loaded on assignment, rasterized
to at most 128 pixels per side and cached as textures; no file reads occur on
each UI frame. The limit is 4 MiB per file; decoded raster dimensions must be
at most 4096 by 4096. Existing menu-item glyphs and absolute image paths remain
supported for compatibility; new code should use asset names.

## Bottom-right indicator

`vc.status_icon` is a session-wide object, independent of document contents. It
is drawn at the right end of the existing horizontal hint bar above the FPS
readouts, only while that bar is visible. Its size follows the bar height.
Hint text reserves room for the icon and truncates when necessary. No extra
side panel is created and the dock/canvas width stays unchanged.

```python
import vectorcraft as vc

vc.status_icon.set("busy.svg", tooltip="Pipeline running")
vc.status_icon.set_color((80, 200, 120))
vc.status_icon.set_color(None)  # Restore original colors.
vc.status_icon.hide()
vc.status_icon.show()
vc.status_icon.clear()  # Hide and release the icon and animation renderer.
```

`set` accepts `color=None`, `monochrome=False` and `tooltip`; it has no size
parameter. `set_color` accepts RGB/RGBA integers in 0..255;
`set_color(None, monochrome=True)` uses the theme's text color. Recoloring uses
the rendered alpha mask, replacing all original colors rather than multiplying
them. `name`, `visible` and `running` are read-only Python properties.

For an SVG with embedded animation:

```python
vc.status_icon.set("busy.svg")
vc.status_icon.start()
vc.status_icon.stop()  # Keep the last displayed frame.
```

Animation is optional and requires installed `PySide6.QtSvg` with Qt 6.7+.
The host uses QSvgRenderer's supported SVG animation (not browser JavaScript
or arbitrary CSS). A static or unsupported animated SVG raises an exception
on `start`; its static native icon remains available. Original colors and
recoloring work on animated frames too. Hiding pauses frame generation;
showing resumes it if it was running. Changing/clearing the icon disposes of
the old renderer. Animation frames are capped at 30 fps and reuse textures.

Qt API reference: https://doc.qt.io/qt-6/qsvgrenderer.html

## Menu icons

Top-level menus, nested menus and action items accept the same name lookup.
By default icons retain their original colors. `monochrome=True` requests
the theme text color; `icon_color=(r, g, b[, a])` replaces every color with
the supplied color. `color` on an action item still controls its text only.

```python
menu = vc.add_menu("Pipeline", before="Help", icon="pipeline")
python_menu = vc.add_menu("Python Tools", before="Help", icon="🐍")
submenu = menu.add_menu("Publish", icon="publish.svg", monochrome=True)
submenu.add_item("Show log", vc.show_log, icon="log", icon_color=(80, 180, 255))
menu.set_icon("pipeline.svg", icon_color=(255, 160, 40))
vc.find_menu("File/Export").set_icon("export.svg")
```

`set_icon("")` removes a menu's icon. `vc.add_qmenu` and `Menu.add_qmenu`
also accept `icon`, `monochrome` and `icon_color`; a native QMenu's internal
QActions continue to use Qt's own icon API. These additions draw icons in the
in-window menu bar/popups, as with the existing custom Python menus.
Emoji, including variation selectors and joined sequences, are rendered as
glyphs rather than looked up as asset files, at all menu levels and on items.

## Attach a tool window to the editor

Call after obtaining the native handle of your top-level window:

```python
vc.qt_application()
# Create and retain your widget here.
winid = widget.winId()
vc.parent_external_window_to_main(winid)
widget.show()
```

On Windows this sets the main HWND as the window's owner using
`SetWindowLongPtrW(GWLP_HWNDPARENT)`. The tool remains a separate movable
window above its owner and follows its minimization; it is not a dock or a
child clipped into the canvas. No PySide6 import is needed for this Windows
operation. The handle must identify a top-level window in the VectorCraft
process. Invalid handles, child widgets and the main window itself are rejected.
Keep a Python reference to the tool widget for its intended lifetime.

Windows Qt windows are tracked without wrapping the main winit HWND in a foreign
QWindow or making it a Qt transient parent. A Qt event filter clears the native
owner before Close/Hide; destruction removes the tracking entry. After Qt posted
events and deferred deletions, the host restores ownership for surviving visible
windows, including a repeated show or recreated HWND. If a close is rejected by
the widget, the still-visible window regains its owner on the next host tick.
This avoids tying the main-window wrapper's lifetime and activation to a closing
Qt tool window. No Qt event loop is started by the attachment API.

On X11, same-process Qt windows use `QWindow.setTransientParent` with the main
window's native ID. Platforms without an exposed compatible window ID report
an explicit unsupported-platform error. Wayland and macOS are not implemented.

Windows ownership reference:
https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowlongptrw

All mutation calls belong in startup/menu callbacks or `vc.qt_callback` handlers,
on the UI thread. They do not change the document or add Undo steps.

## Manual build

From the repository root:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build.ps1
```

The script defaults to six Cargo jobs, builds only the editor with Python,
refreshes `vectorcraft_bootstrap.py` and the Python runtime staging, and retains
per-step logs plus `result.txt` under `target/build-<timestamp>`. The executable
is `target/release/vectorcraft.exe`. Existing ONNX workers/models are untouched.
`-Verify` additionally runs the lightweight Python UI facade checks. Rust UI
tests require explicit `-RustTests`: they compile a separate test-profile
dependency graph, cannot reuse release artifacts and can require substantial
time and memory. No full workspace CI is run by this script.

For Python-facade-only fixes, close VectorCraft, run
`./scripts/build.ps1 -PythonUiOnly`, then launch it again. This copies only
`vectorcraft_bootstrap.py` beside the release executable and records logs/exit
status; it does not invoke Cargo or replace runtime DLLs. The embedded fallback
source is refreshed by the next normal executable build.

For optional Qt integration checks only (animated SVG frames and Windows window
ownership before/after show and window-flag changes), run `python scripts/tests/python_ui.py --qt` with the configured
Python installation. These checks do not start VectorCraft or process models.

## Revision history

- 2026-11-06: Windows attachment no longer creates a foreign Qt wrapper for the
  main window. Detach before Close/Hide, restore after show/recreation, and remove
  destroyed windows from tracking. Five Python/Qt tests passed, including close,
  native WM_CLOSE and deleteLater against a non-Qt HWND. The reported freeze was
  not reproduced in this standalone harness; in-application confirmation remains
  necessary. Added `-PythonUiOnly` update mode with no compilation.
- 2026-11-05: Moved the indicator into the existing hint bar and removed the extra side rail.
  Formatting checked; Rust placement regression and visual review await the manual build.
- 2026-11-05: Fixed indicator sizing, emoji menu
  icons, and persistent Qt window ownership. Four Python/Qt checks passed;
  Rust regression checks and application visual review await the manual build.
