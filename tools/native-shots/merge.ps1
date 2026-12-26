# Solving a conflict. The web interface has a field with the whole file there, so
# only the native one shows more. How states are written is in ../native-shots.ps1.

# Only the native interface has these keys.
function global:Press-Native([int]$Key, [int]$Times = 1) {
    if ($Program -eq 'native') { foreach ($time in 1..$Times) { [Shots]::Key($Window, $Key); Wait 120 } }
}

# The native interface has what solves a conflict elsewhere: a press on the first
# line of the list opens it, and the button to abort is below the commit box.
function global:Open-Conflict {
    if ($Program -eq 'web') { [void](Await 'Open in tool' { Find-Place 'Open in tool' }); Click 'Edit' }
    else {
        [void](Await 'Open in tool' { })
        Click-At 1130, 126
        [void](Await 'Edit' { })
    }
    Wait 1500
}

function global:Stop-Merge {
    if ($Program -eq 'web') { Click 'Abort' }
    else { [void](Await 'Abort' { }); Click-At 1216, 748 }
}

# A merge with three conflicts, the second with a very long line.
function global:Start-Merge {
    $stopped = Join-Path $Out 'world/stopped'
    Git $stopped rebase --abort
    Git $stopped checkout -q main
    $long = 'let text = "' + ('a very long line that goes on ' * 20) + '";'
    $lines = { param($first, $second, $third)
        $some = (1..12 | ForEach-Object { "    let same$_ = $_; // nobody changed this" }) -join "`n"
        "fn main() {`n$first`n$some`n$second`n$some`n$third`n}`n"
    }
    Add-Commit $stopped 'main.rs' (& $lines '    one();' '    let text = "";' '    three();') 'A program'
    Git $stopped checkout -q -b 'feature/greeting'
    Add-Commit $stopped 'main.rs' (& $lines "    greet(`"hello`");`n    greet(`"you`");" "    $long" '') 'Greet everybody'
    Git $stopped checkout -q main
    Add-Commit $stopped 'main.rs' (& $lines "    count(1);`n    count(2);`n    count(3);" '    let text = "short";' '    three(3);') 'Count to three'
    Join-Merge
    # Begun to solve it: work that aborting would throw away.
    [IO.File]::AppendAllText((Join-Path $stopped 'main.rs'), "// own work`n")
}

function global:Join-Merge {
    & git.exe -C (Join-Path $Out 'world/stopped') merge 'feature/greeting' *> $null
    See 'main.rs'
    Wait 2000
}

[ordered]@{
    'merge-rebase' = { Click 'stopped'; See 'Continue'; Wait 700; Open-Conflict }
    'merge-abort'  = { Press Escape; Start-Merge; Stop-Merge; See 'Cancel' }
    'merge-kept'   = { Press Enter; See 'Bring back'; Wait 700 }
    'merge-bell'   = { Click 'Notifications'; Wait 500 }
    'merge'        = { Press Escape; Join-Merge; Open-Conflict }
    'merge-ticked' = { Press-Native 0x28 2; Press-Native 0x20; Press-Native 0x27; Press-Native 0x20; Press-Native 0x76; Press-Native 0x20 }
    'merge-small'  = { Resize 900 600 }
}
