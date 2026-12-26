# What Git asks while it works. How states are written is in ../native-shots.ps1.
[ordered]@{
    'rebase-steps' = {
        $shop = Join-Path $Out 'world/shop'
        Git $shop commit -q -a -m 'Change two parts'
        Git $shop branch old v1.0~3
        See 'Change two parts'
        RightClick 'oldlocal'
        Click 'Interactive rebase main onto old'
        See 'Interactive rebase — edit todo'
        Wait 700
    }
    # The first line goes down, then its message is asked for.
    'rebase-moved'   = { Press Enter; Wait 700 }
    'rebase-message' = { Press Tab; Press ArrowDown; Click 'Apply'; See 'Commit message'; Wait 700 }
}
