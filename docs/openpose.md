# Editable Pose objects

For hierarchy editing, ONNX extraction and Place > Find people, see
[Pose hierarchy and raster extraction](pose-rig-and-extraction.md).

## Create and edit

Use **Object > Pose > Create Pose** to place a neutral figure at the centre of
the first artboard. No drawing tool is needed. A raster selection does not run
inference at this stage.

Select the object and open its **Pose** section in Properties. The `dc-puppet.svg`
button activates **Edit Pose Tool**. This tool is also in the transform group of
the toolbox, beside Puppet Warp. Its floating Pose panel appears only while the
editor is active. The object's settings are also available in Properties.

- Drag a joint to rotate its bone and descendants; drag Root to move the figure.
- Ctrl-drag translates a branch; Alt-drag moves it along the incoming bone.
- Shift-click joints to extend/toggle the selection; dragging moves the selection.
- Delete/Backspace hides selected joints; it does not discard their coordinates.
- Restore a joint under **Отдельные суставы**, using its visibility checkbox.
  Its local X/Y values can be edited there as well.
- Escape cancels a canvas drag. A committed drag is one Undo step.
- Use Selection to move, scale or rotate the whole object.
- **Отразить** mirrors the figure and exchanges anatomical left/right points,
  including hands and conventional facial landmark pairs.

The neutral face and hands are schematic editable templates, not model output.
No IK or 3D inference is included. Raster recognition is available through the
native ONNX worker; see the extraction guide linked above.

## Settings and persistence

Choose **COCO-18** or **BODY_25**. Internally, body joints retain BODY_25 slots,
so switching schemas does not discard the extra points. Body, face, left/right
hands and feet can be toggled independently (feet require BODY_25).
Line width, joint radius and confidence threshold affect the generated artwork.
Labels are editor overlays and do not appear in exported images.

Hidden parts and joints remain in the native `.vectorcraft` file, along with
their confidence, coordinates, settings and the object's affine frame.
The visible skeleton consists of ordinary coloured vector paths and circles,
so regular rendering and vector exports work without a special raster renderer.

## Import and export

**Object > Pose > Import OpenPose JSON** accepts the OpenPose `people` layout:
body arrays with 18 or 25 `(x,y,confidence)` triplets, hands with 21, and faces
with 68 or 70. Missing arrays are supported; zero-confidence joints are absent.
Coordinates must be pixels, not normalized coordinates. Up to 64 people are
imported as separate Pose objects; several people are placed in a `Poses` group.

For COCO input, MidHip is estimated from the two hips when available and marked
as inferred. Additional points absent from the file are not invented.

**Export OpenPose JSON** exports selected Pose objects (including those in a
selected group). Coordinates are relative to the first artboard origin; its
width/height are included as `canvas_width`/`canvas_height`. Import places these
pixel coordinates relative to the current document's first artboard origin.
Different canvas sizes are not automatically rescaled.

Disabled parts/joints export as absent or zero-confidence points. Native files
retain their hidden data, whereas an OpenPose JSON round trip does not preserve
hidden coordinates or VectorCraft-specific styles.

The panel provides PNG export of selected poses on the first artboard, with
either a black or transparent background. Output is at most 4096 pixels on its
longest side, at no more than 72 ppi. These are OpenPose-style diagrams; inference
models and their mapping adapters are described in the extraction guide.

Reference for point layouts and JSON:
https://github.com/CMU-Perceptual-Computing-Lab/openpose/blob/master/doc/02_output.md

## Commands and manual build

Engine commands: `pose.create`, `pose.get`, `pose.set`, `pose.move`, `pose.gesture`, `pose.hide`,
`pose.mirror`, `pose.import`, `pose.export`. Their parameters are in the command
catalogue. UI commands: `pose.edit`, `pose.importFile`, `pose.exportFile`,
`pose.exportPNG`.

Run `./scripts/build.ps1` from the repository root. It retains logs, uses six
Cargo jobs and writes `target/release/vectorcraft.exe`. Optional `-Verify` runs
only the current focused regressions listed in `pose-rig-and-extraction.md`.
No automatic compilation or tests were run for this iteration; formatting and
PowerShell syntax were checked.

## Area colour drag correction in this iteration

The Area popover used `command.batch` inside a drag preview. A batch settles the
active interaction, so the next drag frame lost its preview session. The widget
now previews `nurbs.areas.fill` directly. That command can update colour and face
opacity together, keeping one live interaction until release and one Undo step.
