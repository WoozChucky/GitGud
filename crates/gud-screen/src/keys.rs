//! What a key sends to the program.

/// A key with the character it has on the user's keyboard, not on an
/// American one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// A key that types a character. For a symbol it is the one that Shift
    /// makes of it; for a letter either case will do.
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Insert,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    /// F1 to F12.
    F(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub code: Code,
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    /// The Windows key.
    pub meta: bool,
}

impl Key {
    pub const fn plain(code: Code) -> Key {
        Key { code, shift: false, alt: false, ctrl: false, meta: false }
    }
}

/// What a key does instead of going to the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    Copy,
    Paste,
    /// One page up or down.
    PageUp,
    PageDown,
    /// Windows closes the window or opens its menu.
    Window,
}

/// Whether `key` belongs to the terminal rather than to the program in it.
/// Ctrl+C copies only while something is selected, and interrupts otherwise;
/// so clear the selection once it is copied.
pub fn shortcut(key: &Key, selected: bool) -> Option<Shortcut> {
    let modifiers = (key.ctrl, key.shift, key.alt);
    if key.meta {
        return None;
    }
    match (key.code, modifiers) {
        (Code::Char('c' | 'C'), (true, false, false)) => selected.then_some(Shortcut::Copy),
        (Code::Char('c' | 'C'), (true, true, false)) | (Code::Insert, (true, false, false)) => {
            Some(Shortcut::Copy)
        }
        (Code::Char('v' | 'V'), (true, _, false)) | (Code::Insert, (false, true, false)) => {
            Some(Shortcut::Paste)
        }
        (Code::PageUp, (_, true, _)) => Some(Shortcut::PageUp),
        (Code::PageDown, (_, true, _)) => Some(Shortcut::PageDown),
        (Code::F(4) | Code::Char(' '), (false, false, true)) => Some(Shortcut::Window),
        _ => None,
    }
}

/// The bytes that `key` sends, as xterm.js has them. `None` for keys that
/// send nothing, and for those that type a character: that arrives as text,
/// so that dead keys, AltGr and input methods work.
///
/// `application` is the mode in which arrow keys start with `ESC O`.
pub fn encode(key: &Key, application: bool) -> Option<Vec<u8>> {
    let held =
        u8::from(key.shift) | u8::from(key.alt) << 1 | u8::from(key.ctrl) << 2 | u8::from(key.meta) << 3;
    let escape = |rest: &str| Some(format!("\x1b{rest}").into_bytes());
    // Such as ESC [ 1 ; 5 A
    let letter = |letter: char, alone: &str| match held {
        0 => escape(alone),
        _ => escape(&format!("[1;{}{letter}", held + 1)),
    };
    let arrow = |name: char| letter(name, &format!("{}{name}", if application { 'O' } else { '[' }));
    let tilde = |number: u8| match held {
        0 => escape(&format!("[{number}~")),
        _ => escape(&format!("[{number};{}~", held + 1)),
    };
    let with_alt = |byte: u8| Some(if key.alt { vec![0x1b, byte] } else { vec![byte] });
    match key.code {
        Code::Enter => with_alt(b'\r'),
        Code::Escape => with_alt(0x1b),
        Code::Backspace => with_alt(if key.ctrl { 0x08 } else { 0x7f }),
        Code::Tab if key.shift => escape("[Z"),
        Code::Tab => Some(vec![b'\t']),
        Code::Up | Code::Down | Code::Right | Code::Left if key.meta => None,
        Code::Up => arrow('A'),
        Code::Down => arrow('B'),
        Code::Right => arrow('C'),
        Code::Left => arrow('D'),
        Code::Home => arrow('H'),
        Code::End => arrow('F'),
        Code::Insert => (!key.shift && !key.ctrl).then(|| b"\x1b[2~".to_vec()),
        Code::Delete => tilde(3),
        Code::PageUp | Code::PageDown if key.shift => None,
        Code::PageUp if key.ctrl => tilde(5),
        Code::PageUp => escape("[5~"),
        Code::PageDown if key.ctrl => tilde(6),
        Code::PageDown => escape("[6~"),
        Code::F(number @ 1..=4) => {
            let name = char::from(b'P' + number - 1);
            letter(name, &format!("O{name}"))
        }
        Code::F(number @ 5..=12) => {
            tilde([15, 17, 18, 19, 20, 21, 23, 24].get(usize::from(number) - 5).copied()?)
        }
        Code::F(_) => None,
        Code::Char(_) if key.meta => None,
        Code::Char(c) if key.alt => alt(c, key),
        Code::Char(c) if key.ctrl => control(c, key.shift).map(|byte| vec![byte]),
        Code::Char(_) => None,
    }
}

/// Ctrl and a character.
fn control(c: char, shift: bool) -> Option<u8> {
    Some(match c {
        '@' => 0x00,
        '_' => 0x1f,
        _ if shift => return None,
        'a'..='z' | 'A'..='Z' => c as u8 & 0x1f,
        ' ' => 0x00,
        '3'..='7' => c as u8 - b'3' + 0x1b,
        '8' => 0x7f,
        '[' | '\\' | ']' => c as u8 & 0x1f,
        _ => return None,
    })
}

/// Alt and a character, with or without Ctrl.
fn alt(c: char, key: &Key) -> Option<Vec<u8>> {
    if key.ctrl {
        // AltGr is Ctrl and Alt for Windows. What it types arrives as text,
        // so of the others only letters and the space bar are left.
        return match c {
            'a'..='z' | 'A'..='Z' => Some(vec![0x1b, c as u8 & 0x1f]),
            ' ' => Some(vec![0x1b, 0]),
            _ => None,
        };
    }
    let mut bytes = vec![0x1b];
    let typed: String = if key.shift { c.to_uppercase().collect() } else { c.to_lowercase().collect() };
    bytes.extend(typed.bytes());
    Some(bytes)
}
