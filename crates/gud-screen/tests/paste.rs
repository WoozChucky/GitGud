//! Text from the clipboard, which may come from anywhere.

use std::time::Instant;

use gud_screen::{prepare_paste, Paste};

const START: &str = "\x1b[200~";
const END: &str = "\x1b[201~";

#[track_caller]
fn bracketed(text: &str, becomes: &str) {
    assert_eq!(
        prepare_paste(text, true),
        Paste::Send(format!("{START}{becomes}{END}").into_bytes()),
        "{text:?}"
    );
}

#[test]
fn line_ends_become_enter() {
    bracketed("a\r\nb\nc\rd", "a\rb\rc\rd");
    bracketed("a\n\nb\r\n\r\n", "a\r\rb\r\r");
    bracketed("", "");
    bracketed("tab\there, ação, 日本 😀", "tab\there, ação, 日本 😀");
}

#[test]
fn text_cannot_leave_the_brackets() {
    bracketed("a\nb\x1b[201~evil", "a\rb[201~evil");
    // Taking the marker out once would put another one together.
    bracketed("\x1b[20\x1b[201~1~evil", "[20[201~1~evil");
    // The same with one character instead of ESC and [.
    bracketed("\u{9b}201~evil", "201~evil");
    let controls: String = (0..0xa0).filter_map(char::from_u32).filter(|c| c.is_control()).collect();
    bracketed(&controls, "\t\r\r");
}

#[test]
fn a_shell_without_brackets_is_not_given_lines_unasked() {
    let ask = |lines, bytes: &str| Paste::Ask { lines, bytes: bytes.into() };
    assert_eq!(prepare_paste("git status", false), Paste::Send(b"git status".to_vec()));
    assert_eq!(prepare_paste("", false), Paste::Send(Vec::new()));
    assert_eq!(prepare_paste("one\ntwo", false), ask(2, "one\rtwo"));
    assert_eq!(prepare_paste("one\r\ntwo\r\n", false), ask(2, "one\rtwo\r"));
    // One line that would run.
    assert_eq!(prepare_paste("rm x\n", false), ask(1, "rm x\r"));
    assert_eq!(prepare_paste("a\x1b[201~\n\nb", false), ask(3, "a[201~\r\rb"));
}

#[test]
fn ten_megabytes() {
    let text = "0123456789abcdef\x1b[201~\r\n".repeat(10 * 1024 * 1024 / 24);
    let start = Instant::now();
    let Paste::Send(bytes) = prepare_paste(&text, true) else { panic!("asked") };
    assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    assert_eq!(bytes.iter().filter(|&&byte| byte == 0x1b).count(), 2);
    assert!(bytes.len() < text.len());
}
