//! Reading and changing the settings of the active profile.

use gud_store::{DamagedFile, Settings, UiSettings};

use crate::Core;

impl Core {
    /// The settings files GitGud could not read and uses defaults for. Each is
    /// told once; ask after the start and after switching the profile.
    pub fn take_damaged_settings(&self) -> Vec<DamagedFile> {
        let (files, told) = &mut *self.damaged();
        let new = files[*told..].to_vec();
        *told = files.len();
        new
    }

    /// Whole settings snapshot; the frontend reads `ui` from it. Cloned under
    /// the lock so the borrow never escapes.
    pub fn get_settings(&self) -> Result<Settings, String> {
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        Ok(s.clone())
    }

    /// Replace the `ui` subset wholesale. The settings view is the only mutator
    /// of `ui` (ai_* / add_recent touch their own fields), so a
    /// whole-struct replace has no lost-update window.
    pub fn set_ui_settings(&self, ui: UiSettings) -> Result<(), String> {
        let mut s = self.settings().lock().map_err(|e| e.to_string())?;
        s.change(|s| s.ui = ui).map_err(|e| e.to_string())
    }
}
