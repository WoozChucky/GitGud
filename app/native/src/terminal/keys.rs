//! From GPUI's keys to those of `gud_screen`.

use gpui::Keystroke;
use gud_screen::{Code, Key};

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
