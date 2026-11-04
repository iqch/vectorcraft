# NURBS and pasted-curve panel

Creation closure (2026-11-02): automatic closure after the third control is used only until
the first explicit choice. `C` toggles and preserves that choice; Ctrl/Cmd-click requests
an open curve and preserves it after modifier release. A new curve starts in automatic mode again.

Toolbox icons (2026-11-02): creation uses `assets/icons/nurbs.svg`; editing uses `assets/icons/nurbs-edit.svg`. Both follow the light/dark theme colour.

## Closed pasted contours (2026-11-01)

The same selection workflow accepts periodic and legacy closed NURBS children.
Closed children project all controls with Debris point-cloud frames, retaining
tangential and normal offsets. Their parameter range is the min/max over all
bindings (shortest unwrapped span on a periodic base), not first/last endpoints.
They do not replace base intervals or participate in overlap rejection. Start/End,
Scale, canvas drag, rename and mute use the existing pasted controls.

Their closed subpaths use compound even-odd fill: a single inner contour is a hole;
overlapping/nested contours alternate fill by parity. Open pastes keep replacing
base intervals. Legacy straight closure is retained as an explicit clamped piece.
Native persistence keeps the full bindings/topology; no flattened replacement is
stored in place of the editable model.

Owner build script: `scripts/build-closed-pasted-nurbs_20261101_1755.ps1`, optional
`-Verify` runs only `nurbs_paste_closed`. Output `target/release/vectorcraft.exe`,
six jobs by default, persistent logs under `target/closed-pasted-build-*`.
Compilation/tests have not been executed by the agent.

## Pasted workflow (2026-11-01)

Canvas drag uses the same deferred-candidate rule as synchronous slider dragging.
The candidate projects onto the underlying base without pasted deformations, so
other pasted bumps do not pull it off its intended interval. Occupied candidates
leave the last valid preview in place; free candidates resume the same gesture.
`-VerifyDrag` in the build script runs only the new canvas-drag regression.

Select native NURBS in selection order: base first, then the open curves to paste.
Window > NURBS > Paste Selected NURBS consumes the pasted objects and retains the
base; one Undo restores the original objects. The legacy group API remains available.

Select a pasted row to edit Start, End and Scale live (parameter or length units).
Escape cancels a numeric gesture. The row checkbox is the enable/mute control;
Name + Rename changes a pasted name, retaining the binding and rejecting duplicate
names within its parent. Non-editable pasted control markers are small.

Ctrl+drag either range handle translates both handles with constant width. During
a synchronous drag into an occupied interval, the visible last valid range stays
put; the pointer continues defining a hidden candidate. Once the candidate is free,
it is applied and dragging continues. Releasing commits the last valid range.

Build: `scripts/build-pasted-nurbs-fix_20261101_1711.ps1`, six jobs by default,
output `target/release/vectorcraft.exe`, persistent logs and exit status under
`target/pasted-build-*`. Add `-Verify` for the new selection, rename and Ctrl-range
regressions. Compilation/tests are handed to the owner; they were not run by the agent.

## NURBS Region placement (2026-11-01)

Moving a Region now retains its own affine placement instead of refreshing back
to the linked curves' coordinates. Sources remain independently editable. Profile
and source edits rebuild the fill at its retained placement; native files retain
it too. Moving reuses the encoded alpha mask. Older files default to identity.

Focused regression: `crates/engine/tests/nurbs_region_move.rs` covers move previews,
mask reuse, Undo/Redo, profile rebuild, native save/load and legacy placement.
Execution is handed off to the owner through
`scripts/build-nurbs-region-fix_20261101_1607.ps1` (six Cargo jobs, persistent logs,
output `target/release/vectorcraft.exe`); no compilation was started by the agent.

Open **Window > NURBS**. The panel participates in the existing dock/floating-panel
system and its icon rail. Stage two adds UI; the same complete-model API remains usable.

## Adding a control vertex

1. Select the existing NURBS curve.
2. Activate **Edit NURBS Tool** (`nurbs`).
3. Hold **Ctrl** (Windows/Linux) or **Cmd** (macOS) and click on the curve near the desired insertion position.

The editor refines the curve at the nearest parameter while preserving its shape;
neighbouring control vertices may move. The new control vertex need not lie on the
visible curve. Short low-degree curves may gain extra controls when raised to cubic.
For a source inside NURBS Areas, first use its **Edit / Править** button in the panel.

2026-11-01 fix: the engine's generic Ctrl/Cmd temporary-selection gesture must not
take a press away from the NURBS editor. It previously started moving the object
instead of inserting a control vertex. The NURBS editor now keeps that gesture;
other tools retain their existing temporary-selection behaviour.

Focused regression `nurbs_ctrl_insert` passed: insertion with the Windows Ctrl
modifiers after Selection or Direct Selection, no object movement on mouse jitter,
shape preservation and one-step Undo. Release executable:
`target/release/vectorcraft_20261101_nurbs_insert.exe`; HtoA launcher:
`scripts/run-vectorcraft-nurbs-insert-htoa.cmd`. The already running executable was
not replaced or stopped. Further iterations are handed to the owner as logged
scripts with six Cargo jobs, without automatically launching long builds.

## Creating and naming

1. Draw and finish the NURBS curves. Name them in Layers as needed.
2. Make an ordinary group. The first NURBS in stored bottom-to-top order is the base.
3. Select the group and click **Paste NURBS from Group** in the NURBS panel.

Other object kinds remain in the group. Each pasted record inherits its source node's
name. Duplicate sibling names gain ` (2)`, ` (3)`, etc.; unnamed objects use `curve-ID`.
Names are bounded to 256 UTF-8 bytes. Old pasted records keep their saved names: consumed
source-node labels cannot be reconstructed retroactively.

## Selection and movement

The hierarchy lists the base and nested pasted curves. Selecting the base enables the
ordinary NURBS control editor. Selecting a pasted row switches that tool into pasted
selection mode; the selected contour is orange and the underlying parent is dashed.

Click another pasted contour to select it. Drag it along its parent's curve to translate
its interval. Mouse release commits one Undo step; Escape cancels the drag. Delete removes
the selected paste and restores its parent's interval. Selection is transient and bound
to the current document. Choosing the base row returns to control-vertex editing.

## Range strip and numeric settings

The strip exposes `0..1` for an open parent and `0..2` for a periodic parent. The first
turn is blue and the second orange, with the seam marked at `1`. A crossing interval such
as `[0.9,1.1]` can be moved continuously into `[1.1,1.3]` without jumping to the first turn.
Drag either white handle to change an endpoint, or drag between handles to translate the
interval. Shift-drag also translates a narrow interval. A strip drag is one Undo step;
Escape cancels it. Active intervals still cannot overlap, and a periodic interval must
remain shorter than a full turn. Invalid previews leave the last valid state intact.

Start/End may be shown in parameter or parent-local length units. Scale may be negative
or zero. Numeric fields are drafts: **Apply** commits them together as one Undo step;
**Reset** reloads the actual geometry. The selected contour is editable in its currently
posed parent frame, including nested length-bound curves after ancestor deformation.

## Duplicate and temporarily disable

Every pasted row has an activity checkbox; the selected paste also has **Enabled**.
Turning it off restores the parent interval while preserving the full source, name,
range, scale and nested records. Disabled records do not reserve an active interval.
Old files without this flag remain enabled by default.

**Duplicate** makes an independent copy, adds a unique name suffix and selects it.
The copy starts **disabled at the same interval** because active copies may not overlap.
Move it with the strip, fields or canvas, then enable it in a free interval. A selected
disabled copy can be picked and dragged even when it coincides with the original.
Duplication, enablement, removal and all parameter edits support native save/reopen
and Undo/Redo.

## API additions

- `nurbs.paste.update {id,name,enabled?: bool,u_range?,l_range?,scale?}` can toggle activity.
- `nurbs.paste.duplicate {id,name,newName?}` returns `{id,name,enabled:false}`.
- `nurbs.get` includes `enabled` in each direct pasted summary.
- The complete model stores optional `enabled`; missing means true. `nurbs.create` and
  `nurbs.update` continue to accept the entire hierarchy. UI edits of nested records use
  the complete-model route.

See [Pasted NURBS API](nurbs-pasted-api.md).

## Verified 2026-10-25

- All 97 geometry tests passed in direct Rust/LLVM verification.
- Targeted Cargo suites passed 43 tests: 12 engine, 25 geometry, 2 tools and 4 UI.
  UI tests include live nested length binding, hierarchy selection, periodic range-strip
  movement across the seam with one Undo and Escape, and C priority/repeat/non-Latin input.
- Native desktop build succeeded. Live UI checks exercised the group-conversion button,
  inherited Curve_1 name, Duplicate -> Curve_1 (2) disabled, selecting/moving the coincident
  disabled copy on the canvas, its row checkbox, and enabling it in a free interval.
- A native strip drag moved the original from [0.9,1.1] to approximately [1.0818,1.2818]
  while displaying the second turn continuously; one Undo restored [0.9,1.1].
- The original was disabled through its checkbox; native save/reopen retained both names,
  ranges and activity flags [false,true]. The isolated test application was closed.

Evidence: target/nurbs-panel-tests-final.log (engine/geom/tools; its first UI regression
failure was corrected), target/nurbs-panel-ui-tests.log (all four UI checks pass),
target/nurbs-panel-build.log, target/nurbs-panel-native-report.json and the
nurbs-panel-*.png native screenshots. Full workspace CI has not been run.

## 2026-10-26: separate creation/editing (source, native verification pending)

- **Create NURBS Tool** (`nurbsCreate`): clicks create a new curve regardless of existing selection. Enter/Escape finishes and selects **Edit NURBS Tool**; C closes the newly drawn curve periodically and selects editing. Already created vertices remain on finish.
- **Edit NURBS Tool** (`nurbs`): click a curve to select it; drag its control vertices. Empty clicks cannot create or append a curve. Existing weight, corner, refinement and Alt-double-click color gestures belong here. Pasted hierarchy selection uses this editor.
- Two separate toolbar buttons, using the existing curvature and direct-selection icons. The old `tool.select {tool:"nurbs"}` now means editing only; use `nurbsCreate` for creation. Geometry create/update APIs are unchanged.
- Colored control bands widened to three pixels around the seven-pixel selection marker, with light/dark halos. Color opacity does not hide editing markers.
- The small page-background swatch moved to the bottom left, immediately before Zoom. It changes the active artboard's view-only paper color through the existing color picker. Stroke caps/joins remain under **Stroke settings** in the NURBS panel.

Validation evidence for the preceding N7.3/N7.4 revision: `isolated-build_20261026_0331_fd065d82` check/test/build all exit 0, 59 filtered NURBS tests, 12 native UI checks; network restoration completed and no blocked events recorded. N7.5 formatting and Windows PowerShell syntax/plan checks pass; its build and native UI are not run yet.

## 2026-10-26: N7.5 verification follow-up

The first isolated N7.5 run (`isolated-build_20261026_0403_7c412cfc/run_20261026_020347`)
passed `check` but stopped during engine tests: the existing interactive creation test
still selected `nurbs`, which now edits only. Build and native UI stages did not run.
Restoration completed according to the isolation state and the user's STEP 3 output.

The regression now selects `nurbsCreate` for drawing and explicitly checks that Enter
switches to `nurbs` before testing drag/cancel, weights and history. The build runner
also prints the tails of both stdout and stderr on failure, so test assertion details
appear in the console rather than only in the saved stdout log.

Rust formatting/syntax, PowerShell parsing and the build runner's Windows PowerShell 5.1
`-Plan` mode passed. The corrected tests, desktop build and native UI still require a
new isolated Check-All run; no new runtime pass is claimed.

## 2026-10-26: linked NURBS region fills

The NURBS panel can construct a fill object from two selected periodic curves.
It has outer/inner source selectors, role swapping, source editing and a live
alpha-profile graph. Broken links render empty and have a warning in Layers.
See [NURBS regions](nurbs-region.md) for the exact distance rule, commands,
source-paint behavior and the raster-mask resolution bound.
