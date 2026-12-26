//! Whether somebody uses the mouse or the keyboard.
//!
//! Windows only tells when there was input last, also when a program has made it
//! up. Native does that at each start it makes: GPUI presses Alt so that Windows
//! lets its window come to the front. Before this file each native run counted as
//! disturbed for that. So this sees every event before it gets anywhere, and looks
//! at two things of it: whether a program has made it up, and when it was. Which
//! key it was is never read.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::Duration;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, LASTINPUTINFO, MOUSEEVENTF_MOVE, MOUSEINPUT, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL,
};

static REAL: AtomicU32 = AtomicU32::new(0);
static MADE_UP: AtomicU32 = AtomicU32::new(0);
/// When the last event was, of either kind, in the milliseconds of Windows.
static LAST: AtomicU32 = AtomicU32::new(0);
/// For the check: as if the events did not come here.
static BLIND: AtomicBool = AtomicBool::new(false);

/// What there has been until now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    /// Events of a real device, and those a program has made up.
    pub real: u32,
    pub made_up: u32,
    /// When Windows has noted any input last, and when an event came here.
    noted: u32,
    last: u32,
}

impl Seen {
    pub fn now() -> Self {
        static WATCH: OnceLock<()> = OnceLock::new();
        WATCH.get_or_init(watch);
        let noted = noted();
        // An event is here before or just after Windows has noted it.
        std::thread::sleep(Duration::from_millis(2));
        Self { real: REAL.load(Relaxed), made_up: MADE_UP.load(Relaxed), noted, last: LAST.load(Relaxed) }
    }

    /// Whether somebody has used the computer since `before`. Input that Windows
    /// has noted and that did not come here is nobody's excuse: Windows shows none
    /// of what goes to a program with administrator rights, and may take the
    /// watch away from a program that is too slow.
    pub fn by_hand_since(self, before: Self) -> bool {
        let is_unseen = self.noted != before.noted && self.noted.abs_diff(self.last) > 100;
        self.real != before.real || is_unseen
    }
}

fn noted() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: 8, dwTime: 0 };
    unsafe {
        let _ = GetLastInputInfo(&mut info);
    }
    info.dwTime
}

/// Without the hooks every input counts, as said above.
fn watch() {
    let (ready, is_ready) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let key = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0);
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0);
        if key.is_err() || mouse.is_err() {
            eprintln!("gate: input cannot be told apart, so any counts as somebody's");
        }
        let _ = ready.send(());
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
    });
    let _ = is_ready.recv();
}

unsafe extern "system" fn on_key(code: i32, what: WPARAM, event: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = &*(event.0 as *const KBDLLHOOKSTRUCT);
        note(event.flags.0 & LLKHF_INJECTED.0 != 0, event.time);
    }
    CallNextHookEx(None, code, what, event)
}

unsafe extern "system" fn on_mouse(code: i32, what: WPARAM, event: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = &*(event.0 as *const MSLLHOOKSTRUCT);
        let is_made_up = event.flags & LLMHF_INJECTED != 0 && !is_touch(event.dwExtraInfo);
        note(is_made_up, event.time);
    }
    CallNextHookEx(None, code, what, event)
}

/// Windows makes the mouse events of a finger or a pen up, and signs them.
fn is_touch(extra: usize) -> bool {
    extra & 0xffff_ff00 == 0xff51_5700
}

fn note(is_made_up: bool, at: u32) {
    if BLIND.load(Relaxed) {
        return;
    }
    let kind = if is_made_up { &MADE_UP } else { &REAL };
    kind.fetch_add(1, Relaxed);
    LAST.store(at, Relaxed);
}

/// Tries both sides of it. Nobody is here to press a real key, so what counts is
/// tried with input the watch does not get to see.
pub fn check() -> Result<(), String> {
    for _ in 0..5 {
        let before = Seen::now();
        make_up();
        std::thread::sleep(Duration::from_millis(50));
        let told = Seen::now();
        BLIND.store(true, Relaxed);
        std::thread::sleep(Duration::from_millis(200));
        make_up();
        std::thread::sleep(Duration::from_millis(50));
        let hidden = Seen::now();
        BLIND.store(false, Relaxed);
        if hidden.real != before.real {
            println!("somebody has used the mouse or the keyboard; once more");
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        let (made_up, noted) = (told.made_up - before.made_up, told.noted != before.noted);
        println!(
            "input made up by a program: {made_up} of 4 events seen, noted by Windows: {noted}, counts: {}; not seen by the tool, counts: {}",
            told.by_hand_since(before),
            hidden.by_hand_since(told),
        );
        let is_right = made_up == 4 && noted && !told.by_hand_since(before) && hidden.by_hand_since(told);
        return is_right.then_some(()).ok_or("input is not told apart".into());
    }
    Err("somebody uses the computer".into())
}

/// A key no keyboard has and nothing listens to, and a mouse that moves by one
/// pixel and back. Moved by nothing, Windows tells nobody.
fn make_up() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xe8), dwFlags: flags, ..Default::default() },
        },
    };
    let mouse = |dx| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } },
    };
    let all = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP), mouse(1), mouse(-1)];
    unsafe { SendInput(&all, std::mem::size_of::<INPUT>() as i32) };
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE: Seen = Seen { real: 3, made_up: 1, noted: 5000, last: 5000 };

    #[test]
    fn a_real_event_counts_and_a_made_up_one_does_not() {
        assert!(!BEFORE.by_hand_since(BEFORE));
        assert!(!Seen { made_up: 3, noted: 7000, last: 7000, ..BEFORE }.by_hand_since(BEFORE));
        assert!(Seen { real: 4, noted: 7000, last: 7000, ..BEFORE }.by_hand_since(BEFORE));
        // Both in the same second, whichever was last.
        assert!(Seen { real: 4, made_up: 3, noted: 7000, last: 7000 }.by_hand_since(BEFORE));
    }

    #[test]
    fn input_the_watch_did_not_see_counts() {
        assert!(Seen { noted: 7000, ..BEFORE }.by_hand_since(BEFORE));
        // Windows does not note it at the very same moment.
        assert!(!Seen { made_up: 2, noted: 7016, last: 7000, ..BEFORE }.by_hand_since(BEFORE));
    }

    #[test]
    fn a_finger_is_somebody() {
        assert!(is_touch(0xff51_5780) && is_touch(0xff51_5700));
        assert!(!is_touch(0) && !is_touch(0x1234));
    }

    #[test]
    fn events_are_told_apart_as_windows_marks_them() {
        let count = || (REAL.load(Relaxed), MADE_UP.load(Relaxed));
        let key = |flags| KBDLLHOOKSTRUCT { flags, time: 1, ..Default::default() };
        let mouse =
            |flags, extra| MSLLHOOKSTRUCT { flags, dwExtraInfo: extra, time: 1, ..Default::default() };
        let press = |event: KBDLLHOOKSTRUCT| unsafe {
            on_key(HC_ACTION as i32, WPARAM(0), LPARAM(&raw const event as isize))
        };
        let move_it = |event: MSLLHOOKSTRUCT| unsafe {
            on_mouse(HC_ACTION as i32, WPARAM(0), LPARAM(&raw const event as isize))
        };
        press(key(Default::default()));
        assert_eq!(count(), (1, 0));
        press(key(LLKHF_INJECTED));
        assert_eq!(count(), (1, 1));
        move_it(mouse(0, 0));
        assert_eq!(count(), (2, 1));
        move_it(mouse(LLMHF_INJECTED, 0));
        assert_eq!(count(), (2, 2));
        move_it(mouse(LLMHF_INJECTED, 0xff51_5780));
        assert_eq!(count(), (3, 2));
    }
}
