param([switch]$Worker, [string]$PythonHome = $env:VECTORCRAFT_PYTHON_HOME)
$ErrorActionPreference = 'Stop'
if ($PythonHome) { $env:VECTORCRAFT_PYTHON_HOME = $PythonHome }
$repo = Split-Path -Parent $PSScriptRoot
$stateDir = Join-Path $repo 'target\validate'
$statusPath = Join-Path $stateDir 'release-background-status.json'
$logPath = Join-Path $stateDir 'release-background.log'
New-Item -ItemType Directory -Path $stateDir -Force | Out-Null
function Get-RuntimeHash([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($Path)
    try { return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '') }
    finally { $stream.Dispose(); $sha.Dispose() }
}
function Save-Status($value) {
    $tempPath = $statusPath + '.tmp'
    $value | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $tempPath -Encoding UTF8
    Move-Item -LiteralPath $tempPath -Destination $statusPath -Force
}
if (-not $Worker) {
    if (Test-Path -LiteralPath $statusPath) {
        $old = Get-Content -LiteralPath $statusPath -Raw | ConvertFrom-Json
        if ($old.state -eq 'running') {
            $existing = Get-Process -Id $old.pid -ErrorAction SilentlyContinue
            if ($existing -and $existing.StartTime.ToUniversalTime().ToString('o') -eq $old.processStarted) {
                Write-Output "Already running: PID $($old.pid). Log: $logPath"
                exit 0
            }
        }
    }
    $arguments = '-NoProfile -ExecutionPolicy Bypass -File "' + $PSCommandPath + '" -Worker'
    $job = Start-Process -FilePath 'powershell.exe' -ArgumentList $arguments -WorkingDirectory $repo -WindowStyle Hidden -PassThru
    Write-Output "Release build started: PID $($job.Id)"
    Write-Output "Log: $logPath"
    Write-Output "Status: $statusPath"
    exit 0
}
$started = [DateTimeOffset]::Now.ToString('o')
$processStarted = (Get-Process -Id $PID).StartTime.ToUniversalTime().ToString('o')
$mutex = [Threading.Mutex]::new($false, 'Local\VectorCraftPythonReleaseBuild')
$held = $false
$exitCode = 1
try {
    try { $held = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $held = $true }
    if (-not $held) { exit 0 }
    Save-Status @{state='running';pid=$PID;started=$started;processStarted=$processStarted;log=$logPath}
    Set-Location -LiteralPath $repo
    $privateCache = Join-Path $repo 'target\cargo-python-home'
    if (Test-Path -LiteralPath $privateCache) { $env:CARGO_HOME = $privateCache }
    $env:CARGO_NET_OFFLINE = 'true'
    $env:CARGO_INCREMENTAL = '0'
    $env:CARGO_BUILD_JOBS = '4'
    # The child shell captures compiler stderr as log output on Windows PowerShell 5.
    $scriptPath = Join-Path $PSScriptRoot 'build-python.ps1'
    $ErrorActionPreference = 'Continue'
    try {
        & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $scriptPath -Profile release > $logPath 2>&1
        $exitCode = $LASTEXITCODE
    } finally { $ErrorActionPreference = 'Stop' }
    if ($exitCode -ne 0) { throw "Release build exited with $exitCode" }
    $exe = Join-Path $repo 'target\release\vectorcraft.exe'
    if (-not (Test-Path -LiteralPath $exe)) { throw 'Build returned success but the executable is missing' }
    Save-Status @{state='passed';pid=$PID;started=$started;finished=[DateTimeOffset]::Now.ToString('o');exitCode=0;exe=$exe;sha256=(Get-RuntimeHash $exe);log=$logPath}
} catch {
    Save-Status @{state='failed';pid=$PID;started=$started;finished=[DateTimeOffset]::Now.ToString('o');exitCode=$exitCode;error=$_.Exception.Message;log=$logPath}
    exit 1
} finally {
    if ($held) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
