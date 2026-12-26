//! Hands the core's events to the page.

use std::sync::OnceLock;

use gud_app::{Event, EventSink};
use tauri::{AppHandle, Emitter};

/// The core exists before the window does, so the handle comes later. Nothing
/// is lost: a page that is not there yet could not listen either.
#[derive(Default)]
pub struct TauriSink(OnceLock<AppHandle>);

impl TauriSink {
    pub fn connect(&self, app: &AppHandle) {
        let _ = self.0.set(app.clone());
    }
}

impl EventSink for TauriSink {
    fn send(&self, event: Event) {
        if let Some(app) = self.0.get() {
            let _ = app.emit(event.name(), event.payload());
        }
    }
}
