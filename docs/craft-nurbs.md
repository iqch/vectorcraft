# craft-nurbs — VC.039 integration

> This is the first source-merged candidate; run the compiler checks before a release build. CN.002 passed its standalone Windows build and tests; the maintainer reports the tag published. The host integration has not been built. VC.037 remains the working baseline.

VectorCraft now consumes the shared [Craft NURBS repository](https://github.com/iqch/craft-nurbs), tag `v0.2.0` (CN.002). The five application packages `craft-nurbs`, `craft-nurbs-math`, `vectorcraft-geom`, `vectorcraft-color` and `vectorcraft-pathops` must all come from the same Git commit (CN.002, package version 0.22.0). Upstream `craft-svg` also uses separate legacy `vectorcraft-geom` and `vectorcraft-pathops` 0.18.0 packages pinned to storytold/vectorcraft revision `6b3a6b8788ebcb420d69449199cbdf323888d27e`. The lockfile validator permits precisely these extra identities, not arbitrary local or Git duplicates. Rust types from different package identities must not be mixed. The authoritative API contracts live in [docs/contracts](https://github.com/iqch/craft-nurbs/tree/v0.2.0/docs/contracts); host adapters and the document format stay here. The standalone CN.002 release build and 906 tests passed on Windows; one optional timing test was ignored. The VC.038 application source merge has no unresolved Git index conflicts; its build and behavior have not been verified.

## Public modules

| Module | Responsibility |
|---|---|
| `nurbs` / `NurbsPath` | Native control points, weights, degree, knot insertion, corner and periodic topology, pasted curves and evaluation. |
| `model` | Standalone `ObjectSet` (Serde schema version 1), stable opaque `NodeId`, `Curve`, `PathSource`, `Appearance`, `StrokeStyle`, and `RegionObject`. |
| `colored` | Native profiles, color, opacity, width, offset and strip geometry. `StrokeSource` adapts host styling. |
| `region` | Native two-curve alpha field, outline and mask; `Sources` resolves periodic curves. |
| `areas` | Native partitions, material links, raster assignment, stable face matching and rebuild. `AreaHost`, `AreaAppearance`, `RasterResource` adapt the host. |
| `sdf_meta` | Native SDF composition, signed distances, Pixar/RiBlobby kernel, contour extraction, color field and gradient mesh. `render` takes a source resolver. |
| `prepare` | Standalone prepared curve, region, area face and material rendering. |
| `raster` | Shared existing CPU quad scan conversion, gradient grid, standalone path/quad/mesh rendering and compositing. |

## Integration contract

Store native object data, not only the preview or a rendered bitmap. `ObjectSet` is an optional standalone envelope; VectorCraft continues to use its existing document format and uses the same native types through compatibility re-exports and generic host adapters. Schema 1 rejects unknown envelope versions. It is not a substitute for host-wide validation of links, ownership, resource availability, and object graphs. Areas and SDF Meta retain their derived IDs for legacy compatibility; hosts allocate stable IDs and manage derived children themselves. ID zero is reserved. Image resource keys are opaque; pixels are supplied by the host. `Appearance` is intentionally a minimal fill/stroke model. It does not serialize arbitrary VectorCraft effects or layers. The host owns animation, undo, transforms outside the object, blend modes, cache invalidation and resource lifetime.

Prepare on geometry/style revision changes; reuse prepared values between render requests. For Areas, resolve the source paths with `ObjectSet::area_inputs` or a host adapter, then call `areas::partition` with an `AreaHost`; it preserves the existing face/material matching algorithm. The host supplies unique IDs and external linked materials. `PreparedArea` rasterizes a face; `rasterize_area_material` additionally accepts an image sampler in source pixel coordinates. Host must apply face blend mode and draw any extra appearance layers. SDF Meta `render(&composition, resolver)` produces a contour and gradient grid in the composition's local frame. Include `composition.frame` in the raster view. The resolver can supply any valid closed vector contour in source coordinates; source paint is expressed in those same coordinates. Region `PreparedRegion` directly evaluates the alpha field, whereas VectorCraft still uses its existing cached mask adapter. No host-specific effects or pattern sampling are implicit in standalone rendering.

`raster::Request` uses a transform from object/source coordinates to global pixel coordinates, an integer global ROI origin, size and worker count. A scanline is a request with height 1. A tile is a rectangular request. The rasterizer adds a two-pixel halo; the returned pixels are tightly packed premultiplied display-sRGB RGBA8, with transparent background. Split requests exceeding 4 Mi pixels including halo. `Raster::rgba32f` is an expansion of the quantized bytes, not native float32 or linear RGB. A native high precision rendering backend and exact parity tests for large tiled/scanline renders are future work. Reuse the original VectorCraft draw function for color/mesh rendering so the host retains its existing ink conversion and compositing. The standalone renderer is not yet a full replacement for all VectorCraft appearance and image effects.

## Validation

From the repository root on Windows run `scripts\build\check-merge.cmd` first, then `scripts\build\build.cmd` after the compile-only check succeeds. The first invocation migrates the existing `Cargo.lock` using `cargo update --workspace`, verifies that all five package sources contain the same Git commit for `v0.2.0`, and builds with `--locked` and network access. The integration check stays online with `--locked` so it can fetch missing dependencies even after an interrupted first run. Subsequent release builds default to `--offline --locked`; if the cache is incomplete set `VECTORCRAFT_BUILD_ONLINE=1` for a retry. VC.039 removes three unused upstream egui patches and refreshes the existing lockfile once if their retired entries remain. Do not delete the existing lockfile or run an unrestricted `cargo update`. Commit the updated lockfile after successful resolution and validation. The tag must exist on GitHub. The Windows release script now requires the EXE icon resource to compile successfully.

Run `scripts\build\check-nurbs.cmd` for the host regression tests. Library tests run in the independent Craft NURBS repository (`scripts\build\check.cmd`). Check old documents containing colored strokes, Regions, linked area materials, pasted curves and SDF Meta visually, including edits and save/reopen. Test ROI vs full rendering on real examples before integrating into a production host.

## Removing retired copies

The workspace membership is explicit and the five old crate directories are excluded. ZIP overlays cannot remove files. These directories are no longer built by VectorCraft, even if they remain on disk. After a successful host build and tests, inspect `git status` for local changes and remove the retired tracked sources with:

```sh
git rm -r -- crates/craft-nurbs crates/craft-nurbs-math crates/geom crates/color crates/pathops
```

Do not force removal if Git reports local edits. Keep `crates/doc`, `crates/render` and `crates/engine` adapters. Untracked files are not removed by this command. All further shared library changes belong in the independent repository, with a new pinned Git version when the host is updated.
