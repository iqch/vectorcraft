# Object names at creation

Status: source implementation, 2026-11-07; manual compilation and test execution pending.

New object creation commands accept an optional `name` and assign it inside the
same insertion transaction. No follow-up `object.setProps` or extra Undo step is
needed. Omitting `name`, or using null, preserves each command's previous default.
Names are stored verbatim, including Unicode and surrounding whitespace; duplicate
names are allowed. IDs remain the stable object identity. The limit is 65,536
UTF-8 bytes; non-string/non-null values are rejected before document edits.

| Commands | Name field |
|---|---|
| `shape.rectangle`, `shape.ellipse`, `shape.polygon`, `shape.star`, `shape.flare` | `name` |
| `shape.line`, `shape.spiral`, `shape.arc`, `shape.rectangularGrid`, `shape.polarGrid` | `name` |
| `path.create`, `text.create`, `nurbs.create` | `name` |
| `nurbs.region.create`, `nurbs.areas.create`, `sdf.meta.create` | `name` on the resulting root, not its source curves or generated members |
| `object.group`, `graph.create`, `dimension.create` | `name` on the group/root; graph and dimension text is unchanged |
| `pose.create`, `hydra.create`, `addon.pathtools.shape.create` | `name` |
| `object.slice.create` | `name` initializes the slice's export name (slices are separate metadata, not document nodes) |
| `file.place` | `objectName`, independently of the source file's `name`/`path` |

Existing creators that already support names, such as `nurbs.debris.create`,
retain their existing API. Commands that convert existing objects or create
relationships, such as mesh conversion or text threading, retain those objects'
names; this change does not introduce a rename side effect into them.

## Python examples

```python
import vectorcraft as vc

rectangle_id = vc.execute("shape.rectangle", {"name": "My Rectangle", "x": 100, "y": 100, "width": 300, "height": 200})["id"]
raster_id = vc.execute("file.place", {"path": r"C:\Images\replacement.png", "objectName": "Result", "link": False})["ids"][0]
```

For in-memory PNG data:

```python
import base64

raster_id = vc.execute("file.place", {"name": "empty.png", "objectName": "Result", "dataBase64": base64.b64encode(png_bytes).decode("ascii"), "link": False})["ids"][0]
```

`file.place.name` still identifies the source file and its format. It should have
the proper extension when placing bytes. `objectName` is only a document label;
it does not change the path, decoder, embedded image key or link metadata.
The result keeps `name` as the source filename and adds `objectName` for the
effective label of the returned root object.

The same field works with Fit, Clip, Replace, Template and the prepare/read/place
handoff. A clipped placement names the returned clipping group; the raster child
keeps the source filename and the clipping mask keeps its own name. Template
layers keep their existing source-based name, independently of the placed art.
Native files, Undo/Redo and copies carry the name as the ordinary node property.

## Verification and build

`crates/engine/src/tests/creation_names.rs` covers command metadata, primitive
and composite names, one-step Undo/Redo, group member preservation, file placement,
clipping, replacement, templates, asynchronous handoff, rejected input and defaults.
Inputs and PNG pixels are generated in code; Hydra tests only create the placeholder
and do not start a renderer or require a USD installation.

Normal build, six Cargo jobs with logs and exit codes:

```powershell
.\scripts\build.ps1
```

`-NameTests` explicitly opts into the focused engine tests before building. It
can compile test-profile dependencies; normal builds do not enable this option.
No Python, model or unrelated test suites are run by `-NameTests`.

## Revision history

- 2026-11-07: NAMING.1 adds name input to 23 creation commands and independent
  `objectName` to `file.place`; source formatting and script syntax checked.
  Compilation and runtime verification await the manual build.
