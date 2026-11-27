# Raster object filters

Updated 2026-11-07. Python selector checks: 13 passed. Rust render tests and application build are pending manual execution.

`vc.resolve_objects(layers=None, add=None, exclude=None, visible_only=True)`
returns a list accepted by `vc.rasterize_region(..., objects=objects)` and its
async counterpart. The list uses `#Root.Sub/Group.Object` paths and includes
required parent groups, without implicitly selecting their other children.

`layers`, `add` and `exclude` each accept one string or a list of strings.
Patterns support case-sensitive `*` and `?`; brackets are literal. Missing names
and repeated matches are harmless. Operations in each list run in order.

- `layers`: add matching layer paths and their nested layers; `-pattern` removes
  them. Layer paths include parent layer names separated by dots.
- `add`: add matching objects from any layer, including a matched group's subtree;
  `-pattern` removes matches from the computed set. Plain names do not need layer
  prefixes. `#Root.Sub/Pattern` restricts the search to that layer; `#Root.Sub`
  alone selects its objects. Use a layer wildcard to match several nested layers.
- `exclude`: build a separate exclusion set using the same object syntax;
  `-pattern` cancels an earlier exclusion. Subtract it after applying `layers` and
  `add`, then restore only parents required for the remaining objects.
- `visible_only=True` checks each object and all its ancestors. False ignores
  these visibility flags.

No arguments, or only `exclude`, starts from `layers='*'`. Supplying `add` without
`layers` starts from an empty set. An explicit `layers=[]` is also empty.

```python
import vectorcraft as vc

objects = vc.resolve_objects(layers=["*", "-References"], add=["#Extras/Logo"], exclude=["AREA", "Temp*"], visible_only=True)
png_bytes = vc.rasterize_region("AREA", width=1024, height=1024, objects=objects)
```

Without `objects`, or with `objects=None`, rasterization retains its existing
visible-art behavior. `objects=[]` is an empty transparent image. With a list,
membership controls visibility, so listed hidden objects and their structural
parents can render. Source visibility, selection and Undo history are unchanged.
Standard paint, opacity, blending and export rules remain in effect.

The engine accepts exact bare object names or the qualified paths returned by the
helper. A bare name matches every object with that name; a qualified path without
an ID also matches duplicates at that path. It does not expand globs or group
descendants: the helper expands those before rasterization. The existing boolean
`rasterize_region(..., exclude=True)` still hides the named region even if it was
listed. The helper's `exclude` is instead an object-selector argument.

Reserved characters in path segments are percent-escaped: `. / % # * ? @`, ASCII
controls and a leading minus. Empty names use `%EMPTY`. Ordinary selectors also
match raw display labels, so filenames such as `result.png` work directly. Use
the returned escaped path when a raw name is ambiguous with hierarchy syntax.
When full paths collide, the helper appends `@id` to distinguish the objects;
this prevents a visible match from also including a hidden duplicate. An existing
`@id` path remains valid if the other duplicate is removed. Recompute lists after
renames or hierarchy changes.

Clipping geometry remains available even when an unlisted clipping mask is needed
by selected art, but that mask does not contribute its own paint. Unlisted compound
members are removed from the render copy's combined geometry; clipping compounds
retain their full mask geometry. No renderer-wide behavior is changed.

Filtering is limited to 100000 tree nodes, depth 128, paths of 16384 UTF-8 bytes,
and a 16 MiB path/list budget. Each selector argument accepts at most 4096 patterns.

Run the normal six-job build with logs using `./scripts/build.ps1`.
`-RasterFilterTests` explicitly opts into the Python selector checks and focused
Rust render checks; it can compile test-profile dependencies. This feature needs
an executable build, not just `-PythonUiOnly`. No model or Qt tests are required.

## Revision history

- 2026-11-07: RASTER.1 adds selector preparation, exact raster whitelists and async
  forwarding; Python checks passed, Rust compilation/runtime verification pending.
