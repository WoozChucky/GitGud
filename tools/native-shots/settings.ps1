# The settings of a profile, its accounts, and cloning from them. How states are
# written is in ../native-shots.ps1.
#
# In a profile of its own: what is stored for the default one in the store of
# Windows can be that of whoever takes the pictures.
[ordered]@{
    'settings-profile'  = {
        Click 'Switch profile'; Click 'New profile…'; Enter-Text 'Pictures'; Press Enter
        See 'Clone…'; Wait 700; Click 'Settings'; Click 'Profile'; See 'Git identity'; Wait 500
    }
    'settings-general'  = { Click 'General'; See 'Language'; Wait 500 }
    'settings-edit'     = { Click 'Edit'; Wait 500 }
    'settings-tools'    = { Click 'External tools'; Wait 700 }
    'settings-ai'       = { Click 'AI'; See 'Providers'; Wait 500 }
    'settings-ai-form'  = { Click 'Ollama'; See 'Separated by commas' }
    'settings-ai-one'   = { Click 'Save'; See 'http://localhost:11434/v1'; Wait 500 }
    'settings-ai-taken' = {
        Click 'Add provider'; Enter-Text 'OLLAMA'; Press Tab; Enter-Text 'http://localhost:9/v1'; Press Enter
        See 'apart from capital letters'; Wait 500
    }
    'settings-accounts' = { Press Escape; Click 'Integrations'; See 'Trello'; Wait 500 }
    'settings-token'    = { Click 'Server…'; Wait 300; Press Escape; Click 'Sign in with browser'; See 'OAuth client ID' }
    # Not further: with a client ID, GitLab's page opens in the browser of whoever runs this.
    'clone-account'     = { Press Escape; Press Escape; Click 'Clone…'; Click 'GitLab'; See 'Connect to GitLab'; Wait 300 }
}
