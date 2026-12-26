//! Reading and changing the settings of the active profile.

use gud_store::{DamagedFile, Settings, UiSettings};

use crate::{Core, ProfileId};

impl Core {
    /// The damaged settings files GitGud uses defaults for. Each is told once;
    /// ask after the start, after switching the profile, and when an event says
    /// that there is one.
    pub fn take_damaged_settings(&self) -> Vec<DamagedFile> {
        let mut files = self.damaged();
        let new = files.iter().filter(|one| !one.is_told).map(|one| one.file.clone()).collect();
        files.iter_mut().for_each(|one| one.is_told = true);
        files.retain(|one| !one.is_replaced);
        new
    }

    /// Whole settings snapshot; the frontend reads `ui` from it. Cloned under
    /// the lock so the borrow never escapes. Fails while they could not be
    /// loaded; nothing can be changed until this succeeds.
    pub fn get_settings(&self) -> Result<Settings, String> {
        self.load()?;
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        Ok(s.clone())
    }

    /// Saves what an interface changed in the preferences from `before` to `ui`,
    /// and gives back all of them: others may have changed something else, in
    /// another GitGud or in the file.
    pub fn set_ui_settings(
        &self,
        profile: ProfileId,
        before: UiSettings,
        ui: UiSettings,
    ) -> Result<UiSettings, String> {
        let mut s = self.settings_of(&profile)?;
        let mut failed = None;
        self.change_settings(&mut s, |s| match s.ui.with_changes(&before, &ui) {
            Ok(changed) => s.ui = changed,
            Err(e) => failed = Some(e.to_string()),
        })?;
        failed.map_or_else(|| Ok(s.ui.clone()), Err)
    }
}
