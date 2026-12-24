# The window around the views. How states are written is in ../native-shots.ps1.
[ordered]@{
    'changes'      = { }
    'menu-tab'     = { RightClick 'shop' }
    'menu-more'    = { Press Escape; Click 'More actions' }
    'menu-profile' = { Press Escape; Click 'Switch profile' }
    'form'         = { Click 'New profile…' }
    'branch'       = { Press Escape; Click 'Branch' }
    'bell'         = { Press Escape; Click 'Notifications' }
    'shortcuts'    = { Press Escape; Click 'Shortcuts' }
    'about'        = { Press Escape; Click 'About GitGud' }
    'fetched'      = { Press Escape; Click 'Fetch'; See 'Fetched.' }
    'output'       = { Click 'Send your commits to the upstream branch'; Click 'Last command failed' }
    'small'        = { Click 'Last command failed'; Resize 900 600 }
    'small-menu'   = { Click 'More actions' }
    'stopped'      = { Press Escape; Resize 1280 800; Click 'stopped'; See 'Continue' }
    'empty'        = { Click 'empty'; See 'No commits yet' }
    'home'         = { Click 'Repositories'; See 'Discovered' }
    'home-search'  = { Click 'Search repositories'; Enter-Text 'sho' }
    'home-nothing' = { Enter-Text 'xyz' }
    'clone'        = { Click 'Clone…'; See 'Clone into' }
    'clone-typed'  = { Click 'https://github.com/owner/repo.git'; Enter-Text 'https://example.com/some/project.git' }
    'find'         = { Click 'Find' }
}
