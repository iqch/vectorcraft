# Puppet Warp methods

While Puppet Warp is active, its floating panel offers Basic, PBD and ARAP.
The choice belongs to the current open document, survives tool and document-tab
switches, and is discarded when that document closes. It is not a global
preference or a saved file property. Changes are disabled during an active
gesture. Switching methods immediately recalculates existing pins from the
stored rest artwork; it does not wait for the next drag or stack deformations.
The method choice itself is session state; a resulting artwork change is undoable.

The methods now have separate numerical implementations:

- **Basic** retains the existing two-step similarity / scale-adjustment solver.
- **PBD** projects edge-length, signed triangle-area and barycentric pin
  constraints. Alternating edge sweeps reduce directional bias; attachments take
  priority over shape preservation. Up to 120 rounds, with early convergence.
- **ARAP** alternates optimal 2D rotations at mesh vertices with a global
  Laplacian solve, using positive uniform edge weights and stiff barycentric
  attachments. Its banded Cholesky factorization is reused for both axes and all
  local/global rounds (up to 40, with early convergence).

ARAP and PBD use softer shape terms on triangles containing pins. Held pin
rotations are soft orientation hints rather than three hard attachments that
can lock a coarse triangle into a rigid patch. Basic retains its legacy binding
and numerical behaviour for comparison.

When two or more real pins share a triangle, ARAP/PBD attach them to their nearest
rest-triangle side, retaining an absolute signed normal offset as that side
turns. The offset no longer scales with the opposite vertex's altitude. This
deliberately lets a crowded pin move relative to its former barycentric material
point. The chosen side is kept stable, rather than switching between edges during
a drag. Contradictory pins can still stretch or fold a coarse mesh; this is not a
collision or inversion prevention system.

Both new methods start from a component-local rigid fit, support pin rotations,
and leave disconnected components without pins unchanged. Calculations always
start from the stored rest shape, so repeated previews do not accumulate drift.
Severe or contradictory pin constraints may still cause folding; neither method
includes collision handling or guarantees an injective mapping.

The current sibling PhotoCraft source (`crates/algo/src/puppet.rs`) already uses
per-triangle ARAP, not the earlier PBD implementation. PBD here is a fresh static
implementation, rather than a byte-for-byte port of that unavailable version.
The ARAP implementation is independent as well; no CGAL code, native library,
new dependency or additional license requirement is introduced.

Algorithm references:

- Müller et al., [Position Based Dynamics (2006)](https://matthias-research.github.io/pages/publications/posBasedDyn.pdf).
- Sorkine and Alexa, [As-Rigid-As-Possible Surface Modeling (2007)](https://igl.ethz.ch/projects/ARAP/arap_web.pdf).

`crates/tools/src/distort/puppet_solver.rs` owns method dispatch. Mesh construction,
pins, rest shapes and mapping between the mesh and artwork remain shared. Tool
overlays, inverse picking and engine commands use the same selected solver.

Commands:

- `object.puppetWarp.method {}` reads the document's method.
- `object.puppetWarp.method {"method":"PBD"}` changes it.
- `object.puppetWarp` and `object.puppetWarp.pins` accept an optional `method`
  override; otherwise they use the document's choice. Pin queries return the
  method so a subsequent command can reproduce that calculation.

## Pin controls and mesh detail

The floating panel has a **Mesh detail** slider: 8–48 divisions along the mesh's
longest side (default 20). Rebuilding happens on release, from the original rest
artwork, preserving pins and their birth positions. Mesh density is retained with
the current pin set and restored by Undo/Redo. More detail increases solver cost.

- Hover a pin to highlight it.
- Shift-click pins to add/remove them from the selection. Drag any selected pin
  to move the selected set; **Select All Pins** remains in the control bar.
- Alt-drag **near**, rather than on, a selected pin to rotate the selection.
  Multiple pins rotate about their centroid, including each pin's held rotation.
- Ctrl-click directly on a pin to permanently return it to its birth position
  and clear its held rotation (one undoable edit).
- Alt-press directly on a pin to preview that return while the mouse is held.
  Release, Escape or tool deactivation restores the exact previous snapshot,
  including rotations, without adding an undo step.
- **Reset** returns selected pins to their rest-mesh bindings and clears their
  rotations; with no selected pins it restores all pins and the exact original
  artwork. Resetting only a subset can leave deformation caused by other pins.

Birth positions are the document-space positions where pins were created, not
their inverse-mapped rest-mesh bindings. Thus a pin created after deformation
returns to its actual creation position. These are session editing data, like
the existing Puppet pins; they are not saved in artwork files.
Ctrl/Alt continue to use these birth positions. Reset instead uses the rest
positions: a pin born on an already deformed shape cannot both return to that
birth position and guarantee an undeformed mesh.

`object.puppetWarp.pins` returns `births` and `resolution`; `object.puppetWarp`
accepts these fields too. `object.puppetWarp.reset {"indices":[0,2]}` resets a
subset; omitted/empty indices resets all pins.

Manual build from the repository root: `./scripts/build.ps1`. Six Cargo jobs,
logs in `target/build-*`, executable `target/release/vectorcraft.exe`.
Optional `-Verify` runs only this iteration's `puppet_revision_` tool tests and
`puppet_revisions` engine integration tests: flexible pin triangles, crowded-pin
side offsets, immediate method recalculation and exact Reset after adding a pin
to deformed art. Previously verified controls and solver tests are not rerun.
Compilation and tests are left for the owner's manual run. Logs and exit codes
are retained in the build directory.
