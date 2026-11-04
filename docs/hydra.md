# Hydra USD image objects

The desktop Object > Hydra menu creates an image driven by an external USD stage. Select it and open Scene Settings to choose a camera, animation frame, renderer and pixel resolution. The View tab puts camera selection and numeric controls on the left, vertical pitch/roll/FOV sliders on the right, and yaw/zoom plus the optional camera path below the preview. The Scene and Renderer tab contains the USD path with Replace and Reload, renderer and resolution on one row, a frame slider and numeric field, native Hydra modes and the USD tree. Live updates coalesce changes and start at most once per250ms; slower renderers finish the current frame before applying the newest pending value. Cancel retains the previous image. Camera paths and available renderer delegates are discovered from the stage and installed runtime.

The object uses normal image transforms, opacity, blending and compositing with straight RGBA8 PNG pixels. Scene settings and the last image are saved with the document; the USD scene remains an external reference. Copying an object preserves both. Cached pixels display without a USD runtime. The helper keeps its process, stage and renderer alive between edits. Camera movement, frame, draw mode and USD session visibility update that existing scene. The viewport camera is authored only in the anonymous session layer. Reload rereads the USD; changing the external file does not trigger a watcher. Switching delegates rebuilds the renderer while retaining the stage. Results from an earlier configuration, another document or a deleted object are discarded.

## Native runtime

Rendering uses a separate C++17 UsdImagingGLEngine executable, `hydra-render.exe`, beside VectorCraft. There is no OpenUSD Python API or Usdviewq integration. The helper prevents SDK DLLs from entering the application's embedded CPython3.14 process, and rendering leaves the UI responsive. This first implementation targets Windows and OpenGL4.5 compatibility; the web application can display cached images but cannot run the helper.

Build using `scripts/build-hydra.cmd`. The installed SDK default is `C:/Program Files/Side Effects Software/Houdini 22.0.368` (USD26.5). Override `VECTORCRAFT_HYDRA_SDK` both when building and running to use a compatible SDK; this script uses its Houdini SDK directory layout and import libraries. The SDK's Python import libraries are transitive C++ link dependencies only: the helper never starts an interpreter. Do not redistribute vendor DLLs without the relevant licence.

The Hydra panel's Native runtime section changes the SDK directory and additional delegate plugin paths. Environment defaults are `VECTORCRAFT_HYDRA_SDK`, `VECTORCRAFT_HYDRA_PLUGIN_PATH` (semicolon separated on Windows), and optionally `VECTORCRAFT_HYDRA_HELPER`. Plugin binaries must match the SDK ABI. Storm is the tested delegate; additional renderers require their own compatible installed plugins and any licences they need. No commercial delegates are bundled. The core SDK plugin directory is enabled automatically; Houdini-specific DSO plugins are not.

Arnold loading diagnosis, 2026-10-31: the plugin-path field controls USD discovery, not DLL dependency lookup. `scripts/run-vectorcraft-htoa.cmd` launches the existing application with the locally installed HtoA package's `HTOA_ROOT`, `scripts/bin` and delegate directory. Keep the additional-plugin-path field empty to use the launcher's default, or point it to that HtoA `dso/usd_plugins` directory. The isolated `scripts/diagnose-hydra-htoa.ps1` performs one bounded delegate-initialization request, without rendering, and retains stdout, stderr and response JSON under `target/hydra-htoa-diagnostic-*`. With Houdini SDK 22.0.368 and HtoA 6.5.4.0 for 22.0.466, the helper returned `ok: true`, `HdArnoldRendererPlugin` and its renderer settings. This verifies loading only, not rendering the user's scene. Evidence: `target/hydra-htoa-diagnostic-20261031-050800/response.json`. The ordinary session log is `%TEMP%/vectorcraft-hydra-*/worker.log`; current session cleanup removes it, and the panel currently displays only the short error.

Jobs have bounded resolution (16 million pixels, at most16384 per side), samples, iteration count and timeout. Errors preserve the last good cache. Cancellation and timeout stop only the child process owned by that job. Untrusted automation sessions restricted by file roots cannot start native USD rendering because a stage may load dependencies beyond those roots.

## Commands

These commands are available through the existing host API/control channel. Rendering commands belong to the desktop host and return immediately; query `hydra.status` for completion. All regular engine access from Python stays synchronous.

| Command | Parameters / result |
| --- | --- |
| `hydra.new` | `{scene, spec?: {...}}`: create, select and render |
| `hydra.create` | `{spec: {scene, ...}, x?, y?, displayWidth?}`: create without rendering |
| `hydra.info` | `{id?}` → `{id, spec, stale, cached}` |
| `hydra.preview` | `{id?, values: {...}}`: coalesced live update, also refreshes panel draft |
| `hydra.set` | `{id?, values: {...}}`: change settings in one Undo step |
| `hydra.render`, `hydra.reload` | `{id?}`: render cached stage / explicitly reload USD and render |
| `hydra.inspectScene` | `{id?}`: discover cameras, delegates and frame range |
| `hydra.status` | `{}` → `{running, pending, message, sceneInfo, rendersStarted, lastLiveStart}` |
| `hydra.cancel`, `hydra.panel` | `{}`: cancel job / open controls |

`spec` fields: `scene`, `camera` (empty for free view), `renderer` (default `HdStormRendererPlugin`), `frame`, `width`, `height`, `yaw`, `pitch`, `roll`, `zoom`, `distance`, `target` ([x,y,z]), `fov`, `frameScene`, `samples`, `iterations`, `timeout` (seconds). Pixel resolution and document display size are independent. Applying a new cache preserves the object's document bounds.

Build/check/test checkpoints: `scripts/hydra-work.cmd -From check`, `-From test`, or `-From build`. Status/heartbeat and separate logs are in `target/hydra-work`. Four Cargo jobs and ThinLTO are used for the optimized application.

The optimized build also uses16 code generation units for the large engine and UI libraries, retaining optimization level3. Native readback regression: scripts/test-hydra-helper.py compares the same Storm material at opacity1 and0.5 and checks that straight RGB brightness stays unchanged; scripts/test-hydra.py exercises the actual application with an isolated profile and port.

Verified2026-10-30: native Storm alpha/brightness, camera/frame/free view, reload, cache retention on errors, cancellation, stale result rejection, native persistence, transparent region and white compositing, screenshot and clean exit. Engine focused tests2/2 and28-crate layering passed. Build vectorcraft_20261030_0727.exe. Other delegates and platform render workers remain unverified.


Updated2026-10-30: new fields are backward-compatible through serde defaults: roll0, zoom1, complexity1, drawMode smooth, cullStyle none, lighting/sceneMaterials/sceneLights true, showGuides false, showProxy/showRender true, excludedPaths [], rendererSettings {}. Pitch accepts -90..90 with a pole-safe camera basis; FOV accepts1 <= fov <180. Zoom is a distance multiplier (0.01..100), independent of FOV. Draw modes expose the eight native UsdImagingGL representations; complexity ranges1..2. Delegate settings are discovered from GetRendererSettingsList and keep their native scalar types. Samples is a samples-per-pixel target only for delegates that publish convergedSamplesPerPixel; Storm does not publish this setting in the tested SDK.

The tree is virtualized and searchable, with collapsible branches. Turning off a branch authors visibility=invisible in the stage's anonymous session layer. Reenabling it clears that override and restores the original authored visibility. Neither operation rewrites the USD file or reconstructs the render engine. Masks remain in the VectorCraft object across saves. The metadata tree is capped at20000 prims with a visible truncation notice.

Automated native checks: scripts/test-hydra-live.py verifies stable process/stage/engine generation, exact restored visibility pixels, yaw/pitch poles/roll/FOV/zoom, draw modes, and explicit disk reload. The application integration test also checks coalesced live updates and unchanged worker PID, plus the existing alpha/persistence/cancel tests.

Final verification2026-10-30: vectorcraft_20261030_1617.exe; GUI numeric controls form a vertical left column (the1605 prototype layout is superseded). The three right sliders and full-width bottom sliders were inspected. Automatic fitting disables manual distance/target; switching it off seeds the displayed camera position. Actual held mouse drag advanced render count38->41 with the same worker; actual USD-tree checkbox hid all test geometry. Final native application smoke passed and exited0. Evidence: target/hydra-work/smoke-live-final.log, smoke/held-drag.json, smoke/checkbox-result.json, smoke/app.png, smoke/app-scene-final.png and smoke/app-renderer-final.png.
