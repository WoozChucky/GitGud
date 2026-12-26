# The history. How states are written is in ../native-shots.ps1.
[ordered]@{
    'graph' = {
        # More branches and merges, made elsewhere: what is staged here stays so.
        $shop = Join-Path $Out 'world/shop'
        $other = Join-Path $Out 'world/other'
        Git (Split-Path $shop) clone -q shop other
        Git $other config user.name 'Grace Example'
        Git $other config user.email 'grace@example.com'
        Git $other checkout -q -b search v1.0~3
        Add-Commit $other 'search.txt' "1`n" 'Find things in the shop'
        Git $other checkout -q -b prices v1.0~1
        Add-Commit $other 'prices.txt' "1`n" 'Round prices, also those of things that nobody has bought for a long time, to whole cents'
        Git $other checkout -q search
        Add-Commit $other 'search.txt' "2`n" 'Find them faster'
        Git $other merge -q --no-ff -m 'Merge the prices into the search' prices
        Git $other checkout -q -b release v1.0
        Git $other merge -q --no-ff -m 'Merge the search' search
        Git $other tag v1.1
        Add-Commit $other 'release.txt' "1`n" 'Get ready for the release'
        Git $shop fetch -q --tags ../other search:search prices:prices release:release
        See 'Get ready for the release'
        Wait 1500
    }
    'graph-commit' = { Click 'Commits'; Press ArrowUp; Wait 700 }
    'graph-merge'  = { foreach ($step in 1..3) { Press ArrowUp }; Wait 700 }
    'graph-menu'   = { RightClick 'Commits' }
    'graph-small'  = { Press Escape; Resize 900 600 }
}
