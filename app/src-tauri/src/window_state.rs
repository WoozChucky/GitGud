//! Puts the main window back where it was.
//!
//! The window is created hidden (`tauri.conf.json`), restored here and only
//! then shown, so it never flashes at the default size.

use gud_app::placement::Placement;
use tauri::{WebviewWindow, WindowEvent};

/// Put the window back where it was, show it and keep its state saved.
pub fn restore(window: &WebviewWindow) {
    let placement = Placement::restore(handle(window));
    if placement.maximized() {
        if let Err(e) = window.maximize() {
            eprintln!("GitGud: window not maximized: {e}");
        }
    }
    // Shown whatever happened above: the window starts hidden.
    if let Err(e) = window.show().and_then(|()| window.set_focus()) {
        eprintln!("GitGud: window not shown: {e}");
    }
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { .. } | WindowEvent::Focused(false) => placement.save(),
        WindowEvent::Resized(_) => placement.save_toggle(),
        _ => {}
    });
}

#[cfg(windows)]
fn handle(window: &WebviewWindow) -> isize {
    window.hwnd().map_or(0, |window| window.0 as isize)
}

#[cfg(not(windows))]
fn handle(_: &WebviewWindow) -> isize {
    0
}
