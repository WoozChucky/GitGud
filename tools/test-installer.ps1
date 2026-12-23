# Installs, updates and uninstalls GitGud silently. For CI only: it replaces an
# installed copy, so it refuses to run where GitGud is installed already.
param([Parameter(Mandatory)][string]$Setup)

$ErrorActionPreference = 'Stop'
$Dir = Join-Path $env:LOCALAPPDATA 'GitGud'
if (Test-Path "$Dir\gitgud.exe") { throw "GitGud is already installed in $Dir" }

function Invoke-Setup([string]$File, [string[]]$Arguments) {
    # Not -Wait: that also waits for the app, when the installer opens it.
    $process = Start-Process $File $Arguments -PassThru
    $null = $process.Handle # keeps the exit code readable
    if (-not $process.WaitForExit(180000)) { $process.Kill(); throw "$File $Arguments did not finish" }
    if ($process.ExitCode -ne 0) { throw "$File $Arguments ended with $($process.ExitCode)" }
}
function Assert-Path([string]$Name, [bool]$Expected) {
    if ((Test-Path "$Dir\$Name") -ne $Expected) { throw "$Name should $(if (-not $Expected) { 'not ' })exist" }
    Write-Host "ok: $Name $(if ($Expected) { 'exists' } else { 'is absent' })"
}

Write-Host '-- without the bundled Git, which an update must not add'
Invoke-Setup $Setup '/S', '/NOBUNDLEDGIT'
foreach ($file in 'gitgud.exe', 'gud-askpass.exe', 'gud-seqeditor.exe', 'gud-editor.exe', 'LICENSE.txt', 'THIRD_PARTY_LICENSES.txt') { Assert-Path $file $true }
Invoke-Setup $Setup '/S', '/UPDATE'
Assert-Path 'git' $false

Write-Host '-- with it, which an update keeps'
Invoke-Setup $Setup '/S'
Assert-Path 'git\cmd\git.exe' $true
Invoke-Setup $Setup '/S', '/UPDATE'
Assert-Path 'git\cmd\git.exe' $true
& "$Dir\git\cmd\git.exe" --version

Write-Host '-- the way the app updates itself: with a progress window, then it opens again'
Invoke-Setup $Setup '/P', '/UPDATE', '/R', '/ARGS'
$app = $null
for ($i = 0; $i -lt 60 -and -not $app; $i++) {
    Start-Sleep 1
    $app = Get-Process gitgud -ErrorAction SilentlyContinue | Where-Object Path -eq "$Dir\gitgud.exe"
}
if (-not $app) { throw 'the app did not open again' }
Start-Sleep 5
if ($app.HasExited) { throw 'the app closed again' }
Write-Host "ok: version $($app.MainModule.FileVersionInfo.ProductVersion) opened again"
$app | Stop-Process -Force
$app.WaitForExit()

Write-Host '-- uninstall'
Start-Process "$Dir\uninstall.exe" '/S' -Wait
# The uninstaller continues as a copy of itself.
for ($i = 0; $i -lt 60 -and (Test-Path $Dir); $i++) { Start-Sleep 1 }
if (Test-Path $Dir) { throw "left behind: $(Get-ChildItem $Dir -Name)" }
Write-Host 'ok: nothing left behind'
