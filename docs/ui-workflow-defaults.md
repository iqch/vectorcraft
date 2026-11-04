# View, document defaults and NURBS Areas — 2026-11-01

## Creation, region transparency and raster resources — 2026-11-02

Alt+drag on an editable vertex varies its weight (corner weights stay locked).
Alt+drag away from vertices rotates the object. C toggles closure during creation
without ending the creation tool. Creation markers are small, solid, without the
color halos used for editing.

Divider sources retain their editable NURBS model but have no painted/outline path;
only tool handles are shown. Region outlines are derived from the clipped partition,
not the untrimmed source curves. Releasing a divider restores its ordinary path.

An owner opacity slider controls the complete Areas object. Each region has separate
fill opacity and blend mode, stored with its face and preserved through rebuilds,
native save/load and eyedropper copies; these do not attenuate its common stroke.
Raster offset/rotation/scale preview live from a fixed origin, with one Undo per
gesture and Escape to cancel.

The raster dropdown always starts with Load from disk and a separator. Selecting a
raster applies it immediately. Used images are retained as hidden `Fill raster: …`
source objects, with embedded pixels; replacing a fill does not discard its source.
The dropdown prefers these stable source ids over disposable generated image ids.

`scripts/build.ps1 -Verify` now runs only `nurbs_area_presentation`. Compilation and
runtime tests are left to the owner's script; no build was started by the agent.

## NURBS editor gestures and area boundary — 2026-11-02

Double-click a native NURBS to select it for editing, including while another
curve is active. Control vertices keep their ordinary drag behavior. Drag away
from a control moves the selected curve. Alt+drag rotates the whole curve about
the press point: nothing rotates until the pointer reaches 15 screen pixels;
that direction establishes zero rotation. Ctrl+click still refines the curve.
Weights remain editable with [ and ]; Alt+double-click keeps the color dialog.
Whole-object gestures preview atomically, Escape cancels and release commits.

The area base is drawn outside the source clip, preserving the full boundary
stroke; divider strokes remain clipped. Older source layouts migrate on refresh.
The base-editor row is framed separately. In area immersion/isolation, double-click
outside all regions to select the base with the NURBS editor.

`scripts/build.ps1 -Verify` now targets only `nurbs_edit_gestures`. The UI helper
regression is `immersed_double_click_outside_opens_base_editor`; neither compilation
nor runtime tests were run by the agent for this change.

The status bar accepts arbitrary view angles from -180 to +180 degrees. The arrow
opens a horizontal slider with magnets within 3 degrees of each 45-degree stop;
typing in the numeric field remains unsnapped. Exact stop buttons are available.

New Document reads `VECTORCRAFT_DEFAULT_COLOR_MODE` (`rgb` or `cmyk`) and
`VECTORCRAFT_DEFAULT_CANVAS_COLOR` (e.g. `#303030`). Invalid environment values are
ignored. They supply the initial preset defaults; explicit dialog edits/file.new
parameters take priority. The paper color is shown on preset cards, editable in
New Document and saved on each created artboard; it does not add a painted object
or change export backgrounds. Restart the app after changing its inherited environment.

The NURBS creation tool makes the curve periodic after the third point by default.
Holding Ctrl when adding a point keeps/turns the curve open. Later points without
Ctrl close it again. Ctrl is owned by the creation tool, not temporary Selection.

NURBS Areas can display saved individual materials or one common area color.
Changing the common fill does not change region materials. A common stroke stack
is inherited by every source boundary, including new dividers. Standard owner
Fill/Stroke commands feed the common style; the owner itself stays unpainted so
its appearance cannot cover its contents. Panel color and width controls preview
live; one gesture is one Undo and Escape cancels.

The owner and selected region have editable names/visibility. A hidden owner stays
available through the panel's remembered target. Hover a region row to flash its
outline for 0.8 seconds without changing selection.

`scripts/build.ps1` builds `target/release/vectorcraft.exe` with six jobs by default.
It retains logs and exit status under `target/build-*`. `-Verify` adds only
`crates/engine/tests/ui_workflow_defaults.rs` (paper color, NURBS creation modifiers,
common versus individual fills, stroke inheritance, visibility/name persistence).
Compilation and runtime/UI checks are handed off to the owner, not run by the agent.
