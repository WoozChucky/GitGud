//! What each key sends, as xterm.js sends it.

use gud_screen::{encode, shortcut, Code, Key, Shortcut};

/// `Ctrl+Shift+Up` and the like.
fn key(name: &str) -> Key {
    let (held, last) = match name.strip_suffix("++") {
        Some(held) => (held, "+"),
        None => name.rsplit_once('+').unwrap_or(("", name)),
    };
    let code = match last {
        "Enter" => Code::Enter,
        "Tab" => Code::Tab,
        "Backspace" => Code::Backspace,
        "Esc" => Code::Escape,
        "Insert" => Code::Insert,
        "Delete" => Code::Delete,
        "Home" => Code::Home,
        "End" => Code::End,
        "PageUp" => Code::PageUp,
        "PageDown" => Code::PageDown,
        "Up" => Code::Up,
        "Down" => Code::Down,
        "Left" => Code::Left,
        "Right" => Code::Right,
        "Space" => Code::Char(' '),
        _ if last.chars().count() == 1 => Code::Char(last.chars().next().unwrap()),
        _ => Code::F(last.strip_prefix('F').unwrap().parse().unwrap()),
    };
    let mut key = Key::plain(code);
    for modifier in held.split('+').filter(|modifier| !modifier.is_empty()) {
        match modifier {
            "Shift" => key.shift = true,
            "Alt" => key.alt = true,
            "Ctrl" => key.ctrl = true,
            "Meta" => key.meta = true,
            other => panic!("{other}"),
        }
    }
    key
}

/// Checks lines of `key sends`, in which `ESC` and `^` stand for the bytes.
#[track_caller]
fn check(application: bool, table: &[(&str, &str)]) {
    for (name, sends) in table {
        let sent = encode(&key(name), application).map(|bytes| String::from_utf8(bytes).unwrap());
        let expected = (!sends.is_empty()).then(|| sends.replace("ESC", "\x1b"));
        assert_eq!(sent, expected, "{name}, application cursor keys: {application}");
    }
}

#[track_caller]
fn check_both(table: &[(&str, &str)]) {
    check(false, table);
    check(true, table);
}

#[test]
fn editing_keys() {
    check_both(&[
        ("Enter", "\r"),
        ("Shift+Enter", "\r"),
        ("Ctrl+Enter", "\r"),
        ("Alt+Enter", "ESC\r"),
        ("Backspace", "\x7f"),
        ("Shift+Backspace", "\x7f"),
        ("Ctrl+Backspace", "\x08"),
        ("Alt+Backspace", "ESC\x7f"),
        ("Ctrl+Alt+Backspace", "ESC\x08"),
        ("Tab", "\t"),
        ("Ctrl+Tab", "\t"),
        ("Shift+Tab", "ESC[Z"),
        ("Ctrl+Shift+Tab", "ESC[Z"),
        ("Esc", "ESC"),
        ("Alt+Esc", "ESCESC"),
        ("Insert", "ESC[2~"),
        ("Alt+Insert", "ESC[2~"),
        ("Ctrl+Insert", ""),
        ("Shift+Insert", ""),
        ("Delete", "ESC[3~"),
        ("Shift+Delete", "ESC[3;2~"),
        ("Alt+Delete", "ESC[3;3~"),
        ("Ctrl+Delete", "ESC[3;5~"),
        ("PageUp", "ESC[5~"),
        ("PageDown", "ESC[6~"),
        ("Ctrl+PageUp", "ESC[5;5~"),
        ("Ctrl+PageDown", "ESC[6;5~"),
        ("Alt+PageUp", "ESC[5~"),
        ("Shift+PageUp", ""),
        ("Shift+PageDown", ""),
    ]);
}

#[test]
fn arrows_home_and_end() {
    for (name, letter) in
        [("Up", 'A'), ("Down", 'B'), ("Right", 'C'), ("Left", 'D'), ("Home", 'H'), ("End", 'F')]
    {
        check(false, &[(name, &format!("ESC[{letter}"))]);
        check(true, &[(name, &format!("ESCO{letter}"))]);
        for (held, number) in [
            ("Shift", 2),
            ("Alt", 3),
            ("Shift+Alt", 4),
            ("Ctrl", 5),
            ("Ctrl+Shift", 6),
            ("Ctrl+Alt", 7),
            ("Ctrl+Alt+Shift", 8),
        ] {
            check_both(&[(&format!("{held}+{name}"), &format!("ESC[1;{number}{letter}"))]);
        }
    }
    check_both(&[("Meta+Up", ""), ("Meta+Home", "ESC[1;9H")]);
}

#[test]
fn function_keys() {
    for (number, letter) in [(1, 'P'), (2, 'Q'), (3, 'R'), (4, 'S')] {
        check_both(&[
            (&format!("F{number}"), &format!("ESCO{letter}")),
            (&format!("Shift+F{number}"), &format!("ESC[1;2{letter}")),
            (&format!("Alt+F{number}"), &format!("ESC[1;3{letter}")),
            (&format!("Ctrl+F{number}"), &format!("ESC[1;5{letter}")),
        ]);
    }
    for (number, code) in [(5, 15), (6, 17), (7, 18), (8, 19), (9, 20), (10, 21), (11, 23), (12, 24)] {
        check_both(&[
            (&format!("F{number}"), &format!("ESC[{code}~")),
            (&format!("Shift+F{number}"), &format!("ESC[{code};2~")),
            (&format!("Ctrl+Alt+F{number}"), &format!("ESC[{code};7~")),
        ]);
    }
    check_both(&[("F0", ""), ("F13", ""), ("F255", "")]);
}

#[test]
fn control_and_a_character() {
    for (letter, byte) in ('a'..='z').zip(1u8..) {
        let sends = char::from(byte).to_string();
        check_both(&[
            (&format!("Ctrl+{letter}"), &sends),
            (&format!("Ctrl+{}", letter.to_ascii_uppercase()), &sends),
            (&format!("Ctrl+Alt+{letter}"), &format!("ESC{sends}")),
            (&format!("Ctrl+Shift+{letter}"), ""),
        ]);
    }
    check_both(&[
        ("Ctrl+Space", "\0"),
        ("Ctrl+Alt+Space", "ESC\0"),
        ("Ctrl+Shift+@", "\0"),
        ("Ctrl+@", "\0"),
        ("Ctrl+3", "\x1b"),
        ("Ctrl+4", "\x1c"),
        ("Ctrl+5", "\x1d"),
        ("Ctrl+6", "\x1e"),
        ("Ctrl+7", "\x1f"),
        ("Ctrl+8", "\x7f"),
        ("Ctrl+[", "\x1b"),
        ("Ctrl+\\", "\x1c"),
        ("Ctrl+]", "\x1d"),
        ("Ctrl+Shift+_", "\x1f"),
        ("Ctrl+_", "\x1f"),
        ("Ctrl+0", ""),
        ("Ctrl+1", ""),
        ("Ctrl+2", ""),
        ("Ctrl+9", ""),
        ("Ctrl+-", ""),
        ("Ctrl++", ""),
        ("Ctrl+é", ""),
        ("Meta+a", ""),
        ("Ctrl+Meta+a", ""),
    ]);
}

#[test]
fn alt_and_a_character_follow_the_keyboard_in_use() {
    check_both(&[
        ("Alt+a", "ESCa"),
        ("Alt+A", "ESCa"),
        ("Alt+Shift+a", "ESCA"),
        ("Alt+1", "ESC1"),
        ("Alt+.", "ESC."),
        ("Alt+-", "ESC-"),
        ("Alt+ç", "ESCç"),
        ("Alt+Shift+ç", "ESCÇ"),
        ("Alt+Shift+?", "ESC?"),
        // AltGr on many keyboards; what it types comes as text.
        ("Ctrl+Alt+2", ""),
        ("Ctrl+Alt+@", ""),
        ("Ctrl+Alt+€", ""),
    ]);
}

#[test]
fn characters_come_as_text() {
    check_both(&[("a", ""), ("Shift+a", ""), ("1", ""), ("Space", ""), ("é", "")]);
}

#[test]
fn keys_that_are_the_terminals_own() {
    let own = |name, selected| shortcut(&key(name), selected);
    assert_eq!(own("Ctrl+c", true), Some(Shortcut::Copy));
    assert_eq!(own("Ctrl+c", false), None);
    for selected in [false, true] {
        for (name, does) in [
            ("Ctrl+Shift+C", Some(Shortcut::Copy)),
            ("Ctrl+Insert", Some(Shortcut::Copy)),
            ("Ctrl+v", Some(Shortcut::Paste)),
            ("Ctrl+Shift+V", Some(Shortcut::Paste)),
            ("Shift+Insert", Some(Shortcut::Paste)),
            ("Shift+PageUp", Some(Shortcut::PageUp)),
            ("Shift+PageDown", Some(Shortcut::PageDown)),
            ("Alt+F4", Some(Shortcut::Window)),
            ("Alt+Space", Some(Shortcut::Window)),
            ("Ctrl+Alt+c", None),
            ("Ctrl+Alt+v", None),
            ("Alt+c", None),
            ("c", None),
            ("F4", None),
            ("PageUp", None),
            ("Insert", None),
            ("Meta+v", None),
        ] {
            assert_eq!(own(name, selected), does, "{name}");
        }
    }
}
