# Compares the web and the native interface of GitGud: starts, memory, frames
# while scrolling, idle load, latency and typing. See README.md.
#
#   pwsh tools/gate/run.ps1                        everything, five runs each
#   pwsh tools/gate/run.ps1 -Runs 3                fewer runs
#   pwsh tools/gate/run.ps1 -Parts start,typing    only these parts
#   pwsh tools/gate/run.ps1 -Check                 only: does the yardstick fit?
#   pwsh tools/gate/run.ps1 -Summary FOLDER        makes the summary again
param(
    [int]$Runs = 5,
    [int]$IdleSeconds = 60,
    [string[]]$Parts = ('start', 'big', 'typing', 'use', 'idle', 'work'),
    [string]$World = (Join-Path ([IO.Path]::GetTempPath()) 'gitgud-gate'),
    [string]$Out = (Join-Path $World "results\$(Get-Date -Format 'yyyy-MM-dd-HHmmss')"),
    [string]$Target = (Join-Path $PSScriptRoot '..\..\target'),
    [switch]$Check,
    [string]$Summary
)

$ErrorActionPreference = 'Stop'
$Target = [IO.Path]::GetFullPath($Target)
$Release = Join-Path $Target 'release'
$World = [IO.Path]::GetFullPath($World)
$Out = [IO.Path]::GetFullPath($Out)
$Gate = Join-Path $Release 'gate.exe'

function Build([string]$Folder) {
    $before = $env:CARGO_TARGET_DIR
    $env:CARGO_TARGET_DIR = $Target
    Push-Location $Folder # Cargo looks for its settings from here
    try { & cargo build --release --locked --quiet } finally { Pop-Location; $env:CARGO_TARGET_DIR = $before }
    if ($LASTEXITCODE) { throw "$Folder does not build" }
}

# The programs themselves are not built here: they have to be those that ship.
Build $PSScriptRoot
if ($Summary) { & $Gate summary ([IO.Path]::GetFullPath($Summary)); exit $LASTEXITCODE }
[void](New-Item -ItemType Directory -Force $Out)
if ($Check) { & $Gate check $Out; exit $LASTEXITCODE }

$Parts = @($Parts -split ',' | Where-Object { $_ })
foreach ($program in 'gitgud.exe', 'gitgud-native.exe') {
    if (-not (Test-Path (Join-Path $Release $program))) { throw "$program is missing in ${Release}: README.md says how it is built" }
}
if ('work' -in $Parts) { Build (Join-Path $PSScriptRoot 'marks') }
& (Join-Path $PSScriptRoot 'prepare.ps1') -World $World

# ---- who opens gitgud:// links ----
#
# The web program may write this key. It is put back at the end; when this script
# is killed by `gate guard`, and when that is killed too by the next run.
$Links = 'HKCU\Software\Classes\gitgud'
$Kept = Join-Path ([IO.Path]::GetTempPath()) 'gitgud-gate-links.reg'

function Export-Links([string]$File) {
    if (-not (Test-Path "Registry::$Links")) { [IO.File]::WriteAllText($File, ''); return }
    & reg export $Links $File /y *> $null
    if ($LASTEXITCODE -or -not (Test-Path $File) -or (Get-Item $File).Length -eq 0) { throw "$Links could not be saved, so nothing was started" }
}

function Restore-Links {
    if (-not (Test-Path $Kept)) { return }
    $now = "$Kept.now"
    $isSame = {
        Export-Links $now
        (Get-FileHash $now).Hash -eq (Get-FileHash $Kept).Hash
        Remove-Item $now
    }
    if (-not (& $isSame)) {
        # An import alone would leave what has been added.
        if (Test-Path "Registry::$Links") { & reg delete $Links /f *> $null }
        if ((Get-Item $Kept).Length) { & reg import $Kept *> $null }
        if (-not (& $isSame)) { throw "$Links is not what it was. Import $Kept by hand" }
    }
    Remove-Item $Kept
    Write-Host 'gitgud:// links are opened by who opened them before'
}

# The pictures of tools/native-shots.ps1 start the same programs: one at a time.
$turn = [Threading.Mutex]::new($false, 'gitgud-native-shots')
try {
    if (-not $turn.WaitOne(0)) {
        Write-Host 'Waiting until pictures of the programs are done'
        [void]$turn.WaitOne()
    }
} catch [Threading.AbandonedMutexException] { }
$failed = 1
try {
    Restore-Links
    Export-Links "$Kept.new"
    Move-Item "$Kept.new" $Kept # only a whole file has this name
    Start-Process $Gate "guard $PID `"$Kept`"" -WindowStyle Hidden
    $about = [ordered]@{
        started = Get-Date -Format s
        commit = & git.exe -C $PSScriptRoot rev-parse HEAD
        web = (Get-FileHash (Join-Path $Release 'gitgud.exe')).Hash
        native = (Get-FileHash (Join-Path $Release 'gitgud-native.exe')).Hash
        runs = $Runs; idle_seconds = $IdleSeconds; parts = $Parts
        repositories = Get-Content (Join-Path $World 'ready')
        windows = [Environment]::OSVersion.VersionString
        processor = (Get-CimInstance Win32_Processor).Name
        graphics = @(Get-CimInstance Win32_VideoController | ForEach-Object { "$($_.Name) $($_.DriverVersion), $($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution) at $($_.CurrentRefreshRate) Hz" })
        memory_gb = [Math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB)
        webview2 = @(Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application" -Directory -ErrorAction Ignore | Where-Object Name -Match '^\d' | ForEach-Object Name)
    }
    $about | ConvertTo-Json | Set-Content (Join-Path $Out 'about.json')
    Write-Host "Do not touch mouse, keyboard or screen until this is done. Escape, held for a second, ends it.`nResults: $Out"
    $env:GATE_PARENT = $PID
    & $Gate run $World $Release $Out $Runs $IdleSeconds ($Parts -join ',')
    $failed = $LASTEXITCODE
} finally {
    $env:GATE_PARENT = $null
    Restore-Links
    $turn.ReleaseMutex()
}
exit $failed
