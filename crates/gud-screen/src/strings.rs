//! Keeps endless strings away from the parser.

/// The most that is kept of one string a program sends (`ESC ] ...`). The
/// parser collects such a string until its end, however long it gets. What
/// GitGud uses, colours and links, is far shorter.
pub(crate) const LIMIT: usize = 16 * 1024;

/// A part of the output, as [`Strings::next`] cuts it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Part<'a> {
    /// For the parser.
    Pass(&'a [u8]),
    /// The end of a string that was too long. The parser needs it to get out
    /// of the string, but what it then makes of it must not count.
    Close(&'a [u8]),
}

/// Follows the output just far enough to know when it is inside a string.
#[derive(Default)]
pub(crate) struct Strings {
    at: At,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum At {
    #[default]
    Text,
    /// After ESC.
    Escape,
    /// Inside a string of which this much has passed.
    String(usize),
}

impl At {
    /// Where the parser is after `byte`; the same transitions as in `vte`.
    fn after(self, byte: u8) -> At {
        match (self, byte) {
            (_, 0x1b) => At::Escape,
            (At::Escape, b']') => At::String(0),
            // Neither ends an escape sequence nor becomes a part of it.
            (At::Escape, 0x00..=0x17 | 0x19 | 0x1c..=0x1f | 0x7f..) => At::Escape,
            (At::String(_), 0x07 | 0x18 | 0x1a) => At::Text,
            (At::String(length), _) => At::String(length + 1),
            _ => At::Text,
        }
    }
}

impl Strings {
    /// Takes the next part off the front of `bytes`; `None` when nothing in
    /// it is for the parser.
    pub(crate) fn next<'a>(&mut self, bytes: &mut &'a [u8]) -> Option<Part<'a>> {
        if matches!(self.at, At::String(length) if length >= LIMIT) {
            // Skip to the end of the string.
            let Some(end) = bytes.iter().position(|byte| matches!(byte, 0x07 | 0x18 | 0x1a | 0x1b)) else {
                *bytes = &[];
                return None;
            };
            let (close, rest) = bytes.get(end..).unwrap_or_default().split_at_checked(1)?;
            *bytes = rest;
            close.iter().for_each(|&byte| self.at = self.at.after(byte));
            return Some(Part::Close(close));
        }
        let mut length = 0;
        for &byte in *bytes {
            self.at = self.at.after(byte);
            length += 1;
            if matches!(self.at, At::String(length) if length >= LIMIT) {
                break;
            }
        }
        let (pass, rest) = bytes.split_at_checked(length)?;
        *bytes = rest;
        (!pass.is_empty()).then_some(Part::Pass(pass))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What passes, joined, and how many strings were closed.
    fn through(pieces: &[&[u8]]) -> (Vec<u8>, usize) {
        let mut strings = Strings::default();
        let (mut passed, mut closed) = (Vec::new(), 0);
        for piece in pieces {
            let mut rest = *piece;
            while !rest.is_empty() {
                match strings.next(&mut rest) {
                    Some(Part::Pass(bytes)) => passed.extend_from_slice(bytes),
                    Some(Part::Close(bytes)) => {
                        assert_eq!(bytes.len(), 1);
                        closed += 1;
                    }
                    None => {}
                }
            }
        }
        (passed, closed)
    }

    #[test]
    fn ordinary_output_passes_unchanged() {
        let output =
            b"a\x1b[31mb\x1b]0;title\x07c\x1b]8;;http://a/\x1b\\link\x1b]8;;\x1b\\ \xe2\x82\xac \x1b\x1b\n]x";
        assert_eq!(through(&[output]), (output.to_vec(), 0));
        let single: Vec<&[u8]> = output.chunks(1).collect();
        assert_eq!(through(&single), (output.to_vec(), 0));
    }

    #[test]
    fn a_long_string_is_cut_and_the_text_after_it_is_not() {
        for end in [&b"\x07"[..], b"\x1b\\", b"\x18"] {
            let mut output = b"before\x1b]0;".to_vec();
            output.extend(vec![b'x'; 3 * LIMIT]);
            output.extend(end);
            output.extend(b"after");
            let whole = through(&[&output]);
            assert_eq!(whole.1, 1);
            assert_eq!(whole.0.len(), b"before\x1b]".len() + LIMIT + end.len() - 1 + b"after".len());
            assert!(whole.0.ends_with(b"after"));
            let pieces: Vec<&[u8]> = output.chunks(1000).collect();
            assert_eq!(through(&pieces), whole);
        }
    }

    #[test]
    fn a_string_of_the_greatest_length_is_kept_only_below_the_limit() {
        for (length, closed) in [(LIMIT - 1, 0), (LIMIT, 1)] {
            let mut output = b"\x1b]".to_vec();
            output.extend(vec![b'x'; length]);
            output.push(7);
            assert_eq!(through(&[&output]).1, closed);
        }
    }
}
