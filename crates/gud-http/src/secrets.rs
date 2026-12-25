//! Secrets kept out of what a server says.

use std::ops::Range;

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;

/// Shorter ones could be a part of any word.
const SHORTEST_IN_BASE64: usize = 6;

/// A text with `…` in place of every secret in it, in case a server repeats what
/// it was sent: as it is, as in an address, or as in a header, where it is in
/// base64 and may have a name in front. Before a text is cut, or the start of a
/// secret could stay.
pub fn without(text: &str, secrets: &[&str]) -> String {
    let read = Read::new(text);
    let mut found: Vec<Range<usize>> = Vec::new();
    for secret in secrets.iter().map(|secret| secret.trim()).filter(|secret| !secret.is_empty()) {
        found.extend(read.find(secret.as_bytes()));
        for form in in_base64(secret).iter().filter(|form| form.len() >= SHORTEST_IN_BASE64) {
            found.extend(read.find_base64(form));
        }
    }
    found.sort_by_key(|range| range.start);
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for Range { start, end } in found {
        if start >= at {
            out.push_str(&text[at..start]);
            out.push('…');
        }
        at = at.max(end);
    }
    out.push_str(&text[at..]);
    out
}

/// What a secret looks like in base64 after 0, 1 or 2 bytes that are not known,
/// and so after any name: only the letters that depend on nothing but itself.
fn in_base64(secret: &str) -> [String; 3] {
    [0, 1, 2].map(|before| {
        let bytes = [&[0; 2][..before], secret.as_bytes()].concat();
        let letters = STANDARD_NO_PAD.encode(&bytes);
        // A letter has 6 bits, a byte 8.
        letters[(before * 8).div_ceil(6)..bytes.len() * 8 / 6].to_string()
    })
}

/// A text with `%2F`, `\\/` and `\\u002f` read as what they stand for.
struct Read {
    bytes: Vec<u8>,
    /// Where each of them is in the text, and the end of the text.
    places: Vec<usize>,
}

impl Read {
    fn new(text: &str) -> Self {
        let from = text.as_bytes();
        let hex = |at: usize| from.get(at).and_then(|byte| char::from(*byte).to_digit(16));
        let (mut bytes, mut places, mut at) = (Vec::new(), Vec::new(), 0);
        while at < from.len() {
            places.push(at);
            let (byte, length) = match (from[at], hex(at + 1), hex(at + 2)) {
                (b'%', Some(high), Some(low)) => ((high * 16 + low) as u8, 3),
                // As JSON may write it.
                (b'\\', ..) if from[at..].starts_with(b"\\u00") => match (hex(at + 4), hex(at + 5)) {
                    (Some(high), Some(low)) => ((high * 16 + low) as u8, 6),
                    _ => (b'\\', 1),
                },
                (b'\\', ..) if from.get(at + 1) == Some(&b'/') => (b'/', 2),
                (byte, ..) => (byte, 1),
            };
            bytes.push(byte);
            at += length;
        }
        places.push(from.len());
        Self { bytes, places }
    }

    fn find<'a>(&'a self, what: &'a [u8]) -> impl Iterator<Item = Range<usize>> + 'a {
        let starts = self.bytes.windows(what.len()).enumerate();
        starts.filter(move |(_, part)| *part == what).map(|(at, _)| self.range(at..at + what.len()))
    }

    /// The whole word in base64 that has this in it, also when it is the kind
    /// for addresses.
    fn find_base64<'a>(&'a self, what: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        let is_letter = |byte: &u8| byte.is_ascii_alphanumeric() || b"+/-_=".contains(byte);
        let same = |(here, there): (&u8, u8)| {
            *here == there || matches!((*here, there), (b'-', b'+') | (b'_', b'/'))
        };
        let starts = self.bytes.windows(what.len()).enumerate();
        starts.filter(move |(_, part)| part.iter().zip(what.bytes()).all(same)).map(move |(at, _)| {
            let before = self.bytes[..at].iter().rev().take_while(|byte| is_letter(byte)).count();
            let after = self.bytes[at..].iter().take_while(|byte| is_letter(byte)).count();
            self.range(at - before..at + after)
        })
    }

    fn range(&self, of: Range<usize>) -> Range<usize> {
        self.places[of.start]..self.places[of.end]
    }
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};

    use super::*;

    const SECRET: &str = "ghp+a/b=0123456789&ü";

    #[test]
    fn a_secret_is_taken_out_in_every_form() {
        for form in [
            SECRET.to_string(),
            "ghp%2Ba%2Fb%3D0123456789%26%C3%BC".into(),
            "ghp+a%2fb=0123456789&%c3%bc".into(),
            "ghp+a\\/b=0123456789&ü".into(),
            "ghp+a/b=0123456789\\u0026ü".into(),
            STANDARD.encode(SECRET),
            URL_SAFE_NO_PAD.encode(SECRET),
            STANDARD.encode(format!(":{SECRET}")),
            STANDARD.encode(format!("me:{SECRET}")),
            STANDARD.encode(format!("x-token-auth:{SECRET}")),
            URL_SAFE_NO_PAD.encode(format!("me@example.org:{SECRET}")),
        ] {
            let said = format!("Bad token \"{form}\", ü%, {form}");
            assert_eq!(without(&said, &[SECRET]), "Bad token \"…\", ü%, …", "{form}");
        }
    }

    #[test]
    fn everything_else_stays() {
        assert_eq!(
            without("as it is: 100% of \\/ and %zz %e", &["", "  ", "abc"]),
            "as it is: 100% of \\/ and %zz %e"
        );
        assert_eq!(without("abc is wrong: abcabc", &[" abc "]), "… is wrong: ……");
        assert_eq!(without("", &["abc"]), "");
        // Two secrets, one a part of the other.
        assert_eq!(without("key=abcdef;", &["abc", "abcdef"]), "key=…;");
        assert_eq!(without("key=abcdef;", &["abcdef", "cde"]), "key=…;");
    }
}
