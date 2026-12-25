//! Reading and changing the settings of the active profile.

use gud_store::{DamagedFile, Settings, UiSettings};

use crate::{Core, ProfileId};

impl Core {
    /// The damaged settings files GitGud uses defaults for. Each is told once;
    /// ask after the start and after switching the profile.
    pub fn take_damaged_settings(&self) -> Vec<DamagedFile> {
        let mut files = self.damaged();
        let new =
            files.iter_mut().filter_map(|(file, told)| (!std::mem::replace(told, true)).then_some(file));
        new.map(|file| file.clone()).collect()
    }

    /// Whole settings snapshot; the frontend reads `ui` from it. Cloned under
    /// the lock so the borrow never escapes. Fails while they could not be
    /// loaded; nothing can be changed until this succeeds.
    pub fn get_settings(&self) -> Result<Settings, String> {
        self.load()?;
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        Ok(s.clone())
    }

    /// Replace the `ui` subset wholesale. The settings view is the only mutator
    /// of `ui` (ai_* / add_recent touch their own fields), so a
    /// whole-struct replace has no lost-update window.
    pub fn set_ui_settings(&self, profile: ProfileId, ui: UiSettings) -> Result<(), String> {
        let mut s = self.settings_of(&profile)?;
        self.change_settings(&mut s, |s| s.ui = ui)
    }
}
