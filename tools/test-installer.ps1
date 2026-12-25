# Installs, updates and uninstalls GitGud silently. For CI only: it replaces an
# installed copy, so it refuses to run where GitGud is installed already.
#
# -Published is the installer of the version users have, from which this one has
# to be able to update.
param([Parameter(Mandatory)][string]$Setup, [string]$Published)

$ErrorActionPreference = 'Stop'
$Dir = Join-Path $env:LOCALAPPDATA 'GitGud'
if (Test-Path "$Dir\gitgud.exe") { throw "GitGud is already installed in $Dir" }
# Everything of ours that can be running and so be locked when an update comes.
$Programs = 'gitgud.exe', 'gitgud-native.exe', 'gud-askpass.exe', 'gud-seqeditor.exe', 'gud-editor.exe', 'gud-unzip.exe'
$Genuine = @{}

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
# Installing the same version again would not tell whether a program was replaced.
# With a byte more at the end each still runs.
function Edit-Programs {
    foreach ($program in $Programs) {
        $file = [IO.File]::Open("$Dir\$program", 'Append')
        try { $file.WriteByte(0) } finally { $file.Dispose() }
    }
}
# A file that could not be replaced exists too, and the setup still ends with 0.
function Assert-Programs {
    $wanted = (Get-Item $Setup).VersionInfo.ProductVersion
    if (-not $wanted) { throw "$Setup has no version" }
    foreach ($program in $Programs) {
        $found = (Get-Item "$Dir\$program").VersionInfo.ProductVersion
        if ($found -ne $wanted) { throw "$program has version '$found', not '$wanted'" }
        $hash = (Get-FileHash "$Dir\$program").Hash
        if (-not $Genuine[$program]) { $Genuine[$program] = $hash }
        if ($hash -ne $Genuine[$program]) { throw "$program was not replaced" }
    }
    Write-Host "ok: all programs are those of version $wanted"
    $other = Get-ChildItem $Dir -Filter *.exe | Where-Object Name -notin ($Programs + 'uninstall.exe')
    if ($other) { throw "not checked by this script: $($other.Name)" }
}
function Assert-Updated {
    Assert-Programs
    foreach ($leftover in 'git.new', 'git.old') { Assert-Path $leftover $false }
}

# A helper that waits for an answer, as while Git asks for a password. The server
# it asks accepts the connection and says nothing.
function Start-Helper {
    # In the script's scope, or it would be cleaned up while the helper waits.
    $script:Server = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $Server.Start()
    $start = [Diagnostics.ProcessStartInfo]::new("$Dir\gud-askpass.exe")
    $start.ArgumentList.Add("Password for 'https://example.invalid':")
    $start.Environment['GUD_SOCKET_PORT'] = [string]$Server.LocalEndpoint.Port
    $start.CreateNoWindow = $true
    $helper = [Diagnostics.Process]::Start($start)
    if ($helper.WaitForExit(2000)) { throw "gud-askpass.exe did not wait, it ended with $($helper.ExitCode)" }
    $helper
}
function Assert-Closed([Diagnostics.Process]$Helper) {
    if (-not $Helper.WaitForExit(5000)) { $Helper.Kill(); throw 'gud-askpass.exe still runs' }
    Write-Host 'ok: the running helper was closed'
}

# Starts GitGud with settings of its own, and native as the choice of the user.
# Returns the program whose window opened, and what gitgud.exe said.
function Start-Chosen {
    $folder = Join-Path ([IO.Path]::GetTempPath()) "gitgud-chosen-$([Guid]::NewGuid())"
    $null = New-Item -ItemType Directory $folder
    Set-Content "$folder\interface.json" '{"interface":"native"}'
    # Pictures of authors would come from the network.
    Set-Content "$folder\settings.toml" "[ui.display]`ngraph_avatars = false"
    $start = [Diagnostics.ProcessStartInfo]::new("$Dir\gitgud.exe")
    $start.Environment['GUD_CONFIG_DIR'] = $folder
    $start.RedirectStandardError = $true
    $main = [Diagnostics.Process]::Start($start)
    $said = $main.StandardError.ReadLineAsync()
    if (-not $said.Wait(30000)) { throw 'gitgud.exe does not say what it opens' }
    for ($i = 0; $i -lt 60; $i++) {
        # With native, gitgud.exe has ended once the window is there.
        $native = Get-Process gitgud-native -ErrorAction Ignore | Where-Object Path -eq "$Dir\gitgud-native.exe"
        if ($main.HasExited -and $native) { return $native, $said.Result }
        if (-not $main.HasExited -and -not $native -and $main.MainWindowHandle -ne 0) { return $main, $said.Result }
        Start-Sleep 1
        $main.Refresh()
    }
    throw "nothing opened; gitgud.exe said: $($said.Result)"
}
function Assert-Opens([string]$Name, [string]$Reason) {
    $program, $said = Start-Chosen
    if ($program.ProcessName -ne $Name) { throw "$($program.ProcessName) opened, not ${Name}: $said" }
    if ($said -notlike "*$Reason*") { throw "gitgud.exe said '$said', not '$Reason'" }
    Write-Host "ok: $Name opens, $Reason"
    $program
}
function Stop-App([Diagnostics.Process]$Program) {
    $Program | Stop-Process -Force
    $Program.WaitForExit()
}

if ($Published) {
    Write-Host '-- over the version users have'
    Invoke-Setup $Published '/S', '/NOBUNDLEDGIT'
    Write-Host "ok: version $((Get-Item "$Dir\gitgud.exe").VersionInfo.ProductVersion) is installed"
    Invoke-Setup $Setup '/S', '/UPDATE'
    Assert-Updated
    Assert-Path 'git' $false
}

Write-Host '-- without the bundled Git, which an update must not add'
Invoke-Setup $Setup '/S', '/NOBUNDLEDGIT'
foreach ($file in $Programs + 'LICENSE.txt', 'THIRD_PARTY_LICENSES.txt') { Assert-Path $file $true }
Assert-Programs
Edit-Programs
Invoke-Setup $Setup '/S', '/UPDATE'
Assert-Updated
Assert-Path 'git' $false

Write-Host '-- with it, which an update keeps'
Invoke-Setup $Setup '/S'
Assert-Path 'git\cmd\git.exe' $true
Edit-Programs
Invoke-Setup $Setup '/S', '/UPDATE'
Assert-Updated
Assert-Path 'git\cmd\git.exe' $true
& "$Dir\git\cmd\git.exe" --version

Write-Host '-- while a helper runs, which the setup has to close to replace it'
Edit-Programs
$helper = Start-Helper
Invoke-Setup $Setup '/S', '/UPDATE'
Assert-Closed $helper
Assert-Updated

Write-Host '-- while a program holds a file of the bundled Git, which then stays'
$held = [IO.File]::OpenRead("$Dir\git\cmd\git.exe")
Edit-Programs
try { Invoke-Setup $Setup '/S', '/UPDATE' } finally { $held.Dispose() }
Assert-Updated
& "$Dir\git\cmd\git.exe" --version
if ($LASTEXITCODE -ne 0) { throw 'the bundled Git no longer runs' }

Write-Host '-- after an installer that was stopped halfway, which left the only copy in git.old'
Rename-Item "$Dir\git" 'git.old'
$files = @(Get-ChildItem "$Dir\git.old" -Recurse -File -Force).Count
$held = [IO.File]::OpenRead("$Dir\git.old\cmd\git.exe")
try { Invoke-Setup $Setup '/S', '/UPDATE' } finally { $held.Dispose() }
$kept = @(Get-ChildItem "$Dir\git.old" -Recurse -File -Force).Count
if ($kept -ne $files) { throw "git.old has $kept of its $files files left" }
Write-Host "ok: git.old keeps its $files files while one is open"
Invoke-Setup $Setup '/S', '/UPDATE'
Assert-Updated
Assert-Path 'git\cmd\git.exe' $true
& "$Dir\git\cmd\git.exe" --version
if ($LASTEXITCODE -ne 0) { throw 'the bundled Git does not run after it was put back' }

Write-Host '-- the way the app updates itself: with a progress window, then it opens again'
Edit-Programs
Invoke-Setup $Setup '/P', '/UPDATE', '/R', '/ARGS'
Assert-Updated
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

Write-Host '-- native, which opens when it was chosen, and is closed by an update'
Edit-Programs # before, because nobody can write into a program that runs
$native = Assert-Opens 'gitgud-native' 'as chosen'
Invoke-Setup $Setup '/S', '/UPDATE'
if (-not $native.WaitForExit(5000)) { throw 'gitgud-native.exe still runs' }
Assert-Updated

Write-Host '-- web instead of a native program that is not whole, or not there'
$file = "$Dir\gitgud-native.exe"
$cut = [IO.File]::Open($file, 'Open')
try { $cut.SetLength($cut.Length / 2) } finally { $cut.Dispose() }
Stop-App (Assert-Opens 'gitgud' 'there is no native program of this version')
Copy-Item "$env:SystemRoot\System32\where.exe" $file # of another version
Stop-App (Assert-Opens 'gitgud' 'there is no native program of this version')
Remove-Item $file
Stop-App (Assert-Opens 'gitgud' 'there is no native program of this version')
Invoke-Setup $Setup '/S', '/UPDATE'
Assert-Updated

Write-Host '-- uninstall, also while a helper and native run'
$native = Assert-Opens 'gitgud-native' 'as chosen'
$helper = Start-Helper
Start-Process "$Dir\uninstall.exe" '/S' -Wait
# The uninstaller continues as a copy of itself.
for ($i = 0; $i -lt 60 -and (Test-Path $Dir); $i++) { Start-Sleep 1 }
Assert-Closed $helper
if (-not $native.WaitForExit(5000)) { throw 'gitgud-native.exe still runs' }
if (Test-Path $Dir) { throw "left behind: $(Get-ChildItem $Dir -Name)" }
Write-Host 'ok: nothing left behind'
