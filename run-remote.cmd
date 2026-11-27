@echo off
setlocal
set "VECTORCRAFT_ASSETS=C:/Projects"
set "VECTORCRAFT_ROOT=%~dp0"
set "HTOA_ROOT=C:\App\htoa\htoa-6.5.4.0_houdini-22.0.466\htoa-6.5.4.0_houdini-22.0.466"
set "PATH=%HTOA_ROOT%\scripts\bin;%HTOA_ROOT%\dso\usd_plugins;%PATH%"
set "VECTORCRAFT_HYDRA_PLUGIN_PATH=%HTOA_ROOT%\dso\usd_plugins"
set "VECTORCRAFT_DEFAULT_COLOR_MODE=rgb"
set "VECTORCRAFT_DEFAULT_CANVAS_COLOR=#695959"
set "VECTORCRAFT_MODELS_PATHS=C:\AI\models"
set "VECTORCRAFT_VP9_FFMPEG=C:\App\Utils\ffmpeg.exe"
"%~dp0target\release\vectorcraft.exe" %*
set "VECTORCRAFT_EXIT=%ERRORLEVEL%"
endlocal & exit /b %VECTORCRAFT_EXIT%
