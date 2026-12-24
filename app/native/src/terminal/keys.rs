//! From GPUI's keys to those of `gud_screen`.

use gpui::Keystroke;
use gud_screen::{Code, Key};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_ADD, VK_DECIMAL, VK_DIVIDE, VK_MULTIPLY, VK_NUMPAD0, VK_SEPARATOR, VK_SUBTRACT,
};

/// Whether this is Alt or Ctrl with a digit or a sign of the numeric pad. With Alt
/// such digits write a character by its number, which arrives as text at the end,
/// and xterm.js sends nothing for any of them. GPUI gives them the names of those
/// beside the letters, but Windows knows which key is down.
pub(super) fn is_on_pad(stroke: &Keystroke) -> bool {
    if !stroke.modifiers.alt && !stroke.modifiers.control {
        return false;
    }
    let keys = match stroke.key.as_bytes() {
        [digit @ b'0'..=b'9'] => [VK_NUMPAD0 + u16::from(digit - b'0'); 2],
        b"*" => [VK_MULTIPLY; 2],
        b"+" => [VK_ADD; 2],
        b"-" => [VK_SUBTRACT; 2],
        b"/" => [VK_DIVIDE; 2],
        // Which one the pad has depends on the country.
        b"." | b"," => [VK_DECIMAL, VK_SEPARATOR],
        _ => return false,
    };
    // SAFETY: it only looks up what this thread was told of the keyboard. A key
    // that is down makes it negative.
    keys.iter().any(|key| unsafe { GetKeyState(i32::from(*key)) } < 0)
}

/// `None` for keys no shell knows, such as those that go back in a browser.
pub(super) fn key(stroke: &Keystroke) -> Option<Key> {
    let code = match stroke.key.as_str() {
        "space" => Code::Char(' '),
        "enter" => Code::Enter,
        "tab" => Code::Tab,
        "backspace" => Code::Backspace,
        "escape" => Code::Escape,
        "insert" => Code::Insert,
        "delete" => Code::Delete,
        "home" => Code::Home,
        "end" => Code::End,
        "pageup" => Code::PageUp,
        "pagedown" => Code::PageDown,
        "up" => Code::Up,
        "down" => Code::Down,
        "left" => Code::Left,
        "right" => Code::Right,
        other => {
            let mut letters = other.chars();
            match (letters.next()?, letters.as_str()) {
                (only, "") => Code::Char(only),
                ('f', number) => Code::F(number.parse().ok()?),
                _ => return None,
            }
        }
    };
    let held = stroke.modifiers;
    Some(Key { code, shift: held.shift, alt: held.alt, ctrl: held.control, meta: held.platform })
}
