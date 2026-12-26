# Pull requests in the sidebar, the form for a new one, and those of all
# repositories. How states are written is in ../native-shots.ps1.
[ordered]@{
    'pulls-list'   = {
        $shop = Join-Path $Out 'world/shop'
        Git $shop update-ref refs/remotes/origin/keep-cart main
        Git $shop remote set-url origin $Hosted
        Click 'Pull requests'
        See 'Count parts only once'
    }
    'pulls-create' = { RightClick 'keep-cart'; Click 'Start a pull request'; See 'market/shop'; Wait 1500 }
    'pulls-detail' = {
        Press Escape
        # The others leave their room to them.
        foreach ($section in 'Branches2', 'Remotes2', 'Stashes1') { Click $section }
        Click '#24Keep the cart when the page is read again'
        See 'it is quick'
        Wait 700
    }
    'pulls-merge'  = { Click 'Merge'; Wait 300 }
    'pulls-whole'  = { Press Escape; Resize 1280 1400 }
    'focus'        = { Resize 1280 800; Click 'Focus'; See 'renovate'; Wait 500 }
}
