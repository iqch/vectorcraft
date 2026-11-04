# Pose hierarchy and raster extraction

## Selection and editing

Pose is now an atomic procedural object. Selection and Direct Selection cannot
scatter its generated paths; selecting a component selects the Pose owner.
The owner can be moved, rotated and scaled normally. This also handles older
documents whose Pose groups were stored outside a layer.

Edit Pose uses an anatomical parent hierarchy: pelvis/root, torso, head,
shoulders, arms, hips and legs. Hands follow their wrists; fingers form chains
from the hand root. Facial landmarks follow the head. Hidden parts still follow
their parents so enabling them later preserves the pose.

- **Drag** rotates the bone about its parent and transforms its descendants.
- **Root drag** translates the complete figure. The virtual pelvis root is shown
  in the editor even when COCO-18 hides it in exported artwork.
- **Ctrl-drag** freely translates the selected branch and its descendants.
- **Alt-drag** translates it along the incoming bone, changing that bone's length.
- **Shift** adds/removes joints from the selection. A branch selected alongside
  one of its descendants is transformed only once.

All gestures start from the interaction snapshot, support Escape cancellation
and produce one Undo step. Numeric joint coordinates also move the descendants.
This is forward kinematics, not IK.

## Extracting Pose

Use **Object > Pose > Extract Pose from Raster**, the **Extract Pose…** Quick
Action on an image, or **Extract Pose from Image File** in the same menu.
Choose a pose model, detector, device and thread count. CPU and six threads are
the defaults unless `VECTORCRAFT_MODELS_DEVICE` / `VECTORCRAFT_MODELS_THREADS`
override them. Whole-image mode bypasses detection for a tightly cropped single
person.

`models/models.json` contains `"openpose":"openpose"`. Model discovery searches
that directory beside the catalog, then under roots in the semicolon-separated
`VECTORCRAFT_MODELS_PATHS`, including model subdirectories. With the current
configuration this is `C:\AI\models\openpose`. Keep each model's `end2end.onnx`,
`detail.json` and `pipeline.json` together. The installed YOLOX-nano detector and
RTMPose-t / DWPose-t / DWPose-s extractors are supported.

The worker executes deployed YOLOX `dets`/`labels`, then SimCC pose models with
17 or 133 landmarks. Body points are mapped into BODY_25, with neck and pelvis
derived from shoulders/hips; whole-body output also supplies feet, a 68-point
face and two 21-point hands. Body-only models do not invent hands or a face.
The original raster is never changed. Existing images retain their exact pixel
placement mapping; file-only extraction is fitted into the first artboard.

Inference runs in the renamed **onnx-worker.exe**, shared with Remove Background.
Only one native inference operation runs at a time. Detector and pose sessions
are loaded sequentially and released before worker exit. Large inputs are reduced
to at most 2048 pixels on the longer side for inference; output coordinates map
back to source pixels. Transparent images are composited over white for inference.

Results become independent editable Pose objects. Several people are grouped.
The dialog supports cancellation and shows the worker log directory. Logs and
result JSON are retained for diagnosis. A changed source raster is not silently
used with an outdated result.

## Place: Find people

Enable **Find people** in File > Place. After each new raster is actually placed,
the application queues detection and pose extraction using the current extractor
settings (DWPose-t + the discovered detector initially). Fit and Clip still apply.
The flag follows background reads and each image of a multi-file place cursor.
It is disabled for template placement and in the web build.

Automatic results preserve the active tool, selection and isolation scope, so
processing one image does not interrupt placing the remaining files. New images
are processed sequentially; closed documents are removed from the queue. Cancel
stops the owned worker and clears pending automatic extractions.

## Build and focused checks

Run `./scripts/build.ps1` from the repository root. It builds with six Cargo jobs,
retains logs and writes `target/release/vectorcraft.exe` and
`target/release/onnx-worker.exe`. The standalone worker source/cache directories
retain their previous names to reuse already compiled ONNX dependencies.

Optional `-Verify` runs only `pose_rig`, the new Find people / clipped Place
regression, and the worker's new pose mapping tests. No automatic compilation,
tests or model inference were run during this edit; Rust formatting, patch
whitespace and PowerShell parsing were checked. Actual model inference is to be
checked in the newly built application.
