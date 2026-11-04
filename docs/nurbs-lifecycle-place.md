# NURBS selection, deletion and raster Place

Status: source changes prepared 2026-11-03; manual build/runtime validation pending.

Selecting an Areas container exits isolation of its source curves/faces. A regular
Selection-tool drag then moves the whole construction. Selecting an unrelated object
clears the previous Areas controls; the NURBS panel shows a neutral empty state when
there is no supported selection.

Deleting NURBS/Areas/Region/Debris constructions also removes their unused source
components and retained raster-resource objects. Sources needed by surviving
constructions are preserved and moved outside a deleted parent when necessary.
Deleting a source explicitly removes dependent constructions that cannot survive
without it. All changes belong to the deletion's Undo step. Image bytes retain the
normal document resource policy, since symbols/patterns can reference them outside
the visible tree. Shared area materials are adopted by surviving owners.

File → Place has **Fit** and **Clip** for a single raster (combined with neither
Replace nor Template):

- Fit preserves aspect ratio, matches the first selected object's width and centres
  the raster on it. With no selection it uses the page width and centre.
- Clip uses the first selected path/compound/text object as the new raster's clipping
  mask. With no selection it places normally. Fit and Clip can be combined.
- The selected target is captured before asynchronous loading; a changed/deleted
  target reports an error instead of silently using another object.

The same flags are available as `file.place {fit:true,clip:true,...}`.

Creating Areas from a clip group containing one supported closed contour and one
raster (or with that clipping contour selected) reuses the raster as the initial
fill at its existing transform. NURBS, circles and rectangles are supported masks.
The old clip wrapper is consumed, source pixels remain embedded, and Undo restores
the original clip group.

`scripts/build.ps1` builds with six jobs and logs all steps. `-Verify` follows the
current iteration (see `puppet-warp-methods.md`). The earlier lifecycle regression
remains available explicitly as `cargo test -p vectorcraft-engine --test nurbs_lifecycle_place`.
