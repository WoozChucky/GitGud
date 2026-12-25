//! The end of GitGud.

use super::lock_soon;
use crate::Core;

impl Core {
    /// Writes what is remembered, before something that may end GitGud at once.
    /// An error means that a text the user typed would be lost, see
    /// [`save_ui_state`](Self::save_ui_state). Settings that still cannot be
    /// saved are no reason to stay.
    pub fn save_all(&self) -> Result<(), String> {
        // First, as whoever takes over reads the settings. Who has them for
        // longer waits for a disk that may never answer.
        match lock_soon(self.settings()) {
            Some(mut settings) => self.save_unsaved(&mut settings),
            None => eprintln!("GitGud: the settings are in use, so nothing more is saved there"),
        }
        self.save_ui_state()
    }

    /// Writes what is remembered, and lets go of the folders it watches and of
    /// what would outlive GitGud: the port file and the shells. Tabs that could
    /// not be saved are tried once more. Waits for nothing else, so Git goes on
    /// with what it is doing, and may run twice. Work given to
    /// [`run_ordered`](Self::run_ordered), such as saving a setting, is not
    /// waited for either: an interface first waits for the last of it.
    pub fn shutdown(&self) {
        let _ = self.save_all(); // too late to ask anybody
        if let Ok(mut ipc) = self.ipc().lock() {
            *ipc = None; // stops listening
        }
        gud_ipc::portfile::clear();
        self.stop_watching(None);
        self.end_shells();
    }

    /// Kill live terminals so no shell process outlives the app.
    fn end_shells(&self) {
        if let Ok(mut terms) = self.terms().lock() {
            for (_, session) in terms.values() {
                let _ = session.kill();
            }
            terms.clear();
        }
    }

    /// Leaves everything that belongs to the user to another GitGud: from now
    /// on this one writes no file of theirs, also not at its end. After an error,
    /// which means what it does for [`save_all`](Self::save_all), nothing has
    /// changed. The socket still answers those who know its port.
    pub(super) fn let_go(&self) -> Result<(), String> {
        self.save_all()?;
        self.let_go_of_ui_state(true)?;
        self.set_let_go(true);
        gud_ipc::portfile::clear();
        self.end_shells();
        Ok(())
    }

    /// For a test that removes its folder: what an interface still does while it
    /// is taken down is saved nowhere, or it would be in that of the next test.
    #[cfg(feature = "probe")]
    pub fn save_nothing_more(&self) {
        self.set_let_go(true);
        let _ = self.let_go_of_ui_state(true);
    }

    /// After [`let_go`](Self::let_go), when the other one is gone. The shells
    /// are not started again.
    pub(super) fn take_back(&self) {
        self.set_let_go(false);
        let _ = self.let_go_of_ui_state(false); // only letting go can fail
        if let Some(port) = self.ipc().lock().ok().and_then(|ipc| Some(ipc.as_ref()?.port())) {
            if let Err(e) = gud_ipc::portfile::write(port) {
                eprintln!("GitGud: the gud command will not find this GitGud: {e}");
            }
        }
    }
}
