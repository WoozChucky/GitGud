//! Changes to the native interface while GitGud runs.

use std::sync::mpsc::channel;
use std::sync::Arc;

use gud_app::lifecycle;
use gud_app::lifecycle::handover::{self, Leaving, SwitchError};
use gud_app::lifecycle::interface::Interface;
use gud_app::placement::Placement;
use gud_app::Core;
use tauri::{AppHandle, Manager, WebviewWindow};

use crate::window_state;

/// The window that goes. It belongs to the main thread, and so does the
/// instance.
struct Page(AppHandle);

impl Page {
    fn run(&self, work: impl FnOnce(&AppHandle) + Send + 'static) {
        let ((done, is_done), app) = (channel::<()>(), self.0.clone());
        let work = move || {
            work(&app);
            drop(done);
        };
        // While the program ends nobody runs it, and nothing is left to do.
        if self.0.run_on_main_thread(work).is_ok() {
            let _ = is_done.recv();
        }
    }
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

fn takes_input(app: &AppHandle, does: bool) {
    if let Some(window) = window(app) {
        lifecycle::takes_input(window_state::handle(&window), does);
    }
}

impl Leaving for Page {
    /// The page has sent everything before it asked, and takes no more keys.
    fn hold(&self) {
        self.run(|app| {
            takes_input(app, false);
            if let Some(placement) = app.try_state::<Arc<Placement>>() {
                placement.save();
            }
        });
    }

    fn leave(&self) {
        self.run(|_| super::with_instance(|instance| instance.leave()));
    }

    fn go_on(&self) {
        self.run(|app| {
            super::with_instance(|instance| instance.come_back());
            takes_input(app, true);
            if let Some(window) = window(app) {
                let _ = window.set_focus(); // a new window may have had it
            }
        });
    }
}

/// See [`handover::switch`].
pub fn switch(app: &AppHandle, core: &Core, to: Interface) -> Result<(), SwitchError> {
    handover::switch(core, to, &Page(app.clone()))
}
