# The changed files, the commit box, a commit and conflicts. How states are
# written is in ../native-shots.ps1.
[ordered]@{
    'changes-typed'     = { Click 'Commit summary'; Enter-Text 'Change the third part'; Click 'Description (optional)'; Enter-Text 'Because it was wrong.' }
    'changes-folders'   = { Click 'Tree' }
    'changes-committed' = { Click 'Path'; Click 'Commit 1 staged'; See 'Committed.'; Wait 700 }
    'commit'            = { Click 'Commits'; Press Home; Press ArrowDown; Wait 700 }
    'commit-parent'     = { Press ArrowDown; Wait 700 }
    'commit-back'       = { Click 'Back to changes' }
    'conflict'          = { Click 'stopped'; See 'Continue'; Wait 700 }
}
