//! The end of GitGud.

use crate::Core;

impl Core {
    /// Writes what is remembered, and lets go of the folders it watches and of
    /// what would outlive GitGud: the port file and the shells. Tabs that could
    /// not be saved are tried once more. Waits for nothing else, so Git goes on
    /// with what it is doing, and may run twice. Work given to
    /// [`run_ordered`](Self::run_ordered), such as saving a setting, is not
    /// waited for either: an interface first waits for the last of it.
    pub fn save_all(&self) -> Result<(), String> {
        // First, as whoever takes over reads the settings.
        if let Ok(mut settings) = self.settings().lock() {
            self.save_unsaved(&mut settings);
        }
        self.save_ui_state()
    }

    /// Writes what is remembered, and lets go of the folders it watches and of
    /// what would outlive GitGud: the port file and the shells. Tabs that could
    /// not be saved are tried once more. Waits for nothing else, so Git goes on with what it is doing, and
    /// may run twice. Work given to [`run_ordered`](Self::run_ordered), such as
    /// saving a setting, is not waited for either: an interface first waits for
    /// the last of it.
    pub fn shutdown(&self) {
        let _ = self.save_all(); // too late to ask anybody
        if let Ok(mut ipc) = self.ipc().lock() {
            *ipc = None; // stops listening
        }
        gud_ipc::portfile::clear();
        self.stop_watching(None);
        // Kill live terminals so no shell process outlives the app.
        if let Ok(mut terms) = self.terms().lock() {
            for (_, session) in terms.values() {
                let _ = session.kill();
            }
            terms.clear();
        }
    }
}
