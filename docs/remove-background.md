# Remove Background

Select one or more raster objects, then open **Properties → Quick Actions → Remove Background**.
The button opens a separate window. Choose a model, processing device and CPU thread count,
then press **Apply**. Status and errors appear only inside this window.
Environment variables provide initial setting values; the window can override them for each run.
Missing model files are disabled in the dropdown.
Models are ordered by increasing `caps` (`cap` is also accepted), then by name.
**Refresh catalog** reloads the list and file availability. **Cancel** terminates only this operation.

The native Rust worker uses ONNX Runtime through `ort`. It loads the chosen model once,
processes the selected rasters sequentially, and exits. The editor does not retain the model
or ONNX Runtime in memory. Processing does not block canvas interaction.

The resulting PNG is embedded in the document. Original RGB, dimensions, object identity,
placement, opacity and blend mode are preserved; the mask multiplies existing pixel alpha.
All selected images are updated in one Undo step. Results are discarded if the active document
changes, or a source raster changes/disappears/becomes locked during processing.
For a generated NURBS Area raster, its backing material is updated too; regions sharing that
material share the result. Other image objects referencing the original bytes are unaffected.
Linked rasters become embedded; source files on disk are never overwritten.

## Models and environment

The catalog is `models/models.json` relative to the executable, with the current directory as
a fallback. Its `"remove background"` array contains `name`, `model`, `caps` (or `cap`), and
optional `rank`. Trailing commas are accepted. Model files are resolved beside this catalog
first, then in each directory of `VECTORCRAFT_MODELS_PATHS`, from left to right.

Set the variables before starting VectorCraft, for example in PowerShell:

```powershell
$env:VECTORCRAFT_MODELS_PATHS = 'C:\Projects\HF\hkai'
$env:VECTORCRAFT_MODELS_DEVICE = 'cpu'
$env:VECTORCRAFT_MODELS_THREADS = '6'
.\target\release\vectorcraft.exe
```

CPU is the default. `cuda` and `directml` require a compatible runtime with that provider,
plus its dependencies. Point `ORT_DYLIB_PATH` to its ONNX Runtime shared library.
An explicitly requested unavailable provider reports an error. The build script installs
the CPU runtime by default; it does not install GPU dependencies.

Supported profiles are single-image, float32 RGB NCHW models. Static model dimensions are
read from ONNX metadata. Dynamic dimensions default to 320 for U²-NetP and 1024 otherwise.
U²-NetP and IS-Net preprocessing is selected by filename; RMBG/BiRefNet use ImageNet normalization.
For other exports, catalog entries can explicitly set `profile` to `u2net`, `isnet` or `imagenet`.
`activation` can be `auto` (default), `sigmoid` or `none`: auto applies sigmoid when the output
is outside [0,1]; U²-NetP/IS-Net masks use min/max normalization. Exports producing logits that
happen to lie entirely within [0,1] need `activation: "sigmoid"`. The first output's first mask
is used. Other model architectures require a matching preprocessing/output adapter.

## Build and diagnostics

Run from the repository root (the script also resolves its paths correctly from another directory):

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build.ps1
```

The script uses six Cargo jobs, builds `target\release\vectorcraft.exe` and its worker,
copies the catalog, and downloads the pinned CPU ONNX Runtime 1.22.0 if no runtime is installed.
Model weights are not downloaded or copied. The first build requires network access for the
worker's Rust dependencies and runtime. Subsequent builds reuse the cached runtime.
`-Verify` runs the current iteration's focused regression (currently reopening Areas with large raster fills);
it does not rerun the established background-removal/Python suites.

Build logs and `result.txt` are under `target\build-<timestamp>`.
Worker diagnostics are in `%TEMP%\vectorcraft-remove-background-<pid>-<sequence>\worker.log`;
the UI and `image.removeBackground.status` report failures and their paths. Successful jobs
remove their duplicate input/output images, retaining the small request/log files. Failed or
cancelled jobs retain the files for diagnosis.

Automation uses `image.removeBackground {model?: catalog filename or display name}`,
`image.removeBackground.status {}`, and `image.removeBackground.cancel {}`.
This action is available in the native application, not the browser build.
