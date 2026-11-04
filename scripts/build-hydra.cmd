@echo off
setlocal
where cl.exe >nul 2>&1
if errorlevel 1 (
    echo Run this script from an x64 Visual Studio Developer Command Prompt.
    exit /b 1
)
if not defined VECTORCRAFT_HYDRA_SDK (
    echo Set VECTORCRAFT_HYDRA_SDK to the Houdini SDK installation directory.
    exit /b 1
)
set "HYDRA_SDK=%VECTORCRAFT_HYDRA_SDK%"
cd /d "%~dp0.."
if not exist target\hydra-work mkdir target\hydra-work
if not exist target\release mkdir target\release
cl /nologo /O2 /MP4 /MD /EHsc /std:c++17 /bigobj /DNDEBUG /DTBB_USE_DEBUG=0 /I"%HYDRA_SDK%\toolkit\include" /I"%HYDRA_SDK%\python313\include" native\hydra-render\main.cpp /Fo:target\hydra-work\main.obj /Fe:target\release\hydra-render.exe /link /LIBPATH:"%HYDRA_SDK%\custom\houdini\dsolib" libpxr_usdImagingGL.lib libpxr_usd.lib libpxr_usdGeom.lib libpxr_sdf.lib libpxr_tf.lib libpxr_gf.lib libpxr_js.lib libpxr_vt.lib libpxr_glf.lib libpxr_garch.lib libpxr_hd.lib libpxr_work.lib libpxr_python.lib /LIBPATH:"%HYDRA_SDK%\python313\libs" python313.lib opengl32.lib user32.lib gdi32.lib
exit /b %errorlevel%
