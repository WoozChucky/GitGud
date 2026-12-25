//! Puts the main window back where it was.
//!
//! The window is created hidden (`tauri.conf.json`), restored here and only
//! then shown, so it never flashes at the default size.

use std::sync::Arc;

use gud_app::placement::Placement;
use tauri::{WebviewWindow, WindowEvent};

/// Put the window back where it was, show it and keep its state saved. The
/// result is for whoever has to save it at another time.
pub fn restore(window: &WebviewWindow) -> Arc<Placement> {
    let placement = Arc::new(Placement::restore(handle(window)));
    if placement.maximized() {
        if let Err(e) = window.maximize() {
            eprintln!("GitGud: window not maximized: {e}");
        }
    }
    // Shown whatever happened above: the window starts hidden.
    if let Err(e) = window.show().and_then(|()| window.set_focus()) {
        eprintln!("GitGud: window not shown: {e}");
    }
    let saved = placement.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { .. } | WindowEvent::Focused(false) => saved.save(),
        WindowEvent::Resized(_) => saved.save_toggle(),
        _ => {}
    });
    placement
}

#[cfg(windows)]
pub fn handle(window: &WebviewWindow) -> isize {
    window.hwnd().map_or(0, |window| window.0 as isize)
}

#[cfg(not(windows))]
pub fn handle(_: &WebviewWindow) -> isize {
    0
}
