param([switch]$Verify, [ValidateRange(1,64)][int]$Jobs = 4, [string]$PythonHome = $env:VECTORCRAFT_PYTHON_HOME)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$logs = Join-Path $root ('target\build-' + (Get-Date -Format 'yyyyMMdd_HHmmss'))
New-Item -ItemType Directory -Force -Path $logs | Out-Null
$env:CARGO_HOME = Join-Path $root 'target\cargo-python-home'
$env:CARGO_NET_OFFLINE = 'true'
$env:CARGO_BUILD_JOBS = "$Jobs"
if (-not $PythonHome) {
    if ($env:PYO3_PYTHON) { $PythonHome = Split-Path -Parent $env:PYO3_PYTHON }
    else {
        $pythonCommand = Get-Command python.exe -ErrorAction SilentlyContinue
        if ($pythonCommand) { $PythonHome = Split-Path -Parent $pythonCommand.Source }
    }
}
if (-not $PythonHome) { throw 'Set VECTORCRAFT_PYTHON_HOME or pass -PythonHome with a CPython 3.14 installation directory.' }
$env:PYO3_PYTHON = Join-Path $PythonHome 'python.exe'
$status = Join-Path $logs 'result.txt'
$exitCode = 1
function Invoke-CargoStep([string]$Name, [string[]]$CargoArgs) {
    $log = Join-Path $logs "$Name.log"
    "[$(Get-Date -Format o)] cargo $($CargoArgs -join ' ')" | Tee-Object -FilePath $log
    $savedPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    & cargo @CargoArgs 2>&1 | Tee-Object -FilePath $log -Append
    $code = $LASTEXITCODE
    $ErrorActionPreference = $savedPreference
    "exit_code=$code" | Tee-Object -FilePath $log -Append
    if ($code -ne 0) { throw "$Name failed: exit code $code; log: $log" }
}
Push-Location $root
try {
    Start-Transcript -Path (Join-Path $logs 'build.log') | Out-Null
    # This optional native worker has its own lockfile; do not alter the editor's graph.
    $env:CARGO_NET_OFFLINE = 'false'
    Invoke-CargoStep 'onnx-worker-fetch' @('fetch','--locked','--manifest-path','native/remove-background/Cargo.toml')
    $env:CARGO_NET_OFFLINE = 'true'
    if ($Verify) {
        Invoke-CargoStep 'sdf-meta-field-test' @('test','--offline','--locked','-p','vectorcraft-doc','--lib','sdf_meta::tests')
        Invoke-CargoStep 'sdf-meta-engine-test' @('test','--offline','--locked','-p','vectorcraft-engine','--test','sdf_meta')
    }
    Invoke-CargoStep 'onnx-worker-build' @('build','--offline','--locked','--release','--manifest-path','native/remove-background/Cargo.toml','--target-dir','target/remove-background')
    $release = Join-Path $root 'target\release'
    New-Item -ItemType Directory -Force -Path $release | Out-Null
    Copy-Item -LiteralPath (Join-Path $root 'target\remove-background\release\onnx-worker.exe') -Destination $release -Force
    $catalogDir = Join-Path $release 'models'
    New-Item -ItemType Directory -Force -Path $catalogDir | Out-Null
    Copy-Item -LiteralPath (Join-Path $root 'models\models.json') -Destination $catalogDir -Force
    if ($env:ORT_DYLIB_PATH) {
        if (-not (Test-Path -LiteralPath $env:ORT_DYLIB_PATH -PathType Leaf)) { throw "ORT_DYLIB_PATH is not an existing runtime library: $env:ORT_DYLIB_PATH" }
        Write-Host "Using external ONNX Runtime: $env:ORT_DYLIB_PATH"
    } elseif (-not (Test-Path -LiteralPath (Join-Path $release 'onnxruntime.dll'))) {
        $runtimeDir = Join-Path $root 'target\onnxruntime-1.22.0'
        $archive = Join-Path $root 'target\onnxruntime-win-x64-1.22.0.zip'
        $url = 'https://github.com/microsoft/onnxruntime/releases/download/v1.22.0/onnxruntime-win-x64-1.22.0.zip'
        Write-Host "Downloading CPU ONNX Runtime 1.22.0: $url"
        Invoke-WebRequest -Uri $url -OutFile $archive -UseBasicParsing
        Expand-Archive -LiteralPath $archive -DestinationPath $runtimeDir -Force
        $package = Join-Path $runtimeDir 'onnxruntime-win-x64-1.22.0'
        Copy-Item -Path (Join-Path $package 'lib\*.dll') -Destination $release -Force
        foreach ($notice in @('LICENSE','ThirdPartyNotices.txt','Privacy.md')) {
            $source = Join-Path $package $notice
            if (Test-Path -LiteralPath $source) { Copy-Item -LiteralPath $source -Destination (Join-Path $release ("onnxruntime-" + $notice)) -Force }
        }
        if (-not (Test-Path -LiteralPath (Join-Path $release 'onnxruntime.dll'))) { throw 'ONNX Runtime archive did not contain onnxruntime.dll' }
    }
    Invoke-CargoStep 'release-build' @('rustc','--offline','--locked','--release','-p','vectorcraft','--bin','vectorcraft','--features','python','--config','profile.release.package.vectorcraft-engine.codegen-units=16','--config','profile.release.package.vectorcraft-ui-egui.codegen-units=16','--','-C','lto=thin','-C','codegen-units=16')
    "SUCCESS`nexit_code=0`nexe=$root\target\release\vectorcraft.exe`nverification=$Verify`njobs=$Jobs" | Set-Content -LiteralPath $status -Encoding UTF8
    $exitCode = 0
}
catch {
    "FAILED`nexit_code=1`n$($_.Exception.Message)" | Set-Content -LiteralPath $status -Encoding UTF8
    Write-Host $_.Exception.Message -ForegroundColor Red
}
finally {
    try { Stop-Transcript | Out-Null } catch { Write-Host "Transcript unavailable: $($_.Exception.Message)" }
    Pop-Location
    Write-Host "Result: $status"
}
exit $exitCode
