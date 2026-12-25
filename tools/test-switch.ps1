# Starts the real programs and lets the native one fail in every way it knows:
# web has to open then and say why. Also changes between both.
#
#   pwsh tools/test-switch.ps1 [-States hang,crash]
#
# Both programs have to be built without --release, which cannot fail on purpose
# (tools/build.ps1). Everything happens in a folder of its own. Windows open and
# close for about two minutes; leave them alone.
#
# The web program makes itself the one that opens gitgud:// links. Who did before
# is put back at the end.
param(
    [string]$Programs = (Join-Path $PSScriptRoot '..\target\debug'),
    [string[]]$States
)

$ErrorActionPreference = 'Stop'
$Programs = (Resolve-Path $Programs).Path
$Folder = Join-Path ([IO.Path]::GetTempPath()) "gitgud-switch-$PID"
$Links = 'HKCU:\Software\Classes\gitgud\shell\open\command'
$opener = (Get-Item $Links -ErrorAction Ignore)?.GetValue('')

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class Windows {
    delegate bool Found(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Found found, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr window, StringBuilder text, int length);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out int value, int size);

    // The window of GitGud that can be seen, not one that only counts as visible.
    public static IntPtr Of(int id) {
        var result = IntPtr.Zero;
        EnumWindows((window, data) => {
            GetWindowThreadProcessId(window, out uint process);
            var text = new StringBuilder(16);
            GetWindowTextW(window, text, 16);
            DwmGetWindowAttribute(window, 14, out int cloaked, 4);
            if (process == id && IsWindowVisible(window) && cloaked == 0 && text.ToString() == "GitGud") result = window;
            return result == IntPtr.Zero;
        }, IntPtr.Zero);
        return result;
    }
    public static void Close(IntPtr window) => PostMessageW(window, 0x10, IntPtr.Zero, IntPtr.Zero);
}
'@

# Only those of this test: other copies of GitGud may run. One that ends
# meanwhile has a path at first and none a moment later.
function Get-Ours { @(Get-Process gitgud, gitgud-native -ErrorAction Ignore | Where-Object { ($path = $_.Path) -and (Split-Path $path) -eq $script:From }) }
function Wait-For([string]$What, [scriptblock]$Look, [int]$Seconds = 60) {
    $end = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $end) {
        $found = & $Look
        if ($found) { return $found }
        Start-Sleep -Milliseconds 50
    }
    throw "$What (after $Seconds s)"
}
# The one program that is left, once its window can be seen.
function Wait-Alone([string]$Name) {
    Wait-For "$Name is not alone in sight" {
        $ours = Get-Ours
        if ($ours.Count -eq 1 -and $ours[0].ProcessName -eq $Name -and [Windows]::Of($ours[0].Id) -ne 0) { $ours[0] }
    }
}
function Stop-Ours {
    foreach ($program in Get-Ours) {
        $window = [Windows]::Of($program.Id)
        if ($window -ne 0) { [Windows]::Close($window) }
        if (-not $program.WaitForExit(15000)) { $program.Kill(); throw "$($program.ProcessName) does not end" }
    }
}
function Read-Config([string]$Name) {
    $file = Join-Path $env:GUD_CONFIG_DIR $Name
    if (Test-Path $file) { Get-Content $file -Raw | ConvertFrom-Json }
}
function Assert-Equal($Found, $Wanted, [string]$What) {
    if ($Found -ne $Wanted) { throw "$What is '$Found', not '$Wanted'" }
}

# A GitGud nobody has used yet, except that somebody chose.
function Set-Place([string]$State, [string]$Chosen) {
    $env:GUD_CONFIG_DIR = Join-Path $Folder $State
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $Folder "$State-webview2"
    $null = New-Item -ItemType Directory $env:GUD_CONFIG_DIR
    # Pictures of authors would come from the network.
    Set-Content (Join-Path $env:GUD_CONFIG_DIR 'settings.toml') "[ui.display]`ngraph_avatars = false"
    if ($Chosen) { Set-Content (Join-Path $env:GUD_CONFIG_DIR 'interface.json') "{`"interface`":`"$Chosen`"}" }
}
function Start-GitGud([string]$Name = 'gitgud', [string[]]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new((Join-Path $script:From "$Name.exe"))
    foreach ($argument in $Arguments) { $start.ArgumentList.Add($argument) }
    $start.CreateNoWindow = $true
    $null = [Diagnostics.Process]::Start($start)
}

# Native fails at a start: web opens, and knows why. What was chosen stays.
function Test-Failure([string]$Fault, [string]$Reason) {
    $env:GITGUD_NATIVE_FAIL = $Fault
    Start-GitGud
    $null = Wait-Alone 'gitgud'
    $failure = (Read-Config 'native-run.json').failures[-1]
    if ($failure.reason -notmatch $Reason) { throw "the reason is '$($failure.reason)', not '$Reason'" }
    Assert-Equal $failure.stage 'starting' 'the stage'
    Assert-Equal (Read-Config 'interface.json').interface 'native' 'the choice'
}

$all = [ordered]@{
    native   = {
        Start-GitGud
        $native = Wait-Alone 'gitgud-native'
        Assert-Equal (Read-Config 'native-run.json') $null 'what went wrong'
        # A second start gives the folder to the one that runs.
        Start-GitGud 'gitgud' $Repository
        $null = Wait-For 'the folder is not opened' {
            (Get-Content (Join-Path $env:GUD_CONFIG_DIR 'settings.toml') -Raw).Contains((Split-Path $Repository -Leaf))
        }
        Assert-Equal (Wait-Alone 'gitgud-native').Id $native.Id 'the program'
    }
    alone    = {
        # Whoever starts the native program gets what was chosen.
        Start-GitGud 'gitgud-native'
        $null = Wait-Alone 'gitgud-native'
        Stop-Ours
        Set-Content (Join-Path $env:GUD_CONFIG_DIR 'interface.json') '{"interface":"web"}'
        Start-GitGud 'gitgud-native'
        $null = Wait-Alone 'gitgud'
    }
    platform = { Test-Failure 'platform' 'Windows fails on purpose' }
    window   = { Test-Failure 'window' 'the window fails on purpose' }
    draw     = { Test-Failure 'draw' 'nothing can be drawn' }
    hang     = { Test-Failure 'hang' 'did not answer in time' }
    crash    = { Test-Failure 'crash' '0xc0000409' }
    twice    = {
        foreach ($round in 1, 2) {
            Test-Failure 'window' 'the window fails on purpose'
            Stop-Ours
        }
        # Not tried a third time, although it would work now.
        $env:GITGUD_NATIVE_FAIL = ''
        Start-GitGud
        $null = Wait-Alone 'gitgud'
    }
    device   = {
        # The graphics card is lost in use: GitGud opens native again, once.
        $env:GITGUD_NATIVE_FAIL = 'device'
        Start-GitGud
        Wait-For 'it is not opened a second time' { (Read-Config 'native-run.json').failures.Count -eq 1 } | Out-Null
        Wait-For 'it does not end' { -not (Get-Ours) } | Out-Null
        Start-Sleep 3
        if (Get-Ours) { throw 'it was opened a third time' }
        $env:GITGUD_NATIVE_FAIL = ''
        Start-GitGud
        $null = Wait-Alone 'gitgud-native'
        $failures = (Read-Config 'native-run.json').failures
        Assert-Equal $failures.Count 2 'the count of failures'
        Assert-Equal $failures[-1].reason 'the graphics device is gone' 'the reason'
    }
    back     = {
        # From native to web, which is the choice from then on.
        $env:GITGUD_NATIVE_FAIL = 'back'
        Start-GitGud
        $null = Wait-Alone 'gitgud'
        Assert-Equal (Read-Config 'interface.json').interface 'web' 'the choice'
        Assert-Equal (Read-Config 'ipc.json').pid (Get-Ours)[0].Id 'who gud finds'
        Assert-Equal (Read-Config 'native-run.json').failures.Count 0 'the count of failures'
    }
}

$wanted = @($States -split ',' | Where-Object { $_ })
if (-not $wanted) { $wanted = $all.Keys }
$failed = @()
$null = New-Item -ItemType Directory $Folder
# Programs that take over from each other have to stand side by side.
$script:From = Join-Path $Folder 'programs'
$null = New-Item -ItemType Directory $From
foreach ($name in 'gitgud', 'gitgud-native', 'gud-askpass', 'gud-seqeditor', 'gud-editor') { Copy-Item (Join-Path $Programs "$name.exe") $From }
$Repository = Join-Path $Folder 'made-up-repository'
$names = 'GUD_CONFIG_DIR', 'WEBVIEW2_USER_DATA_FOLDER', 'GIT_CONFIG_GLOBAL', 'GUD_INTERFACE', 'HTTP_PROXY', 'HTTPS_PROXY', 'GITGUD_NATIVE_FAIL'
$before = @{}
foreach ($name in $names) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
# Nothing here may reach the network, or read what the user has.
$env:HTTP_PROXY = $env:HTTPS_PROXY = 'http://127.0.0.1:9'
$env:GIT_CONFIG_GLOBAL = Join-Path $Folder 'gitconfig'
$env:GUD_INTERFACE = $null
Set-Content $env:GIT_CONFIG_GLOBAL "[user]`nname = Test`nemail = test@example.invalid"
git init --quiet $Repository
git -C $Repository commit --quiet --allow-empty -m 'First'
if ($LASTEXITCODE -ne 0) { throw 'no repository to open' }
try {
    foreach ($state in $wanted) {
        $began = Get-Date
        try {
            Set-Place $state 'native'
            & $all[$state]
            Stop-Ours
            Write-Host "ok: $state ($([int]((Get-Date) - $began).TotalSeconds) s)"
        } catch {
            Write-Host "FAILED: $state`: $_"
            $log = Join-Path $env:GUD_CONFIG_DIR 'logs\problems.log'
            if (Test-Path $log) { Get-Content $log | ForEach-Object { "    $_" } | Write-Host }
            $failed += $state
            Get-Ours | ForEach-Object { $_.Kill(); $_.WaitForExit() }
        } finally {
            $env:GITGUD_NATIVE_FAIL = ''
        }
    }
} finally {
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
    if ($opener) { Set-Item $Links $opener } else { Remove-Item 'HKCU:\Software\Classes\gitgud' -Recurse -ErrorAction Ignore }
    # WebView2 ends a moment after the program.
    foreach ($try in 1..20) {
        try { Remove-Item $Folder -Recurse -Force; break } catch { Start-Sleep -Milliseconds 500 }
    }
}
if ($failed) { throw "failed: $($failed -join ', ')" }
