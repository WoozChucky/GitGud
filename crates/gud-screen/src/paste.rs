//! Making pasted text safe for a shell.

/// What to do with text from the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paste {
    /// Goes to [`crate::Screen::paste`].
    Send(Vec<u8>),
    /// The shell would run these lines at once, so ask first, and pass
    /// `bytes` on if the user wants that.
    Ask { lines: usize, bytes: Vec<u8> },
}

/// Gets `text` from the clipboard ready for the shell. `bracketed` says that
/// the program told the terminal it can tell pasted text from typed text, see
/// [`crate::Modes::bracketed_paste`]; it then runs nothing by itself.
///
/// Control characters are left out, except tabs and line ends: text from a web
/// page could otherwise end the brackets and have the rest run as typed.
pub fn prepare_paste(text: &str, bracketed: bool) -> Paste {
    let mut bytes = Vec::with_capacity(text.len() + 12);
    if bracketed {
        bytes.extend_from_slice(b"\x1b[200~");
    }
    let start = bytes.len();
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\r' if rest.peek() == Some(&'\n') => {}
            '\r' | '\n' => bytes.push(b'\r'),
            '\t' => bytes.push(b'\t'),
            _ if c.is_control() => {}
            _ => bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    let pasted = bytes.get(start..).unwrap_or_default();
    let ends = pasted.iter().filter(|&&byte| byte == b'\r').count();
    // The last line may have no end; one that has would run as well.
    let lines = ends + usize::from(pasted.last().is_some_and(|&byte| byte != b'\r'));
    if bracketed {
        bytes.extend_from_slice(b"\x1b[201~");
    } else if ends > 0 {
        return Paste::Ask { lines, bytes };
    }
    Paste::Send(bytes)
}
