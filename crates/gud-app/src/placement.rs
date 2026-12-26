//! Remembers the main window's size, position and maximized state in
//! `window.json`, which all interfaces and profiles share.
//!
//! Windows itself keeps the bounds a maximized or minimized window returns to
//! (its "placement"). Reading those is exact; following move and resize events
//! is not, because the move to the maximized position is reported before the
//! window counts as maximized.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// Bounds of the window when it is not maximized, and whether it is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct State {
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

    fn load(file: &Path) -> Option<Self> {
        let state: Self = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        state.is_valid().then_some(state)
    }
}

/// The window whose place is remembered.
pub struct Placement {
    /// Its `HWND`.
    window: isize,
    file: PathBuf,
    /// What the file says.
    saved: Mutex<Option<State>>,
}

impl Placement {
    /// Puts a window back where it was. It has to be hidden still, and stays
    /// so. Without a saved place it is left where it is.
    pub fn restore(window: isize) -> Self {
        Self::restore_from(gud_store::Settings::dir().join("window.json"), window)
    }

    fn restore_from(file: PathBuf, window: isize) -> Self {
        let saved = State::load(&file);
        if let Some(state) = saved {
            if !system::apply(window, state) {
                eprintln!("GitGud: window state not restored: {}", std::io::Error::last_os_error());
            }
        }
        Self { window, file, saved: Mutex::new(saved) }
    }

    /// Whether the window was maximized. That is left to the interface, which
    /// has to know about it.
    pub fn maximized(&self) -> bool {
        self.saved.lock().is_ok_and(|saved| saved.is_some_and(|state| state.maximized))
    }

    /// Writes the place if it changed. For when the window is closed or left:
    /// a shutdown or a crash then does not lose the latest one.
    pub fn save(&self) {
        self.save_if(|before, now| before != Some(now));
    }

    /// Writes the place if the window was maximized or restored since. For
    /// when its size changes, which happens far too often to write each time.
    pub fn save_toggle(&self) {
        self.save_if(|before, now| before.is_some_and(|before| before.maximized) != now.maximized);
    }

    fn save_if(&self, changed: impl Fn(Option<State>, State) -> bool) {
        let Some(state) = system::read(self.window) else { return };
        let Ok(mut saved) = self.saved.lock() else { return };
        if !changed(*saved, state) {
            return;
        }
        let write = || gud_store::replace_file(&self.file, &serde_json::to_vec_pretty(&state)?);
        match write() {
            Ok(()) => *saved = Some(state),
            // Losing it is harmless; the next change tries again.
            Err(e) => eprintln!("GitGud: window state not saved: {e}"),
        }
    }
}

#[cfg(windows)]
mod system {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, SetWindowPlacement, SW_HIDE, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, WINDOWPLACEMENT,
        WPF_RESTORETOMAXIMIZED,
    };

    use super::State;

    fn empty() -> WINDOWPLACEMENT {
        WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() }
    }

    pub fn read(window: isize) -> Option<State> {
        let mut placement = empty();
        // SAFETY: `length` is set as required. A window that is gone is an error.
        if unsafe { GetWindowPlacement(window as HWND, &mut placement) } == 0 {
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

    pub fn apply(window: isize, State { left, top, right, bottom, .. }: State) -> bool {
        let placement = WINDOWPLACEMENT {
            showCmd: SW_HIDE as u32,
            rcNormalPosition: RECT { left, top, right, bottom },
            ..empty()
        };
        // SAFETY: `length` is set as required. Windows moves bounds that are on
        // no connected screen onto one.
        unsafe { SetWindowPlacement(window as HWND, &placement) != 0 }
    }
}

#[cfg(not(windows))]
mod system {
    use super::State;

    pub fn read(_: isize) -> Option<State> {
        None
    }

    pub fn apply(_: isize, _: State) -> bool {
        true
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

    /// A window as GitGud makes it, which nobody gets to see.
    #[cfg(windows)]
    struct Window(isize);

    #[cfg(windows)]
    impl Window {
        fn new() -> Self {
            use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_OVERLAPPEDWINDOW};

            let class = crate::lifecycle::wide("STATIC");
            let (none, name) = (std::ptr::null_mut(), std::ptr::null());
            // SAFETY: `class` ends with a zero and lives as long as the call.
            let window = unsafe {
                let style = WS_OVERLAPPEDWINDOW;
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    name,
                    style,
                    10,
                    10,
                    300,
                    200,
                    none,
                    none,
                    none,
                    name.cast(),
                )
            };
            assert!(!window.is_null());
            Self(window as isize)
        }

        fn place(&self, left: i32, top: i32, right: i32, bottom: i32) {
            assert!(system::apply(self.0, State { left, top, right, bottom, maximized: false }));
        }

        /// Windows goes by this style when it tells whether a window is
        /// maximized. Really maximizing it would show it.
        fn maximized(&self, maximized: bool) {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetWindowLongPtrW, SetWindowLongPtrW, GWL_STYLE, WS_MAXIMIZE,
            };

            // SAFETY: our own window, and no pointers.
            unsafe {
                let style = GetWindowLongPtrW(self.0 as _, GWL_STYLE) & !(WS_MAXIMIZE as isize);
                let more = if maximized { WS_MAXIMIZE as isize } else { 0 };
                SetWindowLongPtrW(self.0 as _, GWL_STYLE, style | more);
            }
        }
    }

    #[cfg(windows)]
    impl Drop for Window {
        fn drop(&mut self) {
            use windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow;
            // SAFETY: our own window, on the thread that made it.
            unsafe { DestroyWindow(self.0 as _) };
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_window_comes_back_where_it_was() {
        let (folder, window) = (tempfile::tempdir().unwrap(), Window::new());
        let file = folder.path().join("window.json");
        let text = r#"{"left":120,"top":80,"right":1020,"bottom":700,"maximized":true}"#;
        let wanted: State = serde_json::from_str(text).unwrap();
        std::fs::write(&file, text).unwrap();
        let placement = Placement::restore_from(file.clone(), window.0);
        // Maximizing it is left to the interface.
        assert_eq!(system::read(window.0), Some(State { maximized: false, ..wanted }));
        assert!(placement.maximized());

        for damaged in ["", "{", r#"{"left":9,"top":9,"right":9,"bottom":9,"maximized":true}"#] {
            window.place(100, 100, 500, 400);
            std::fs::write(&file, damaged).unwrap();
            let placement = Placement::restore_from(file.clone(), window.0);
            let there = State { left: 100, top: 100, right: 500, bottom: 400, maximized: false };
            assert_eq!(system::read(window.0), Some(there), "{damaged}");
            assert!(!placement.maximized());
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_place_is_written_when_there_is_something_new() {
        let (folder, window) = (tempfile::tempdir().unwrap(), Window::new());
        let file = folder.path().join("window.json");
        let placement = Placement::restore_from(file.clone(), window.0);
        // What was written since the last look. Without the file, a further
        // write shows.
        let written = || {
            let state = State::load(&file);
            let _ = std::fs::remove_file(&file);
            state
        };
        let at = |left, maximized| State { left, top: 100, right: 800, bottom: 600, maximized };

        window.place(100, 100, 800, 600);
        placement.save_toggle();
        assert_eq!(written(), None, "only its size changed");
        placement.save();
        assert_eq!(written(), Some(at(100, false)));
        placement.save();
        assert_eq!(written(), None, "nothing changed");
        window.place(110, 100, 800, 600);
        placement.save_toggle();
        assert_eq!(written(), None, "it was only moved");
        placement.save();
        assert_eq!(written(), Some(at(110, false)));

        window.maximized(true);
        placement.save_toggle();
        assert_eq!(written(), Some(at(110, true)));
        placement.save_toggle();
        assert_eq!(written(), None, "still maximized");
        window.maximized(false);
        placement.save_toggle();
        assert_eq!(written(), Some(at(110, false)));
    }

    #[cfg(windows)]
    #[test]
    fn a_place_that_could_not_be_written_is_tried_again() {
        let (folder, window) = (tempfile::tempdir().unwrap(), Window::new());
        let file = folder.path().join("window.json");
        let placement = Placement::restore_from(file.clone(), window.0);
        std::fs::create_dir_all(file.join("in the way")).unwrap();
        placement.save();
        std::fs::remove_dir_all(&file).unwrap();
        placement.save();
        assert!(State::load(&file).is_some());
    }
}
