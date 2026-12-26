# The sidebar. How states are written is in ../native-shots.ps1.
[ordered]@{
    'side-click'  = { Click 'For later' }
    'side-menu'   = { RightClick 'For later' }
    # The text of its line: the branch and its badge.
    'side-hidden' = { Press Escape; RightClick 'theirslocal'; Click 'Hide in graph'; Wait 1000 }
    'side-filter' = {
        RightClick 'theirslocal'; Click 'Show in graph'; Wait 1000
        Click 'Filter branches, tags, stashes…'; Enter-Text 'ma'
    }
}
