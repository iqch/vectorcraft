# SDF Meta compositions

Implemented 2026-11-03. Build and behavioural tests are handed off for manual execution.

Select one or more closed paths, ellipses, rectangles or native NURBS curves, then
choose **Object > NURBS > Create SDF Meta Composition**. The NURBS panel also has
**Создать SDF Meta**. Open paths and raster images are not contour sources.

The composition keeps the original curves as editable components. Their ordinary
rendering is hidden inside an empty clipping group. The generated result consists
of closed vector contours and a clipped native gradient mesh, including holes
and disconnected islands; no raster fill or external renderer is used.

## Editing

Select the composition and open the **NURBS** panel. Its SDF Meta section provides:

- Component weights from -16 to +16. Positive weights add field strength;
  negative weights subtract it. Zero disables influence without losing the value's
  source. The checkbox temporarily excludes a component without changing its weight.
- **Править** selects the original component and activates NURBS Edit or Direct
  Selection. Its fill can be changed through the ordinary Properties/Fill panels.
  Editing the source geometry or positive fill updates the composition automatically.
- **Выбрать композицию** returns selection to the result.
- **Убрать** releases a component back into the document, preserving its geometry
  and appearance. The final component cannot be removed.
- Select the composition together with other closed paths, then use **Добавить
  выделенные контуры** to add them. New curves never join automatically.
- Influence radius, field threshold and contour detail (32–256 samples along the
  longest side). Detail rebuilds on slider release. Weight/radius changes preview
  during dragging and commit as one Undo step; Escape cancels the preview.
- Stroke colour and width. Ordinary stroke commands are also reflected onto the
  generated contour, including its full appearance settings. Opacity and blend
  mode of the composition behave like an ordinary group's settings.

Native NURBS use their authored curve, excluding debris and generated display
geometry. Other components use their closed path geometry; their strokes do not
contribute to the distance field.

## First method: Pixar / RiBlobby kernel

The reference is Pixar's [Blobby Implicit Surfaces, Application Note 31](https://renderman.jp/appnote.31.html).
Its compact polynomial is `f(r) = (1-r²)³` for `0 <= r <= 1`, zero outside support.
This implementation adapts that kernel to arbitrary 2D signed-distance contours;
it is not RenderMan's ellipsoid primitive evaluator or the RenderMan SDK.

For signed distance `d` (negative inside) and influence radius `h`:

```
r0 = sqrt(1 - cbrt(0.5))
r  = clamp(r0 + d/h, 0, 1)
F  = sum(weight_i * (1-r_i*r_i)^3)
```

The contour is `F = threshold`. With one unit-weight component and threshold 0.5,
the contour coincides with its source, within the sampling approximation.
Increasing radius extends the blending region. Raising the threshold generally
shrinks the result; raising positive weights expands it. An entirely negative or
disabled collection has no visible result. The method enum, serialization and
panel are ready for additional implementations; only Pixar is offered initially.

Fill is blended by normalized **positive** field contributions, in linear display
RGB with premultiplied alpha, then stored in working RGB. Negative components
never affect colour or opacity. Solid, linear, radial and freeform gradient fills
are supported; pattern fills must be expanded first. The colour mesh is sampled
separately from the contour, up to 24x24 patches.

## Persistence and cost

Sources, weights, settings, object placement, stroke and generated vector art are
saved in `.vectorcraft` documents. Undo/Redo restore the construction. Duplication
remaps references to the duplicated sources. Moving/rotating/scaling the complete
object keeps its composition frame, so future source edits retain the placement.
Deleting the construction removes owned components, retaining sources referenced
by surviving constructions under the existing dependency cleanup policy.

Unrelated edits reuse the generated geometry. Field sampling uses the existing
CPU worker policy (serial in WASM); component bounding boxes limit distance scans.
Limits are 64 components, 8192 combined flattened edges and a bounded sampling
budget. Excessively complex or invalid sources show a problem in the panel and
an empty derived result without preventing repair of the source.

## Commands and manual build

- `sdf.meta.create {ids?, weights?, radius?, threshold?, detail?, method?:"pixar"}`
- `sdf.meta.get {id?}`
- `sdf.meta.set {id?, components?, radius?, threshold?, detail?, method?, strokeColor?, strokeWidth?, name?, visible?}`
- `sdf.meta.components {id?, add?:[id...], remove?:[id...]}`

Each component is `{source: id, weight: number, enabled: bool}`. The set command
changes component settings; membership changes use the components command.

Run from the repository root:

```powershell
.\scripts\build.ps1 -Verify
```

Six Cargo jobs; logs and exit codes under `target/build-*`; executable
`target/release/vectorcraft.exe`. Optional verification runs only the new SDF Meta
field and engine tests: kernel calibration, merging, subtractive holes, colour
exclusion, raw NURBS sourcing, explicit membership, live updates, placement,
serialization, duplication, deletion and Undo. Existing Puppet/Python tests are
not rerun.
