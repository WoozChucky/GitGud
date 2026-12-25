# Starts the real programs and lets the native one fail in every way it knows:
# web has to open then and say why. Also changes between both.
#
#   pwsh tools/test-switch.ps1 [-States hang,crash]
#
# Both programs have to be built without --release, which cannot fail on purpose
# (tools/build.ps1). Everything happens in a folder of its own. Windows open and
# close for about two minutes; leave them alone. The state `typing` types with the
# real keyboard, and stops when another program comes to the front.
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
$Port = 9347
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

    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr window, int how);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref Gui info);
    [StructLayout(LayoutKind.Sequential)] struct Gui {
        public int size, flags; public IntPtr active, focus, capture, menu, move, caret; public int left, top, right, bottom;
    }

    // "free", "held", or "held with the keyboard", which is what must not be.
    public static string State(IntPtr window) {
        if (IsWindowEnabled(window)) return "free";
        var info = new Gui { size = Marshal.SizeOf<Gui>() };
        GetGUIThreadInfo(GetWindowThreadProcessId(window, out _), ref info);
        return info.focus == IntPtr.Zero ? "held" : "held with the keyboard";
    }
    public static bool ToTheFront(IntPtr window) {
        if (GetForegroundWindow() == window) return true;
        ShowWindow(window, 6);
        ShowWindow(window, 9);
        SetForegroundWindow(window);
        System.Threading.Thread.Sleep(500);
        return GetForegroundWindow() == window;
    }
    // Presses a key if the window in front belongs to this process, and gives the
    // process it does belong to. Looks before every key; Ctrl and its key go in
    // one piece, so that nothing gets in between.
    public static uint Press(uint process, ushort key, bool control) {
        GetWindowThreadProcessId(GetForegroundWindow(), out uint front);
        if (process == 0 || front != process) return front;
        var keys = control
            ? new[] { Key(0x11, 0), Key(key, 0), Key(key, 2), Key(0x11, 2) }
            : new[] { Key(key, 0), Key(key, 2) };
        if (SendInput((uint)keys.Length, keys, Marshal.SizeOf<Input>()) != keys.Length) throw new Exception("a key was not taken");
        return front;
    }
    static Input Key(ushort key, uint flags) => new Input { type = 1, key = key, flags = flags };
    [DllImport("user32.dll")] static extern uint SendInput(uint count, Input[] inputs, int size);
    [StructLayout(LayoutKind.Explicit, Size = 40)] struct Input {
        [FieldOffset(0)] public uint type; [FieldOffset(8)] public ushort key; [FieldOffset(12)] public uint flags;
    }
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
    # Kept, so that Windows gives its number to no other program.
    $script:Started = [Diagnostics.Process]::Start($start)
}

# Asks the page of the web interface, over the port for its developer tools.
function Invoke-Page([string]$Script) {
    $page = Wait-For 'the page has no developer tools' {
        try { (Invoke-RestMethod "http://127.0.0.1:$Port/json" -NoProxy) | Where-Object type -eq 'page' | Select-Object -First 1 } catch { }
    }
    $socket = [Net.WebSockets.ClientWebSocket]::new()
    $socket.Options.Proxy = $null
    $never = [Threading.CancellationToken]::None
    try {
        $socket.ConnectAsync($page.webSocketDebuggerUrl, $never).Wait()
        $ask = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $Script; returnByValue = $true } } | ConvertTo-Json -Depth 4
        $socket.SendAsync([ArraySegment[byte]]::new([Text.Encoding]::UTF8.GetBytes($ask)), 'Text', $true, $never).Wait()
        $buffer = [byte[]]::new(1MB)
        $answer = $socket.ReceiveAsync([ArraySegment[byte]]::new($buffer), $never).Result
        ([Text.Encoding]::UTF8.GetString($buffer, 0, $answer.Count) | ConvertFrom-Json).result.result.value
    } finally { $socket.Dispose() }
}
# One key for the program this script started. False once the interface that takes
# over, or none, is in front. Any other program there ends the test: no key may
# land in what else is open on this computer.
function Send-Key([int]$Key, [switch]$Control) {
    $front = [Windows]::Press($script:Started.Id, $Key, $Control)
    if ($front -eq $script:Started.Id) { return $true }
    if ($front -eq 0 -or (Get-Ours).Id -contains $front) { return $false }
    throw 'another program came to the front, so nothing more is typed'
}
# Web with a change that could be committed, the caret in the message, and the
# offer of native in sight.
function Start-Typing {
    Remove-Item (Join-Path $env:GUD_CONFIG_DIR 'interface.json') -ErrorAction Ignore
    Set-Content (Join-Path $Repository 'new.txt') ([Guid]::NewGuid())
    git -C $Repository add -A
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$Port"
    Start-GitGud 'gitgud' $Repository
    $program = Wait-Alone 'gitgud'
    Wait-For 'native is not offered' { Invoke-Page "!!document.querySelector('.native-card') && !!document.querySelector('#commit-summary')" } | Out-Null
    Assert-Equal $program.Id $script:Started.Id 'the program that is typed into'
    $window = [Windows]::Of($program.Id)
    if (-not [Windows]::ToTheFront($window)) { throw 'the window does not come to the front, so nothing can be typed' }
    Invoke-Page "document.querySelector('#commit-summary').focus()" | Out-Null
    foreach ($key in 65..72) {
        if (-not (Send-Key $key)) { throw 'the window did not stay in front' }
        Start-Sleep -Milliseconds 40
    }
    Wait-For 'what is typed does not arrive' { (Invoke-Page "document.querySelector('#commit-summary').value") -eq 'abcdefgh' } | Out-Null
    $window
}
$Message = "document.querySelector('#commit-summary').value"
$Try = "(() => { const typed = $Message; document.querySelector('.native-card .btn-primary').click(); return typed; })()"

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
        $states = [Collections.Generic.HashSet[string]]::new()
        Wait-For 'web does not open' {
            $ours = Get-Ours
            foreach ($native in $ours | Where-Object ProcessName -eq 'gitgud-native') {
                $window = [Windows]::Of($native.Id)
                if ($window -ne 0) { $null = $states.Add([Windows]::State($window)) }
            }
            $ours | Where-Object { $_.ProcessName -eq 'gitgud' -and [Windows]::Of($_.Id) -ne 0 }
        } | Out-Null
        if (-not $states.Contains('held') -or $states.Contains('held with the keyboard')) { throw "the window was: $states" }
        $null = Wait-Alone 'gitgud'
        Assert-Equal (Read-Config 'interface.json').interface 'web' 'the choice'
        Assert-Equal (Read-Config 'ipc.json').pid (Get-Ours)[0].Id 'who gud finds'
        Assert-Equal (Read-Config 'native-run.json').failures.Count 0 'the count of failures'
    }
    typing   = {
        # Whoever types on while native opens finds what the page had shown last.
        $window = Start-Typing
        $typed = Invoke-Page $Try
        $states = [Collections.Generic.HashSet[string]]::new()
        $key = 73
        while (Send-Key $key) {
            $null = $states.Add([Windows]::State($window))
            $key = 65 + ($key - 64) % 26
            Start-Sleep -Milliseconds 40
        }
        $null = Wait-Alone 'gitgud-native'
        if (-not $states.Contains('held') -or $states.Contains('held with the keyboard')) { throw "the window was: $states" }
        Stop-Ours
        $drafts = (Read-Config 'ui-state.json').values.PSObject.Properties | Where-Object Name -like 'gg.draft.*'
        Assert-Equal @($drafts.Value.summary) $typed 'the message in native'

        # When native never answers nothing is committed meanwhile, and web goes on.
        Set-Place 'typing-hang' ''
        $env:GITGUD_NATIVE_FAIL = 'hang'
        $commits = git -C $Repository rev-list --count HEAD
        $window = Start-Typing
        $typed = Invoke-Page $Try
        $end = (Get-Date).AddSeconds(4)
        while ((Get-Date) -lt $end) {
            if (-not (Send-Key 13 -Control)) { throw 'the window did not stay in front' }
            Start-Sleep -Milliseconds 150
        }
        Wait-For 'it does not say why' { Invoke-Page "!!document.querySelector('.native-card [role=alert]')" } | Out-Null
        Assert-Equal (git -C $Repository rev-list --count HEAD) $commits 'the count of commits'
        Assert-Equal (Invoke-Page $Message) $typed 'the message in web'
        Wait-For 'the keyboard does not come back' {
            $null = Send-Key 90
            Start-Sleep -Milliseconds 200
            (Invoke-Page $Message) -like "$($typed)z*"
        } 10 | Out-Null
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
$names = 'GUD_CONFIG_DIR', 'WEBVIEW2_USER_DATA_FOLDER', 'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS', 'GIT_CONFIG_GLOBAL', 'GUD_INTERFACE', 'HTTP_PROXY', 'HTTPS_PROXY', 'GITGUD_NATIVE_FAIL'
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
            $env:GITGUD_NATIVE_FAIL = $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = ''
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
