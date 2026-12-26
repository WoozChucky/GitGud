# Takes pictures of the two interfaces in the same states, for comparing them
# side by side: same repositories, same settings, same size of the window.
#
#   pwsh tools/native-shots.ps1                        all states
#   pwsh tools/native-shots.ps1 -Views graph,code      those of these views
#   pwsh tools/native-shots.ps1 -States menu-tab,bell  only these
#   pwsh tools/native-shots.ps1 -Only native           the web pictures stay
#
# Everything happens in a folder of its own (-Out, by default in the temporary
# folder, one for each copy of the sources): <state>.web.png, <state>.native.png
# and <state>.png with both, the web interface on the left. Both programs have to
# be built (tools/build.ps1). Runs wait for each other, also those of other
# copies. The web program makes itself the one that opens gitgud:// links. Who did
# before is put back at the end, or by the next run if this one is killed, so no
# other debug build may be started meanwhile.
#
# A host of repositories runs on this computer (native-shots/host.mjs, with Node).
# Both programs have an account there, whose made-up token is in the Credential
# Manager under a name that only this folder has, and is removed at the end. A
# state that wants it gives `shop` its address, $Hosted, as `origin`.
#
# The web interface goes first and says where things are. The native one then gets
# the same clicks at the same places, so it also shows when something moved. The
# mouse and the keyboard of the user are never used.
param(
    [string[]]$Views,
    [string[]]$States,
    [ValidateSet('both', 'web', 'native')][string]$Only = 'both',
    [string]$Out = (Join-Path ([IO.Path]::GetTempPath()) "gitgud-shots-$(Split-Path (Split-Path $PSScriptRoot) -Leaf)"),
    [string]$Web = (Join-Path $PSScriptRoot '..\target\debug\gitgud.exe'),
    [string]$Native = (Join-Path $PSScriptRoot '..\target\debug\gitgud-native.exe'),
    [int]$Port = 9333,
    [int]$HostPort = 9444
)

$ErrorActionPreference = 'Stop'

# ---- the states ----
#
# Each view has a file in the folder native-shots, which gives back a table of
# states by name. No name may be there twice. Both programs start anew for each
# file, with the repository `shop` in front; within the file each state begins
# where the one before it ended. `Click` takes the name of something: its label,
# tooltip or text. It waits until that can be pressed, and `See` until a text is; the
# native interface cannot be asked and gets as long as the web interface took.
$Groups = [ordered]@{}
foreach ($file in Get-ChildItem (Join-Path $PSScriptRoot 'native-shots') -Filter '*.ps1') { $Groups[$file.BaseName] = & $file.FullName }
$known = @($Groups.Values | ForEach-Object { $_.Keys })
$twice = $known | Group-Object | Where-Object Count -gt 1 | ForEach-Object Name
if ($twice) { throw "There is more than one state $twice" }
$wanted = @($States -split ',' | Where-Object { $_ })
$unknown = $wanted | Where-Object { $_ -notin $known }
if ($unknown) { throw "There is no state $unknown. There are: $($known -join ', ')" }
foreach ($view in $Views -split ',' | Where-Object { $_ }) {
    if (-not $Groups.Contains($view)) { throw "There is no view $view. There are: $($Groups.Keys -join ', ')" }
    $wanted += $Groups[$view].Keys
}
if (-not $wanted) { $wanted = $known }

# ---- windows ----

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class Shots {
    delegate bool Each(IntPtr window, IntPtr data);
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] struct Dot { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct Header {
        public int Size, Width, Height; public short Planes, Bits;
        public int Compression, Bytes, X, Y, Used, Important, Room;
    }
    [DllImport("user32")] static extern bool EnumWindows(Each each, IntPtr data);
    [DllImport("user32")] static extern int GetWindowThreadProcessId(IntPtr window, out int process);
    [DllImport("user32")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int size);
    [DllImport("dwmapi")] static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out int value, int size);
    [DllImport("user32")] static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32")] static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32")] static extern bool ClientToScreen(IntPtr window, ref Dot dot);
    [DllImport("user32")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, int flags);
    [DllImport("user32")] static extern int GetDpiForWindow(IntPtr window);
    [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32")] static extern bool PostMessage(IntPtr window, int message, IntPtr first, IntPtr second);
    [DllImport("user32")] static extern int MapVirtualKey(int key, int kind);
    [DllImport("user32")] static extern bool PrintWindow(IntPtr window, IntPtr target, int flags);
    [DllImport("user32")] static extern IntPtr GetDC(IntPtr window);
    [DllImport("user32")] static extern int ReleaseDC(IntPtr window, IntPtr target);
    [DllImport("gdi32")] static extern IntPtr CreateCompatibleDC(IntPtr target);
    [DllImport("gdi32")] static extern IntPtr CreateCompatibleBitmap(IntPtr target, int width, int height);
    [DllImport("gdi32")] static extern IntPtr SelectObject(IntPtr target, IntPtr what);
    [DllImport("gdi32")] static extern bool DeleteObject(IntPtr what);
    [DllImport("gdi32")] static extern bool DeleteDC(IntPtr target);
    [DllImport("gdi32")] static extern int GetDIBits(IntPtr target, IntPtr bitmap, int start, int lines, byte[] pixels, ref Header header, int usage);

    static void InPixels() { SetThreadDpiAwarenessContext((IntPtr)(-4)); }

    // The window of a process, once it can be seen.
    public static IntPtr Find(int process) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((window, _) => {
            int owner, cloaked;
            GetWindowThreadProcessId(window, out owner);
            if (owner != process || !IsWindowVisible(window)) return true;
            var text = new StringBuilder(64);
            GetWindowText(window, text, 64);
            DwmGetWindowAttribute(window, 14, out cloaked, 4);
            if (text.ToString().StartsWith("GitGud") && cloaked == 0) found = window;
            return found == IntPtr.Zero;
        }, IntPtr.Zero);
        return found;
    }

    public static double Scale(IntPtr window) { InPixels(); return GetDpiForWindow(window) / 96.0; }

    // Gives what is inside of the frame this size, and leaves the focus alone.
    public static void Resize(IntPtr window, int width, int height) {
        InPixels();
        Rect whole, client;
        GetWindowRect(window, out whole); GetClientRect(window, out client);
        double scale = GetDpiForWindow(window) / 96.0;
        int w = (int)(width * scale) + whole.Right - whole.Left - client.Right;
        int h = (int)(height * scale) + whole.Bottom - whole.Top - client.Bottom;
        SetWindowPos(window, IntPtr.Zero, 0, 0, w, h, 0x16); // where it is, no activation
    }

    public static void Mouse(IntPtr window, int message, int buttons, double x, double y) {
        InPixels();
        double scale = GetDpiForWindow(window) / 96.0;
        PostMessage(window, message, (IntPtr)buttons, (IntPtr)(((int)(y * scale) << 16) | (int)(x * scale)));
    }

    public static void Key(IntPtr window, int key) {
        int code = MapVirtualKey(key, 0) << 16;
        PostMessage(window, 0x100, (IntPtr)key, (IntPtr)(1 | code));
        PostMessage(window, 0x101, (IntPtr)key, (IntPtr)unchecked((int)0xC0000001 | code));
    }

    public static void Letter(IntPtr window, char letter) { PostMessage(window, 0x102, (IntPtr)letter, (IntPtr)1); }

    public static void Close(IntPtr window) { PostMessage(window, 0x10, IntPtr.Zero, IntPtr.Zero); }

    // What is inside of the frame, as BGRA.
    public static byte[] Picture(IntPtr window, out int width, out int height) {
        InPixels();
        Rect whole, client; var corner = new Dot();
        GetWindowRect(window, out whole); GetClientRect(window, out client); ClientToScreen(window, ref corner);
        int w = whole.Right - whole.Left, h = whole.Bottom - whole.Top;
        width = client.Right; height = client.Bottom;
        IntPtr screen = GetDC(IntPtr.Zero), target = CreateCompatibleDC(screen);
        IntPtr bitmap = CreateCompatibleBitmap(screen, w, h), before = SelectObject(target, bitmap);
        PrintWindow(window, target, 2);
        SelectObject(target, before);
        var header = new Header { Size = 40, Width = w, Height = -h, Planes = 1, Bits = 32 };
        var pixels = new byte[w * h * 4];
        GetDIBits(target, bitmap, 0, h, pixels, ref header, 0);
        DeleteObject(bitmap); DeleteDC(target); ReleaseDC(IntPtr.Zero, screen);
        var inside = new byte[width * height * 4];
        int left = corner.X - whole.Left, top = corner.Y - whole.Top;
        for (int y = 0; y < height; y++)
            Buffer.BlockCopy(pixels, ((y + top) * w + left) * 4, inside, y * width * 4, width * 4);
        for (int at = 3; at < inside.Length; at += 4) inside[at] = 255;
        return inside;
    }
}
'@

Add-Type -AssemblyName System.Drawing

function Save-Picture([IntPtr]$Window, [string]$File) {
    $width = 0; $height = 0
    $pixels = [Shots]::Picture($Window, [ref]$width, [ref]$height)
    $picture = [Drawing.Bitmap]::new($width, $height)
    $all = [Drawing.Rectangle]::new(0, 0, $width, $height)
    $data = $picture.LockBits($all, 'WriteOnly', 'Format32bppArgb')
    [Runtime.InteropServices.Marshal]::Copy($pixels, 0, $data.Scan0, $pixels.Length)
    $picture.UnlockBits($data)
    $picture.Save($File)
    $picture.Dispose()
}

function Join-Pictures([string]$Left, [string]$Right, [string]$File) {
    $a = [Drawing.Image]::FromFile($Left); $b = [Drawing.Image]::FromFile($Right)
    $both = [Drawing.Bitmap]::new($a.Width + $b.Width + 8, [Math]::Max($a.Height, $b.Height))
    $canvas = [Drawing.Graphics]::FromImage($both)
    $canvas.Clear([Drawing.Color]::Magenta)
    $canvas.DrawImage($a, 0, 0, $a.Width, $a.Height)
    $canvas.DrawImage($b, $a.Width + 8, 0, $b.Width, $b.Height)
    $canvas.Dispose(); $a.Dispose(); $b.Dispose()
    $both.Save($File); $both.Dispose()
}

# ---- the web page, over the debugging port of WebView2 ----

function Send-Page([string]$Method, [hashtable]$Params = @{}) {
    $script:Calls++
    $text = @{ id = $script:Calls; method = $Method; params = $Params } | ConvertTo-Json -Depth 9 -Compress
    $bytes = [ArraySegment[byte]]::new([Text.Encoding]::UTF8.GetBytes($text))
    $none = [Threading.CancellationToken]::None
    [void]$Socket.SendAsync($bytes, 'Text', $true, $none).Wait(10000)
    $buffer = [byte[]]::new(65536)
    while ($true) {
        $answer = [IO.MemoryStream]::new()
        do {
            $read = $Socket.ReceiveAsync([ArraySegment[byte]]::new($buffer), $none)
            if (-not $read.Wait(20000)) { throw "The page does not answer to $Method" }
            $answer.Write($buffer, 0, $read.Result.Count)
        } until ($read.Result.EndOfMessage)
        $answer = [Text.Encoding]::UTF8.GetString($answer.ToArray()) | ConvertFrom-Json
        if ($answer.id -eq $script:Calls) { return $answer.result }
    }
}

# The middle of the last thing with this name that can be pressed there, in the
# pixels of the page. Nothing when there is none: a message that slides in covers
# a button for a moment.
function Find-Place([string]$Name) {
    $code = @'
(name => {
  const names = e => [e.getAttribute('aria-label'), e.title, e.placeholder, e.textContent.trim(), e.querySelector?.('.repo-tab-name')?.textContent];
  const middle = e => { const box = e.getBoundingClientRect(); return [box.x + box.width / 2, box.y + box.height / 2]; };
  const all = [...document.querySelectorAll('button, input, textarea, [role]:not([role=tablist]), .change-row, .change-path, .pulls-row')].filter(e => e.getClientRects().length && names(e).includes(name));
  const free = all.findLast(e => e.contains(document.elementFromPoint(...middle(e))));
  return free ? middle(free) : null;
})(NAME)
'@
    $code = $code.Replace('NAME', (ConvertTo-Json $Name))
    (Send-Page 'Runtime.evaluate' @{ expression = $code; returnByValue = $true }).result.value
}

# ---- what a state is made of ----

function Wait([int]$Milliseconds) { Start-Sleep -Milliseconds $Milliseconds }

# Looks in the page until something is there. The native interface gets the same
# answer after the same time.
function Await([string]$What, [scriptblock]$Look) {
    # Counted, because the same name can be somewhere else later.
    $script:Asked++
    $key = "$State $Asked $What"
    if ($Program -eq 'web') {
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $found = Wait-For "'$What' in the state '$State'" $Look
        $Places[$key] = @{ found = $found; after = $clock.ElapsedMilliseconds }
    } else {
        if (-not $Places.Contains($key)) { throw "Nobody knows where '$What' is: run the web interface first" }
        Wait $Places[$key].after
        $found = $Places[$key].found
    }
    $found
}

function See([string]$Text) {
    # Without its case, which the look of a caption changes.
    $code = "document.body.innerText.toLowerCase().includes($(ConvertTo-Json $Text.ToLower()))"
    [void](Await $Text { (Send-Page 'Runtime.evaluate' @{ expression = $code; returnByValue = $true }).result.value })
}

function Click([string]$Name, [string]$Button = 'left') {
    Click-At (Await $Name { Find-Place $Name }) $Button
}

# For what has no name, such as a place in the code.
function Click-At([double[]]$Place, [string]$Button = 'left') {
    if ($Program -eq 'web') {
        foreach ($type in 'mouseMoved', 'mousePressed', 'mouseReleased') {
            $down = $type -ne 'mouseMoved'
            $event = @{ type = $type; x = $place[0]; y = $place[1]; button = $(if ($down) { $Button } else { 'none' }); clickCount = [int]$down }
            [void](Send-Page 'Input.dispatchMouseEvent' $event)
        }
    } else {
        $down, $up, $held = if ($Button -eq 'left') { 0x201, 0x202, 1 } else { 0x204, 0x205, 2 }
        [Shots]::Mouse($Window, 0x200, 0, $place[0], $place[1]); Wait 60
        [Shots]::Mouse($Window, $down, $held, $place[0], $place[1]); Wait 60
        [Shots]::Mouse($Window, $up, 0, $place[0], $place[1])
    }
    Wait 250
}

# With the middle button, which selects a column in code.
function Pull-Middle([double[]]$From, [double[]]$To) {
    if ($Program -eq 'web') {
        foreach ($step in ('mouseMoved', $From), ('mousePressed', $From), ('mouseMoved', $To), ('mouseReleased', $To)) {
            $event = @{ type = $step[0]; x = $step[1][0]; y = $step[1][1]; button = 'middle'; buttons = 4; clickCount = 1 }
            [void](Send-Page 'Input.dispatchMouseEvent' $event)
        }
    } else {
        foreach ($step in (0x200, 0, $From), (0x207, 16, $From), (0x200, 16, $To), (0x208, 0, $To)) {
            [Shots]::Mouse($Window, $step[0], $step[1], $step[2][0], $step[2][1]); Wait 60
        }
    }
    Wait 250
}

# Until nothing moves any more, except what turns for ever, and that is drawn.
function Wait-Drawn {
    if ($Program -eq 'web') {
        $code = @'
(async () => {
  const moving = document.getAnimations().filter(a => a.effect.getComputedTiming().endTime !== Infinity);
  await Promise.allSettled(moving.map(a => a.finished));
  for (let frame = 0; frame < 2; frame++) await new Promise(requestAnimationFrame);
})()
'@
        [void](Send-Page 'Runtime.evaluate' @{ expression = $code; awaitPromise = $true })
    }
    Wait 500 # until it is on the screen; the native message slides in for 180
}

function RightClick([string]$Name) { Click $Name right }

function Press([string]$Key) {
    $code = @{ Escape = 27; Enter = 13; ArrowDown = 40; ArrowUp = 38; Home = 36; PageDown = 34; Tab = 9 }[$Key]
    if ($Program -eq 'web') {
        $event = @{ key = $Key; code = $Key; windowsVirtualKeyCode = $code }
        if ($Key -eq 'Enter') { $event.text = "`r" }
        [void](Send-Page 'Input.dispatchKeyEvent' ($event + @{ type = 'keyDown' }))
        [void](Send-Page 'Input.dispatchKeyEvent' ($event + @{ type = 'keyUp' }))
    } else { [Shots]::Key($Window, $code) }
    Wait 200
}

function Enter-Text([string]$Text) {
    if ($Program -eq 'web') { [void](Send-Page 'Input.insertText' @{ text = $Text }) }
    else { foreach ($letter in $Text.ToCharArray()) { [Shots]::Letter($Window, $letter); Wait 15 } }
    Wait 250
}

function Resize([int]$Width, [int]$Height) { [Shots]::Resize($Window, $Width, $Height); Wait 700 }

# ---- repositories and settings ----

function Git([string]$Folder) {
    $output = & git.exe -C $Folder @args 2>&1
    if ($LASTEXITCODE -ne 0) { throw "git $args in ${Folder}: $output" }
}

function New-Repo([string]$Path) {
    [void](New-Item -ItemType Directory $Path)
    Git $Path init -q -b main
    foreach ($pair in ('user.name', 'Ada Example'), ('user.email', 'ada@example.com'), ('commit.gpgsign', 'false'), ('core.autocrlf', 'false')) {
        Git $Path config $pair[0] $pair[1]
    }
}

# Always the same dates, so that all pictures of a state are comparable.
function Add-Commit([string]$Path, [string]$File, [string]$Text, [string]$Message) {
    $script:Commits++
    $env:GIT_AUTHOR_DATE = $env:GIT_COMMITTER_DATE = '2026-01-02T03:{0:00}:00Z' -f $script:Commits
    [IO.File]::WriteAllText((Join-Path $Path $File), $Text)
    Git $Path add $File
    Git $Path commit -q -m $Message
}

function New-World([string]$Root) {
    $script:Commits = 0
    [void](New-Item -ItemType Directory $Root)
    $shop, $stopped, $empty, $gone = 'shop', 'stopped', 'empty', 'gone' | ForEach-Object { Join-Path $Root $_ }
    New-Repo $shop
    Add-Commit $shop 'README.md' "# Shop`n" 'Start the shop'
    foreach ($number in 1..8) { Add-Commit $shop "part$number.txt" "$number`n" "Add part $number" }
    Git $shop tag v1.0
    Git $Root clone -q --bare shop origin.git
    Git $shop remote add origin ../origin.git
    Git $shop checkout -q -b theirs
    Add-Commit $shop 'theirs.txt' "x`n" 'Something of somebody else'
    Git $shop push -q origin theirs:main
    Git $shop checkout -q main
    Git $shop fetch -q origin
    Git $shop branch -q -u origin/main
    Add-Commit $shop 'mine.txt' "x`n" 'Not pushed yet'
    [IO.File]::WriteAllText((Join-Path $shop 'part1.txt'), "stashed`n")
    Git $shop stash push -q -m 'For later'
    foreach ($file in 'part2.txt', 'part3.txt', 'new.txt') { [IO.File]::WriteAllText((Join-Path $shop $file), "changed`n") }
    Git $shop add part3.txt

    New-Repo $stopped
    Add-Commit $stopped 'a.txt' "one`n" 'First'
    Git $stopped checkout -q -b side
    Add-Commit $stopped 'a.txt' "side`n" 'On the side'
    Git $stopped checkout -q main
    Add-Commit $stopped 'a.txt' "main`n" 'On main'
    Git $stopped checkout -q side
    & git.exe -C $stopped rebase main *> $null # stops at the conflict
    New-Repo $empty

    $settings = Join-Path $Root 'config'
    [void](New-Item -ItemType Directory $settings)
    $text = "[ui]`nlocale = `"en`"`n`n[ui.display]`ngraph_avatars = false`n`n[hosting]`ngithub_base_url = 'http://127.0.0.1:$HostPort'`n`n[session]`nactive = '$shop'`n"
    foreach ($path in $stopped, $empty, $shop, $gone) { $text += "`n[[session.tabs]]`npath = '$path'`n" }
    # Only there, so that the pictures of the other views stay as they are.
    Remove-Tokens
    Save-Token github
    if ($View -eq 'issues') {
        Save-Token jira
        $text += "`n[jira]`nsite_url = 'http://127.0.0.1:$HostPort'`n`n[ai]`nactive = 'Example AI'`nuser_instructions = ''`n"
        $text += "`n[[ai.providers]]`nname = 'Example AI'`nbase_url = 'http://127.0.0.1:$HostPort/ai'`nmodels = ['one']`n"
    }
    [IO.File]::WriteAllText((Join-Path $settings 'settings.toml'), $text)
    # Chosen, so that the web interface does not offer the other one in the pictures.
    [IO.File]::WriteAllText((Join-Path $settings 'interface.json'), '{"interface":"web"}')
    $settings
}

# ---- the host ----

$Hosted = "http://127.0.0.1:$HostPort/example/shop.git"

# What the names of all logins begin with that the vault of GitGud keeps for the
# config folder of the pictures.
function Get-TokenStart {
    $folder = [Text.Encoding]::UTF8.GetBytes((Join-Path $Out 'world\config'))
    $hash = [Security.Cryptography.SHA256]::HashData($folder)
    'test-' + [Convert]::ToHexString($hash).ToLower().Substring(0, 8) + '/'
}

function Save-Token([string]$Of) {
    & cmdkey.exe /generic:"$(Get-TokenStart)int:$Of.GitGud" /user:int:$Of /pass:made-up *> $null
    if ($LASTEXITCODE -ne 0) { throw 'The token for the host could not be saved' }
}

# Also those that the programs have saved, or a run that was killed.
function Remove-Tokens {
    $mine = '=(' + [regex]::Escape((Get-TokenStart)) + '.+?)\s*$'
    foreach ($line in & cmdkey.exe /list) {
        if ($line -match $mine) { & cmdkey.exe /delete:"$($Matches[1])" *> $null }
    }
}

function Start-Hosting {
    $script:Hosting = Start-Process node -ArgumentList "`"$(Join-Path $PSScriptRoot 'native-shots/host.mjs')`"", $HostPort -PassThru -WindowStyle Hidden
}

function Stop-Hosting {
    if ($Hosting -and -not $Hosting.HasExited) { Stop-Process -Id $Hosting.Id -Force }
    Remove-Tokens
}

# ---- a run ----

function Start-Program([string]$Which) {
    $script:Program = $Which
    $script:Asked = 0
    $script:State = "start of $View"
    $root = Join-Path $Out "world"
    # What the program before this one started may take a moment to end.
    for ($try = 0; Test-Path $root; $try++) {
        try { Remove-Item -Recurse -Force $root } catch { if ($try -gt 50) { throw }; Start-Sleep -Milliseconds 200 }
    }
    $env:GUD_CONFIG_DIR = New-World $root
    $file = if ($Which -eq 'web') { $Web } else { $Native }
    if ($Which -eq 'web') {
        $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $root 'webview'
        $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$Port --host-resolver-rules=`"MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost, EXCLUDE tauri.localhost`""
    }
    # Each program itself, also when the other one is beside it.
    $env:GUD_INTERFACE = $Which
    # Nothing here may reach the network.
    $env:HTTP_PROXY = $env:HTTPS_PROXY = 'http://127.0.0.1:9'
    $env:NO_PROXY = '127.0.0.1'
    $script:Process = Start-Process $file -WorkingDirectory $root -PassThru -RedirectStandardError (Join-Path $Out "$Which.log") -RedirectStandardOutput (Join-Path $Out "$Which.out")
    $script:Window = Wait-For "the window of the $Which interface" { $found = [Shots]::Find($Process.Id); if ($found -ne [IntPtr]::Zero) { $found } }
    if ($Which -eq 'web') {
        $page = Wait-For 'its page' {
            try { (Invoke-RestMethod "http://127.0.0.1:$Port/json" -NoProxy) | Where-Object { $_.type -eq 'page' -and $_.url -match 'tauri' } } catch { }
        }
        $script:Calls = 0
        $script:Socket = [Net.WebSockets.ClientWebSocket]::new()
        $Socket.Options.Proxy = $null
        [void]$Socket.ConnectAsync($page.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait(10000)
    }
    See 'Not pushed yet'
    Resize 1280 800
    Wait 2000
}

function Wait-For([string]$What, [scriptblock]$Look) {
    $end = [DateTime]::Now.AddSeconds(60)
    while ([DateTime]::Now -lt $end) {
        if ($Process.HasExited) { throw "The program ended: see $Out" }
        $found = & $Look
        if ($found) { return $found }
        Start-Sleep -Milliseconds 50
    }
    throw "Waited too long for $What"
}

function Stop-Program {
    if ($Process -and -not $Process.HasExited) {
        [Shots]::Close($Window)
        if (-not $Process.WaitForExit(8000)) { Stop-Process -Id $Process.Id -Force }
    }
}

# ---- who opens gitgud:// links ----
#
# The web program only writes over what is there, and so does the way back: the
# key of the user is never deleted, whenever this is stopped. A file that is
# still there is from a run that was killed, of whichever copy of the sources.
$Links = 'Software\Classes\gitgud'
$Kept = Join-Path ([IO.Path]::GetTempPath()) 'gitgud-shots-links.reg'

# Whether there was anything to keep. Without a file to put it back from, the web
# program must not start.
function Save-Links {
    if (Test-Path $Kept) { Restore-Links }
    $there = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($Links) # throws when it cannot be read
    if (-not $there) { return $false }
    $there.Dispose()
    $new = "$Kept.new"
    if (Test-Path $new) { Remove-Item $new }
    & reg export "HKCU\$Links" $new /y *> $null
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $new -PathType Leaf) -or (Get-Item $new).Length -eq 0) {
        throw "HKCU\$Links could not be saved to $new, so the web program was not started"
    }
    Move-Item $new $Kept # only a whole file has this name
    $true
}

function Restore-Links {
    if (-not (Test-Path $Kept)) { throw "$Kept is gone: start your own GitGud once, and it opens gitgud:// links again" }
    & reg import $Kept *> $null
    if ($LASTEXITCODE -ne 0) { throw "HKCU\$Links could not be put back. Import $Kept by hand" }
    Remove-Item $Kept
}

# One run at a time: they share the port and what is registered.
$turn = [Threading.Mutex]::new($false, 'gitgud-native-shots')
try {
    if (-not $turn.WaitOne(0)) {
        Write-Host 'Another run is not done yet: waiting for it'
        [void]$turn.WaitOne()
    }
} catch [Threading.AbandonedMutexException] { } # that one was ended, and this one has its turn
[void](New-Item -ItemType Directory -Force $Out)
$placesFile = Join-Path $Out 'places.json'
$Places = @{}
if (Test-Path $placesFile) { $Places = Get-Content -Raw $placesFile | ConvertFrom-Json -AsHashtable }
$names = 'GUD_CONFIG_DIR', 'GUD_INTERFACE', 'GUD_SOCKET_PORT', 'WEBVIEW2_USER_DATA_FOLDER', 'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS', 'HTTP_PROXY', 'HTTPS_PROXY', 'NO_PROXY', 'GIT_AUTHOR_DATE', 'GIT_COMMITTER_DATE'
$before = @{}
foreach ($name in $names) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
$env:GUD_SOCKET_PORT = $null

try {
    Start-Hosting
    foreach ($which in $(if ($Only -eq 'both') { 'web', 'native' } else { $Only })) {
        if ($which -eq 'web') { $hadLinks = Save-Links }
        try {
            foreach ($View in $Groups.Keys) {
                $group = $Groups[$View]
                if (-not ($group.Keys | Where-Object { $_ -in $wanted })) { continue }
                try {
                    Start-Program $which
                    foreach ($State in $group.Keys) {
                        & $group[$State]
                        if ($State -in $wanted) {
                            Wait-Drawn
                            Save-Picture $Window (Join-Path $Out "$State.$which.png")
                        }
                    }
                } finally { Stop-Program }
            }
        } finally {
            if ($which -eq 'web') {
                if ($hadLinks) { Restore-Links } else { & reg delete "HKCU\$Links" /f *> $null }
                $Places | ConvertTo-Json -Depth 5 | Set-Content $placesFile
            }
        }
    }
} finally {
    Stop-Hosting
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
    $turn.ReleaseMutex()
}

foreach ($State in $wanted) {
    $web, $native = 'web', 'native' | ForEach-Object { Join-Path $Out "$State.$_.png" }
    if ((Test-Path $web) -and (Test-Path $native)) { Join-Pictures $web $native (Join-Path $Out "$State.png") }
}
Write-Host "The pictures are in $Out"
