param(
    [string]$PythonHome = $env:VECTORCRAFT_PYTHON_HOME,
    [ValidateSet('debug', 'release')][string]$Profile = 'release',
    [switch]$StageOnly
)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
if (-not $PythonHome) {
    if ($env:PYO3_PYTHON) { $PythonHome = Split-Path -Parent $env:PYO3_PYTHON }
    else {
        $pythonCommand = Get-Command python.exe -ErrorAction SilentlyContinue
        if ($pythonCommand) { $PythonHome = Split-Path -Parent $pythonCommand.Source }
    }
}
if (-not $PythonHome) { throw 'Set VECTORCRAFT_PYTHON_HOME or pass -PythonHome with a CPython 3.14 installation directory.' }
$pythonExe = Join-Path $PythonHome 'python.exe'
if (-not (Test-Path -LiteralPath $pythonExe)) { throw "Python not found: $pythonExe" }
& $pythonExe -c 'import sys; assert sys.version_info[:2] == (3, 14), sys.version; print(sys.version)'
if ($LASTEXITCODE -ne 0) { throw 'CPython 3.14 is required' }
$env:PYO3_PYTHON = $pythonExe
function Get-RuntimeHash([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [Convert]::ToBase64String($sha.ComputeHash([IO.File]::ReadAllBytes($Path))) } finally { $sha.Dispose() }
}
Push-Location -LiteralPath $projectRoot
try {
    if (-not $StageOnly) {
        $buildArgs = @('rustc', '--locked', '-p', 'vectorcraft', '--bin', 'vectorcraft', '--features', 'python')
        if ($Profile -eq 'release') { $buildArgs += '--release' }
        # Keep dependency artifacts; use parallel ThinLTO for the desktop binary.
        if ($Profile -eq 'release') {
            # Parallelize code generation in the two large local libraries too; other dependency
            # profiles and their existing cache stay unchanged. Final ThinLTO optimizes across units.
            $buildArgs += @('--config', 'profile.release.package.vectorcraft-engine.codegen-units=16', '--config', 'profile.release.package.vectorcraft-ui-egui.codegen-units=16')
            $buildArgs += @('--', '-C', 'lto=thin', '-C', 'codegen-units=16')
        }
        & cargo @buildArgs
        if ($LASTEXITCODE -ne 0) { throw 'VectorCraft Python build failed' }
    }
    $targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $projectRoot 'target' }
    $outputDir = Join-Path $targetRoot $Profile
    foreach ($library in @('python314.dll', 'python3.dll')) {
        $sourceLibrary = Join-Path $PythonHome $library
        $targetLibrary = Join-Path $outputDir $library
        # Loaded DLLs cannot be overwritten on Windows. Identical runtime files need no write.
        if (-not (Test-Path -LiteralPath $targetLibrary) -or (Get-RuntimeHash $sourceLibrary) -ne (Get-RuntimeHash $targetLibrary)) {
            Copy-Item -LiteralPath $sourceLibrary -Destination $targetLibrary -Force
        }
    }
    # Keep imports tied to this installation, not another Python in PATH/registry.
    $searchPaths = @($PythonHome, (Join-Path $PythonHome 'Lib'), (Join-Path $PythonHome 'DLLs'), (Join-Path $PythonHome 'Lib\site-packages'), 'import site')
    [IO.File]::WriteAllLines((Join-Path $outputDir 'python314._pth'), $searchPaths, [Text.UTF8Encoding]::new($false))
    Copy-Item -LiteralPath (Join-Path $projectRoot 'crates\ui-egui\src\python\bootstrap.py') -Destination (Join-Path $outputDir 'vectorcraft_bootstrap.py') -Force
    Write-Output (Join-Path $outputDir 'vectorcraft.exe')
    Write-Output 'Python runtime staged. Startup scripts: scripts/userSetup.py (developer tree), or scripts beside the executable.'
} finally {
    Pop-Location
}
