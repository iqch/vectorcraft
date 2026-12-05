# VectorCraft: editable procedural artwork and production workflow extensions

**Upstream discussion proposal — 2026-12-05**  
**Upstream:** [storytold/vectorcraft](https://github.com/storytold/vectorcraft)  
**Review branch:** [iqch/vectorcraft — proposal](https://github.com/iqch/vectorcraft/tree/proposal)  
**Reviewed snapshot:** [f627fe135fd0542a6958e539452c6a53b4259529](https://github.com/iqch/vectorcraft/tree/f627fe135fd0542a6958e539452c6a53b4259529)  
**Integration basis:** upstream main commit `1385fed88cb4651102a26c9a94b6f6283c96e35d`, whose workspace version is 0.25.1. This is not the official v0.25.1 tag. The later v0.25.2 release is planned separately and is not included in this snapshot.

## 1. Purpose of this discussion

We have been extending VectorCraft for illustration and digital production workflows: editable rational curves, procedural artwork that retains its sources, reusable geometry exchange, Python tools, and connections to animation, image processing and USD scenes.

The `proposal` branch is a working implementation offered for review and discussion. We would like to learn which capabilities are useful to the upstream project and how individual contributions should fit its architecture. We are not asking for a single merge of the whole fork or adoption of every optional runtime.

Existing upstream rendering, document storage, commands, Undo/Redo and UI facilities are reused throughout. The presence of a capability in this branch does not mean every underlying component originated in the fork. Exact contribution boundaries should be reviewed against the upstream revision chosen by the maintainers.

## 2. Feature overview

| Area | Available implementation in this branch | Intended workflow |
| --- | --- | --- |
| Native NURBS | Rational controls and weights, adaptive degree, corners, periodic topology, dedicated creation/edit tools and shape-preserving knot insertion | Edit authored curves without replacing their mathematical representation with a fixed Bézier approximation |
| Composed NURBS | Named pasted curves, editable parameter ranges, scale, enable/mute and retained topology | Build reusable local details along an editable base curve |
| Colored NURBS strokes | Per-control RGBA, RGB/HSV interpolation, graphical width, normal-offset and transverse-opacity profiles, parameter/length domains | Author variable-width, color-varying ribbons and strokes |
| Debris / artwork along a curve | Source-linked geometry and raster attachments, tangent/normal offsets, parameter remapping and compatible geometry phases | Deform decorative artwork along a path while retaining editable sources |
| NURBS Regions | Linked inner/outer curves and an editable distance-based alpha profile | Build controllable soft-edged fills and masks |
| NURBS Areas | Editable contour partitions, individual/shared materials and positioned raster fills | Divide an illustration into editable color or texture regions |
| SDF Meta compositions | Signed influence from closed contours, smooth field blending, generated vector contours and a color mesh | Create organic merged shapes while retaining source contours |
| Standard curve JSON | Save/load through the independent Craft NURBS `CurveFile` codec, registered commands and undoable import | Exchange authored curves between compatible tools without a second host-specific curve schema |
| Python extensibility | Optional embedded CPython, in-process host API, startup scripts, custom menus, Qt event integration and an interactive console | Add studio tools and document automation within the editor |
| Raster/metadata exchange and events | Exact-size region rendering, raster replacement, JSON metadata and document-scoped object subscriptions | Connect image-processing tools and react to document changes |
| AniCraft exchange | Update/copy/raw transfer modes, per-root source identity and group-as-symbol behavior | Reuse VectorCraft artwork in animation while preserving linked symbol workflows |
| Pose tools | Editable body/hand/face landmarks, hierarchy-aware manipulation, OpenPose JSON and optional raster extraction | Prepare pose references and editable control artwork |
| Puppet Warp | Basic, PBD and ARAP solvers sharing existing artwork, pins and interaction | Compare deformation behavior without changing tools or duplicating source artwork |
| Hydra USD objects | External USD stage, camera/frame controls, persistent native helper and cached document image | Compose vector artwork with a rendered scene reference |
| Remote UI sessions | Owned-process sessions, root UI frame delivery, stateful input and registered Qt-window composition | Embed access to the editor in a separately authenticated delivery system |

The sections below explain how to inspect these features. Optional worker-dependent features should be reviewed independently from the core editor.

## 3. Native NURBS and reusable geometry

Native curves retain control vertices, rational weights, knots, corners, topology and composed source curves. Display paths and raster caches are derived output. Editing the object transform does not replace the authored model.

The fork has separate creation and editing tools. Control insertion refines the nearest curve parameter while preserving geometry; a control vertex does not generally lie on the evaluated curve. A corner joins clamped spans, and short spans use the degree supported by their control count, up to cubic. The NURBS panel exposes curve settings and related procedural content.

**Suggested review:** create a native curve; adjust a rational weight; insert a control; compare the outline before/after insertion; toggle a corner or periodic state; transform the object; save/reopen and inspect Undo/Redo. `C` changes the closure choice during creation, with one toggle per key press.

**Composed curves:** paste selected NURBS onto a base through the NURBS panel. Named pasted records retain editable ranges, scale and enabled state. Open pastes replace base intervals; supported closed pasted contours use their documented fill/topology behavior. Inspect seam behavior and transforms rather than treating this as generic path union.

**Colored strokes:** enable colored stroke in the NURBS panel, assign different RGBA values to controls, and edit width/offset/opacity profiles. Profiles are distinct from the ordinary object opacity. Transverse opacity is across the stroke width; this snapshot does not claim the later library's length-opacity work. RGB refinement can preserve the rational color field; exact preservation of a nonlinear HSV field is not claimed. The special strip renderer does not implement every ordinary stroke appearance, such as all brush/dash/alignment combinations.

### Independent Craft NURBS library and JSON exchange

The geometry library is maintained independently at [iqch/craft-nurbs](https://github.com/iqch/craft-nurbs). This integration pins core and math to the same CN.007 revision, `6725f7c757ca7b991babccca46f86843fe1110eb`. VectorCraft retains its own geom/color/pathops packages and explicit host adapters. The host owns document identity, commands, Undo, resource lifetime and appearance integration.

The NURBS panel provides **Save Curve as JSON** and **Load Curve from JSON**, using the library's standard `CurveFile` representation (`craft-nurbs-curve`). Import validates data before committing, remaps file-local object references and creates one Undo operation. This is curve interchange, not a serialization of every VectorCraft document feature.

**Suggested review:** save a curve, load it into another document, inspect controls/weights/colors, undo and redo the import, and try malformed JSON. Keep the original document for comparison.

### Example: create a curve and round-trip its native JSON

Run this in the embedded Python console or a registered local script, with a document already open. The second curve is imported at the same location and initially overlaps the first.

```python
import vectorcraft as vc

curve = vc.execute("nurbs.create", {"name": "Review curve", "controls": [{"x": 40, "y": 160, "color": [1, 0.2, 0.1, 1]}, {"x": 180, "y": 30, "weight": 0.6, "color": [0.2, 0.8, 1, 0.7]}, {"x": 340, "y": 160, "color": [0.1, 0.2, 1, 1]}]})
encoded = vc.execute("nurbs.exportJSON", {"id": curve["id"]})
restored = vc.execute("nurbs.importJSON", {"json": encoded["json"]})
vc.log(f"Original: {curve['id']}; imported: {restored['id']}")
```

Per-control colors are authored data; enable the special colored-stroke mode to inspect their stroke appearance. This example does not automatically configure all paint/stroke options.

## 4. Procedural artwork with retained sources

### Debris and raster-on-path workflows

Select a base NURBS and source artwork, then use **Object > NURBS > Attach NURBS Debris**. The source remains linked and normally hidden. Geometry is reconstructed from curve-local tangent/normal bindings. The panel exposes range, scale, normal offset and phase blend, with direct access to source/base editing. Raster images can participate through their deformation mapping.

**Suggested review:** attach a small motif, deform the base, edit the source, change the parameter range, then switch Normal/Mute/Outline display. Add compatible source phases and vary Blend. These are geometry phases; arbitrary raster textures and paint stacks are not crossfaded between phases. Incompatible topology must be diagnosed rather than silently rebound.

### Regions

Create a Region from two periodic curves, edit its alpha profile and reshape either source. Its result uses ordinary object paint with a generated mask. The Region retains its own placement and does not need to destroy its source curves.

**Suggested review:** move the Region independently, edit its sources and profile, then save/reopen. Remove a source and check the broken-link state and recovery through Undo. The mask is a bounded raster approximation; it is not an infinite-resolution analytic blur.

### Areas

Create NURBS Areas from a closed base and dividing curves. The base can also be a supported closed vector contour or raster bounds. Edit the retained dividers, assign individual or linked materials, and use embedded images as clipped fills. Remembered raster placement prevents a split or reassignment from arbitrarily refitting familiar image content.

**Suggested review:** partition a simple shape, color two faces differently, assign one image to multiple faces, move its material transform, temporarily hide its image fill, edit a divider, then save/reopen. Check material identity and placement as faces change.

### SDF Meta

Select closed paths or native NURBS and create an SDF Meta composition. Adjust influence radius, threshold and positive/negative component weights. Sources remain editable; the generated output contains vector contours and a clipped native color mesh, including supported holes and islands.

The initial method uses a compact polynomial field kernel adapted to 2D contour distances. It is not an integration of a commercial renderer. Sampling/detail bounds affect precision; inspect topology and color transitions on representative artwork.

## 5. Python tools, Qt and event-driven workflows

Python is an optional desktop feature. The host exposes `import vectorcraft as vc`, a persistent interpreter, custom menu registration and document command access. Ordinary builds without the Python feature do not require CPython. The current integration uses the CPython 3.14 ABI; a Python-enabled executable needs its matching staged runtime and an available standard library. PySide6 is an additional dependency for Qt tools.

`VECTORCRAFT_SCRIPTS_DIR` is an ordered semicolon-separated list. Startup adds directories and runs `userSetup.py` once per canonical file, in order; a failing script is logged without suppressing later startup scripts. These are trusted local scripts with the user's permissions. Opening a document does not execute Python embedded in that document.

The interactive **Window > Python Console** retains session variables and history, captures output and expression results, and supports multiline input. It is an interactive REPL, not the separate multi-tab script editor being developed for AniCraft.

### Example: a small document-inspection menu

Place the following in a configured `userSetup.py`:

```python
import vectorcraft as vc

def inspect_document():
	vc.log(str(vc.get_document()))
	vc.log(str(vc.get_object_tree()))
	return

vc.add_menu("Pipeline Review", before="Help").add_item("Inspect active document", inspect_document)
```

The document/object dictionaries are snapshots; editing those dictionaries does not mutate the document. Mutations use registered engine commands and their validation/history path.

### Example: observe document changes

Register this with a document open, on a host tick such as a menu callback or console submission. Keep the returned handle to control delivery.

```python
import vectorcraft as vc

def report_changes(event):
	for change in event.get("changes", []):
		vc.log(str(change))
	return

review_subscription = vc.subscribe(report_changes, exclude=["Review output"])
# review_subscription.pause()
# review_subscription.resume()
# review_subscription.unsubscribe()
```

Subscriptions bind to a document identity. Include/exclude selectors accept IDs or exact names, and IDs are the stable choice across renaming. Notifications can be coalesced; they are not a durable command journal. Callback failures and causal feedback have explicit handling. This makes a practical basis for validation panels, dependent previews and pipeline tools.

### Raster exchange, metadata and Qt UI

`rasterize_region` renders a named object's bounds to exact pixel dimensions, optionally excluding it or filtering participating objects, without editing the document. `replace_raster` embeds replacement pixels while retaining the target identity and placement. PNG/QImage conversion keeps an owned buffer boundary. JSON metadata persists in native documents and participates in Undo.

**Suggested review:** create a named rectangular reference object and an image object; render the reference region; pass the PNG through an external operation; replace the image's pixels; undo; save/reopen and inspect metadata. Large synchronous operations can block the editor; optional queued APIs have cancellation and document-identity checks, not arbitrary instruction-level interruption.

Qt integration shares the application's event loop. Call `vc.qt_application()` before constructing Qt widgets; do not start a second `QApplication.exec()`. Use `vc.qt_callback` where needed to schedule native Qt signals on a host tick. Registered menus can contain native QMenus, and the host can show a pipeline status icon. QWidget docking into egui is not claimed.

## 6. VectorCraft → AniCraft artwork exchange

The registered `anicraft.sendSelection` commands send supported selected artwork to a running compatible AniCraft receiver. Modes are **update**, **copy** and **raw**. Per-root identity is based on the source document and node ID. A selected top-level group is transferred as one Graphic Symbol, including in raw mode; ungrouped raw roots can become editable shapes.

**Suggested review:** save a VectorCraft document, select a named group and send it in Update mode. Modify the group's artwork and send again; check the receiver's linked symbol and existing instances. Then compare Copy and Raw. The transfer uses supported SVG/embedded-image content and warnings; it is not a guarantee of native procedural/NURBS preservation across every export feature.

```python
import vectorcraft as vc

# Requires selected artwork and a compatible AniCraft control receiver.
result = vc.execute("anicraft.sendSelection", {"port": 7980, "mode": "update", "preservePosition": True})
vc.log(str(result))
```

## 7. Pose artwork and deformation

Pose objects retain body, hand and facial landmark data and generate ordinary vector artwork. Import/export supports the documented OpenPose JSON layouts. The editor uses an anatomical hierarchy: moving a parent affects its descendants; whole-object selection keeps the generated components together. It is forward kinematics, not an IK solver or 3D pose estimator.

**Suggested review:** create a default pose, rotate an arm branch, use free/length-constrained branch movement, mirror the pose, toggle hands/face, then JSON export/import and native save/reopen. Test whole-object transforms and Undo.

Optional image extraction uses an isolated ONNX worker with separately installed compatible detector/pose models. Extracted results become editable Pose objects; the original raster is retained. **Find people** can queue extraction after raster placement. Model availability, execution providers and result quality need their own acceptance checks.

Puppet Warp offers Basic, PBD and ARAP using the existing mesh, pins and rest artwork. Changing method recomputes from rest rather than stacking deformation previews. The method choice is per-document session state, not a new saved global preference. Contradictory pins can still cause folding; collision prevention is not provided.

**Suggested review:** apply the same two or three pins to a simple shape or raster, switch methods, rotate a pin, cancel a gesture and undo. Compare behavior on a disconnected unpinned component.

## 8. Optional native workers and remote delivery

### Remove Background

An isolated native ONNX worker processes selected rasters and returns alpha masks. The host preserves original RGB, dimensions, object identity and placement; selected images are updated together through Undo. Source files are not overwritten. Models are discovered through a catalog and search paths rather than bundled or silently downloaded as artwork dependencies.

**Suggested review:** with a compatible model installed, process a raster, cancel a second operation, undo the first and save/reopen. GPU providers require compatible external runtimes; availability and licensing remain separate from the editor source.

### Hydra USD image objects

Hydra objects combine saved settings and cached pixels with an external USD scene. Camera, frame, renderer settings and session visibility edits reuse a persistent helper/stage where possible. Reload is explicit. Native USD SDK libraries remain in a separate C++ helper process, outside embedded CPython. Cached images remain visible when the runtime is absent.

**Suggested review:** with a compatible Windows helper/runtime installed, create a USD object, select a camera, change frame, alter a prim's visibility and reload. Confirm the document remains responsive, a failed render retains the last good image, and save/reopen preserves the cache/settings. The documented Storm checks do not certify every renderer delegate or SDK combination.

### Remote UI sessions

The remote mode is intended for a delivery host that owns one VectorCraft process per session. It exposes root-client frames and versioned stateful input, with explicit reconnect/reset behavior. Registered PySide windows have a composition path. Authentication of browser users, routing, process ownership and isolation belong to the delivery host; this is not an OS sandbox or a standalone public web service.

Review process/session ownership, resize coordinates, held-input release, reconnection and Qt-window interaction separately from ordinary desktop editing. OS dialogs and unrelated desktop windows are outside the delivered root surface. The ordinary loopback control API and tokened remote session mode have different contracts and should not be conflated.

## 9. Source map for reviewers

All links below point to the reviewed snapshot, not a moving main branch.

| Area | Documentation / code entry points |
| --- | --- |
| NURBS workflow | [NURBS UI](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/nurbs-ui.md), [pasted model/API](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/nurbs-pasted-api.md), [host adapter](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/doc/src/nurbs_bridge.rs) |
| Colored strokes | [semantics and limitations](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/nurbs-color.md), [panel](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/ui-egui/src/panels/nurbs/color.rs) |
| Native JSON | [document codec](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/doc/src/nurbs_json.rs), [commands and regression](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/engine/src/cmd/nurbs_json.rs), [file dialog/buttons](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/ui-egui/src/panels/nurbs/json.rs) |
| Debris / Regions / Areas | [Debris](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/nurbs-debris.md), [Regions](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/nurbs-region.md), [Areas](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/nurbs-areas.md) |
| SDF Meta | [design/workflow](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/sdf-meta.md), [host implementation](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/doc/src/sdf_meta.rs) |
| Python and Qt | [Python API](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/python.md), [UI integration](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/python-ui.md), [bootstrap facade](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/ui-egui/src/python/bootstrap.py) |
| Raster filtering / subscriptions | [object filters](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/raster-object-filter.md), [Python events](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/ui-egui/src/python/events.rs) |
| AniCraft exchange | [registered commands and transfer](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/engine/src/cmd/anicraft_bridge.rs) |
| Pose | [OpenPose format/workflow](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/openpose.md), [hierarchy/extraction](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/pose-rig-and-extraction.md) |
| Puppet Warp | [methods](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/puppet-warp-methods.md), [solver dispatch](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/tools/src/distort/puppet_solver.rs) |
| ONNX image tools | [Remove Background](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/remove-background.md), [Pose extraction](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/ui-egui/src/pose_extract.rs) |
| Hydra | [runtime and commands](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/hydra.md), [desktop host](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/ui-egui/src/hydra.rs) |
| Remote sessions | [protocol/host integration](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/docs/remote-ui-session.md), [session implementation](https://github.com/iqch/vectorcraft/blob/f627fe135fd0542a6958e539452c6a53b4259529/crates/ui-egui/src/remote_session.rs) |

Some linked engineering notes retain older milestone dates, package pins and build instructions. Those historical statements do not supersede the current manifest or the verification summary below; in particular, the old CN.002 five-package integration instructions are not the current CN.007 host contract.

## 10. Verification and known boundaries

The integrated Windows/Python baseline completed the contributor-run final checks on December 4, 2026: workspace/all-target Clippy and compilation checks with Python, eight selected library test binaries, pathops integration, release compilation and Python runtime staging. The GUI run completed 109 sequential batches: **5,423 passed, 4 ignored, 5,427 listed cases**. Pathops integration reported **98 passed, 1 ignored**.

One explicitly excluded pathological case is `tests::placed_document::placed_eps_files_included_300_deep_open`. It is not counted as a passing test. This is a description of the actual local verification scope, not an upstream test-policy proposal.

The project owner subsequently launched the application and accepted an initial smoke check: the application did not show an immediate major regression. This is not comprehensive visual acceptance of all features. The publication tip `f627fe135fd0542a6958e539452c6a53b4259529` adds only removal/ignoring of two local launch scripts after the validated merge `cdca2afefc77b9111ba0d0751fa6039cc2bf4948`; the application sources were not rebuilt for that housekeeping commit.

No new application build, runtime demo or test run was performed to produce this document. Python snippets were checked for syntax and matched against the published API/command implementation; their execution in the reviewed application is still a reviewer exercise. Optional ONNX models, GPU providers, USD helpers/delegates, cross-application receivers, remote delivery hosts, macOS and WebAssembly are not all certified by the core Windows test run. Earlier feature-specific checks are documented in their respective guides and have narrower scope.

Further review should focus on authored-data compatibility, Undo/cancellation, source identity, native save/reopen, color/alpha behavior, render/export fidelity, platform support and separation of optional dependencies.

## 11. Proposed upstream collaboration

We would welcome feedback on which areas are worth preparing as focused contributions. A practical first review could cover either **native NURBS and standard JSON interchange** or **Python tool integration and object-change subscriptions**, followed by the retained-source procedural objects. Optional inference, USD and remote-delivery features can be reviewed as separate integration boundaries.

Questions for the maintainers:

1. Which capabilities align with the upstream roadmap, and which should remain optional extensions?
2. Which geometry, rendering or host abstractions should move into shared libraries under your preferred ownership and dependency policy?
3. What authored-data/versioning and export behavior would be required before accepting native procedural objects?
4. Which target revision, platforms, acceptance examples and test coverage should a first focused PR use?

We can split the work into reviewable feature changes, reconcile shared-library ownership and document format requirements, and adapt to the project's review standards. The published fork provides concrete behavior and source for that discussion; this document does not presume upstream acceptance.
