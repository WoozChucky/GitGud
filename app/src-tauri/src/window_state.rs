//! Remembers the main window's size, position and maximized state.
//!
//! The window is created hidden (`tauri.conf.json`), restored here and only
//! then shown, so it never flashes at the default size.
//!
//! Windows itself keeps the bounds a maximized or minimized window returns to
//! (its "placement"). Reading those is exact; following move and resize events
//! is not, because the move to the maximized position is reported before the
//! window counts as maximized.

use tauri::{WebviewWindow, WindowEvent};

/// Put the window back where it was, show it and keep its state saved.
pub fn restore(window: &WebviewWindow) {
    #[cfg(windows)]
    let saved = placement::restore(window);
    // Shown whatever happened above: the window starts hidden.
    if let Err(e) = window.show().and_then(|()| window.set_focus()) {
        eprintln!("GitGud: window not shown: {e}");
    }
    #[cfg(windows)]
    {
        let tracked = window.clone();
        let last = std::sync::Mutex::new(saved);
        window.on_window_event(move |event| match event {
            // Leaving the window counts too, so that a shutdown or a crash does
            // not lose the latest size.
            WindowEvent::CloseRequested { .. } | WindowEvent::Focused(false) => {
                placement::save(&tracked, &last, false)
            }
            WindowEvent::Resized(_) => placement::save(&tracked, &last, true),
            _ => {}
        });
    }
}

#[cfg(windows)]
mod placement {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use serde::{Deserialize, Serialize};
    use tauri::WebviewWindow;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, SetWindowPlacement, SW_HIDE, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, WINDOWPLACEMENT,
        WPF_RESTORETOMAXIMIZED,
    };

    /// Bounds of the window when it is not maximized, and whether it is.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    pub struct State {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        maximized: bool,
    }

    impl State {
        /// Rejects bounds no window can have, as found in a damaged file.
        fn is_valid(&self) -> bool {
            let side = |from: i32, to: i32| (1..=i32::from(i16::MAX)).contains(&to.saturating_sub(from));
            side(self.left, self.right) && side(self.top, self.bottom)
        }
    }

    fn file() -> PathBuf {
        gud_store::Settings::dir().join("window.json")
    }

    fn empty() -> WINDOWPLACEMENT {
        WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() }
    }

    fn read(hwnd: HWND) -> Option<State> {
        let mut placement = empty();
        // SAFETY: `hwnd` is our live window and `length` is set as required.
        if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0 {
            return None;
        }
        let show = placement.showCmd as i32;
        let RECT { left, top, right, bottom } = placement.rcNormalPosition;
        Some(State {
            left,
            top,
            right,
            bottom,
            maximized: show == SW_SHOWMAXIMIZED
                || (show == SW_SHOWMINIMIZED && placement.flags & WPF_RESTORETOMAXIMIZED != 0),
        })
    }

    /// Apply the saved state to the still hidden window.
    pub fn restore(window: &WebviewWindow) -> Option<State> {
        let state: State = serde_json::from_slice(&std::fs::read(file()).ok()?).ok()?;
        if !state.is_valid() {
            return None;
        }
        let State { left, top, right, bottom, maximized } = state;
        let placement = WINDOWPLACEMENT {
            showCmd: SW_HIDE as u32,
            rcNormalPosition: RECT { left, top, right, bottom },
            ..empty()
        };
        let hwnd = window.hwnd().ok()?.0;
        // SAFETY: `hwnd` is our live window and `length` is set as required.
        // Windows moves bounds that are on no connected screen onto one.
        if unsafe { SetWindowPlacement(hwnd, &placement) } == 0 {
            eprintln!("GitGud: window state not restored: {}", std::io::Error::last_os_error());
        }
        if maximized {
            if let Err(e) = window.maximize() {
                eprintln!("GitGud: window not maximized: {e}");
            }
        }
        Some(state)
    }

    /// Write the state if it changed. With `only_toggle`, only when the window
    /// was maximized or restored: resizing fires far too often to write each time.
    pub fn save(window: &WebviewWindow, last: &Mutex<Option<State>>, only_toggle: bool) {
        let Some(state) = window.hwnd().ok().and_then(|hwnd| read(hwnd.0)) else { return };
        let Ok(mut last) = last.lock() else { return };
        let unchanged = match *last {
            Some(before) if only_toggle => before.maximized == state.maximized,
            Some(before) => before == state,
            None => only_toggle && !state.maximized,
        };
        if unchanged {
            return;
        }
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(gud_store::Settings::dir())?;
            std::fs::write(file(), serde_json::to_vec_pretty(&state)?)
        };
        match write() {
            Ok(()) => *last = Some(state),
            // Losing it is harmless; the next change tries again.
            Err(e) => eprintln!("GitGud: window state not saved: {e}"),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn rejects_impossible_bounds() {
            let state = State { left: -8, top: 0, right: 1272, bottom: 800, maximized: true };
            assert!(state.is_valid());
            assert!(!State { right: -8, ..state }.is_valid());
            assert!(!State { bottom: -5, ..state }.is_valid());
            assert!(!State { left: i32::MIN, right: i32::MAX, ..state }.is_valid());
        }

        #[test]
        fn file_roundtrip() {
            let state = State { left: 1, top: 2, right: 903, bottom: 604, maximized: true };
            let json = serde_json::to_string(&state).unwrap();
            assert_eq!(serde_json::from_str::<State>(&json).unwrap(), state);
        }
    }
}
