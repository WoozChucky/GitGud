# Issues and tickets in the sidebar, where branches have been, and what the AI
# writes. How states are written is in ../native-shots.ps1.
[ordered]@{
    # The others leave their room to them.
    'issues-list'   = {
        Git (Join-Path $Out 'world/shop') remote set-url origin $Hosted
        foreach ($section in 'Branches2', 'Remotes1', 'Stashes1') { Click $section }
        Click 'GitHub issues'
        See 'A voucher is taken twice'
        Wait 500
    }
    'issues-dialog' = { Click '#31A voucher is taken twice'; See 'every second time'; Wait 500 }
    'issues-branch' = { Click 'Create branch'; Wait 500 }
    'jira-list'     = {
        Press Escape
        Click 'GitHub issues3'
        Click 'Jira'
        See 'Send a mail when it is sent'
        Wait 500
    }
    'jira-ticket'   = { Click 'SHOP-7Send a mail when it is sentIn progress'; See 'Tried with two carts'; Wait 700 }
    'reflog'        = { Click 'More actions'; Click 'Reflog: recover lost commits…'; See 'HEAD@{0}'; Wait 700 }
    'ai-writes'     = { Press Escape; Click 'Write with AI'; Wait 1500 }
    'ai-explains'   = {
        Click 'Commits'
        Press ArrowUp
        Click 'Explain'
        See 'only one of them'
        Wait 700
    }
}
