# Editable NURBS areas

2026-11-03: [selection/deletion and Place Fit/Clip](nurbs-lifecycle-place.md).
Areas can also start from a closed clipping contour with its one clipped raster,
retaining the raster's existing placement. Build and focused regressions are supplied
for manual execution; no full feature suite is rerun.

## Shape/raster bases and remembered placement (2026-11-02; manual build pending)

The first selected object is the base. Rectangles, ellipses and other single closed
Bezier contours convert to joined NURBS without changing their existing contour.
Open/multiple contours and non-contour groups are not valid bases. Other selected
objects must already be NURBS dividers. Conversion and area creation form one Undo step.

A raster base converts its transformed rectangular bounds to NURBS. Every resulting
part uses the original image at its original position, rotation, scale and pixel alpha;
the original object opacity/blend becomes the area's common opacity/blend. A hidden
document raster resource remains available after the original object becomes a curve.

Each area remembers raster assignments by image-content key: the fitted coordinate
frame and the user transform. Reassigning a known raster restores that placement,
including after temporarily disabling or completely removing its assignment. Splits
copy the complete history and retain the original fitted frame, so they crop the
same image rather than refitting it independently. These records also survive native saves.

The colour popover applies SV/hue pointer movement immediately. Its header keeps
the U8/linear value toggle and adjacent copy/pipette buttons; pipette uses `pipette.svg`.
The opacity slider remains below the colour controls. Focused checks are in
`nurbs_area_inputs`; `scripts/build.ps1 -Verify` runs only this increment's regression.

## Area fill controls (2026-11-02; manual build pending)

Each area row starts with a colour swatch. Its popover provides the colour picker,
an opacity slider, and a one-shot eyedropper that samples the fill colour of any
visible object (including gradient fills at the clicked point). Escape cancels sampling;
selection, navigation and the previous tool are preserved. The existing Copy/Link
eyedroppers still transfer area materials.

Hovering a divider row temporarily highlights its retained NURBS geometry on the canvas.
Assigned rasters retain the area's ordinary paint. **Временно отключить растр** shows
that paint while retaining the image and placement; **Включить растр** restores it.
**Убрать растровую заливку** removes the raster assignment and retains the paint.
Editing a colour while a raster is assigned updates its underlying ordinary paint.
Shared materials share these changes. Retained document raster resources remain available
for later reuse. Native files save the paint and raster-enabled state; older raster
records default to enabled with a white underlying paint.

Focused regression: `nurbs_area_raster_toggle` (toggle, placement, paint edits, Undo,
native save/load and legacy material defaults). `scripts/build.ps1 -Verify` runs only
this iteration's regression; compilation and interactive UI verification are left to the owner.

2026-11-02 creation fix (manual build pending): new NURBS are created beside an Areas object,
even when its base, generated faces or source groups remain isolated. Draw Behind/Inside
cannot silently insert a new NURBS into the generated tree. Use the panel's explicit
Add selected dividers action (`nurbs.areas.dividers {id,add:[...]}`) to make curves participate
in subdivision. Previously unregistered curves inside the same Areas object can also be
added explicitly; sources belonging to another Areas object still require release first.

Status: implemented, 2026-10-30; engine verified, final interactive UI smoke not rerun. Custom extension; parity scores are unchanged.

Select the base first (closed NURBS, single closed vector contour, or raster), then its dividing native NURBS contours, and choose Object > NURBS > Create NURBS Areas. Pasted curves do not participate.

The NURBS panel lists the base, dividers and generated areas. Edit retains the original NURBS. Add selected contours or remove a divider to change the partition. Open contours split an area when their connections form a boundary; closed contours can create interior areas and holes. Fills and source strokes are clipped to the base.

Each area starts with an independent material. Choose a colour or apply the current standard fill, including gradients and patterns. Load a raster or assign an existing image: it is embedded, fitted to cover the area and clipped to its outline. Each area fits the raster independently; shared materials reuse image content and the relative image transform, so distant areas remain filled. Raster translation is measured in image pixels; rotation and scale apply around the image centre. The imageTransform command matrix is relative to the per-area cover fit.

Eyedropper Copy creates an independent material. Link shares the source material, including between separate NURBS Areas objects. Editing a linked fill updates its users. Make unique detaches selected areas. Ctrl-click rows for multiple targets. Canvas picking is one-shot; Escape cancels and Space navigation keeps priority.

Source edits rebuild the partition. Interior anchors preserve identity; constrained matches are assigned first and ambiguous merges use the largest available intersection with old areas. Splits inherit the material and create a distinct copy unless the material was explicitly shared. Geometric correspondence is a heuristic when topology changes substantially. Undo/Redo restores the full object state.

Native files retain editable sources, materials and cached faces. Derived ordinary paths and clipped image groups allow existing renderers/exporters to draw the result. SVG export retains appearance; native files retain the editing model.

## Commands

| Command | Purpose |
|---|---|
| nurbs.areas.create | Create from base/divider IDs or selection |
| nurbs.areas.get | Read sources, faces and materials |
| nurbs.areas.at | Hit-test document coordinates |
| nurbs.areas.select | Select an area |
| nurbs.areas.dividers | Add/remove source IDs |
| nurbs.areas.fill | Set paint, placed image, raster path/base64 or image transform |
| nurbs.areas.sample | Copy/link a material |
| nurbs.areas.unique | Detach materials |
| nurbs.areas.pick | UI: arm select/copy/link or cancel |
| nurbs.areas.loadRaster | UI: choose and assign an image |

Engine commands use the existing automation, control and MCP surfaces. Exact parameter schemas are in the command registry. Python is optional.

Limits: 128 dividers, 512 areas, 8192 approximated input anchors, 65536 output anchors, 4096 materials per owner and 4096 ambiguous correspondence comparisons per rebuild. Raster inputs: 64 MiB per file, 96 MiB base64, 16 million decoded pixels, 16384 pixels per side. Excess complexity reports an error without applying the operation. Missing/open bases suspend output and expose a diagnostic until repaired or undone.

## Revision history

| Date | Change |
|---|---|
| 2026-10-30 | Initial implementation and command/UI contracts. |

## Verification — 2026-10-30

- 15 focused engine regressions passed, including partitioning, holes, pasted exclusion, source edits, large divider motion, copy/link/unique, raster alpha and clipping, distant shared raster fills, native/SVG round trips, duplicate IDs, owner deletion and rollback on invalid input.
- Desktop application check with the optional Python feature passed; web/WASM check passed. Layers, assets, brands, formatting and diff checks passed.
- Initial headless panel draw and raster-dialog cancellation passed. Canvas picking exposed an incorrect selection-tool ID, now fixed. The manual screenshot check exposed a missing accessible label, now fixed. An expensive repeat UI-test build was cancelled to prioritize the requested executable; final interaction tests and screenshots were not rerun. These fixes are included in the release executable.
- UI-only Clippy reported 15 existing diagnostics in properties.rs, hydra.rs and services.rs, with none in the new panel. Dependency Clippy also reported an existing automation.rs diagnostic; the new geometry diagnostic was fixed. No full CI pass is claimed.
- Release executable built successfully on 2026-10-30 at 22:03:42 Europe/Chisinau: `target/release/vectorcraft.exe` (131598848 bytes). The existing Python feature and runtime were retained; Python tests and unrelated suites were not repeated. An isolated startup check created a native window and closed normally with exit code 0. No commit was made in this step.
