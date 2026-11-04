# Reopening Areas with large raster fills

An Areas object created from a raster could retain a 6000 x 4000 image (24 MP),
but the Areas deserializer rejected raster materials above 16 MP. The application
therefore saved a document it could not reopen. Assigning an existing raster
also had that separate, inconsistent limit.

Areas now use the ordinary document raster decoder's RGBA memory budget for
dimension validation. Creation, reassignment and deserialization share the same
dimension predicate. Raster data and transforms are unchanged. Previously saved
documents within that budget reopen without migration or resaving.

The reported case was located in the recent `lionfish.vectorcraft` document:
Areas node 81, six regions and six references to a 6000 x 4000 raster. The source
file was inspected read-only and was not modified or included in the repository.

Manual build: `./scripts/build.ps1`. Optional `-Verify` follows the current
iteration (see `openpose.md`). The `large_raster_areas_reopen` regression tests creation from a 24 MP raster,
disabled raster fill persistence, placement history and reassignment round trips.
The regression uses a small encoded proxy to avoid allocating large pixel arrays.
Rust formatting and PowerShell syntax were checked; compilation and the new
regression remain for the owner's manual run.
