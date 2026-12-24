//! Reading and changing the settings of the active profile.

use gud_store::{Settings, UiSettings};

use crate::Core;

impl Core {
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
        s.ui = ui;
        s.save().map_err(|e| e.to_string())
    }
}
