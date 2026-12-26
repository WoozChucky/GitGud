# The changed files, the commit box, a commit and conflicts. How states are
# written is in ../native-shots.ps1.
[ordered]@{
    'changes-typed'     = { Click 'Commit summary'; Enter-Text 'Change the third part'; Click 'Description (optional)'; Enter-Text 'Because it was wrong.' }
    'changes-spelling'  = { Enter-Text ' The thrid one, in src/thrid.txt.'; Wait 1500 }
    'changes-folders'   = { Click 'Tree' }
    'changes-committed' = { Click 'Path'; Click 'Commit 1 staged'; See 'Committed.'; Wait 700 }
    'commit'            = { Click 'Commits'; Press Home; Press ArrowDown; Wait 700 }
    'commit-parent'     = { Press ArrowDown; Wait 700 }
    'commit-back'       = { Click 'Back to changes' }
    'conflict'          = { Click 'stopped'; See 'Continue'; Wait 700 }
    'conflicts-many'    = {
        $stopped = Join-Path $Out 'world/stopped'
        Git $stopped rebase --abort
        foreach ($branch in 'main', 'side') {
            Git $stopped checkout -q $branch
            foreach ($name in 'b', 'c', 'd', 'e') { Add-Commit $stopped "$name.txt" "$branch`n" "$name on $branch" }
        }
        Git $stopped checkout -q --detach main~5
        Git $stopped merge -q --squash side
        Git $stopped commit -q -m 'All of the side'
        & git.exe -C $stopped rebase main *> $null # stops at five conflicts
        [IO.File]::WriteAllText((Join-Path $stopped 'new.txt'), "new`n")
        [IO.File]::WriteAllText((Join-Path $stopped 'staged.txt'), "staged`n")
        Git $stopped add staged.txt
        See 'e.txt'
        Wait 1500
    }
    'conflicts-small'   = { Resize 900 600 }
}
