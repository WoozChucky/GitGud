//! Reads Markdown that comes from outside: descriptions and comments from the
//! hosts, answers of the AI. Both interfaces show the same: it follows
//! `app/ui/shared/Markdown.tsx`, and `tests/samples.rs` holds the two together.
//! The differences we know of are listed there with their reasons. Others show up
//! only in texts of random signs, mostly in marks that overlap.

#![deny(clippy::unwrap_used, clippy::indexing_slicing)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::indexing_slicing))]

mod address;
mod fit;
mod html;
mod read;
mod tree;
mod url;

pub use tree::{Block, Document, Inline};
pub use url::WebUrl;

/// What a single line break in the text means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breaks {
    /// It counts, as in comments on GitHub.
    Kept,
    /// It is a blank, as in files.
    Joined,
}

/// Longer texts are cut. The longest that GitHub takes are 64 KiB.
const MAX_LENGTH: usize = 256 * 1024;

/// Reads any text without failing. It takes time that grows with the length up
/// to the limit, so do it away from the interface and keep the result.
pub fn parse(text: &str, breaks: Breaks) -> Document {
    let whole = unwrap(text);
    let text = cut(whole);
    let mut document = read::document(text, breaks);
    document.shortened |= text.len() < whole.len();
    document
}

/// Models sometimes wrap the whole answer in a code fence.
fn unwrap(text: &str) -> &str {
    let blank = |c: char| c.is_whitespace() || c == '\u{feff}';
    let inside = || {
        let fenced = text.trim_start_matches(blank).strip_prefix("```")?;
        let named = ["markdown", "md"].iter().find_map(|name| {
            let start = fenced.get(..name.len())?;
            start.eq_ignore_ascii_case(name).then(|| fenced.get(name.len()..))?
        })?;
        let content = named.trim_start_matches([' ', '\t']).strip_prefix('\n')?;
        content.trim_end_matches(blank).strip_suffix("\n```")
    };
    inside().unwrap_or(text)
}

/// The part of a text that is shown, up to the end of a line if one is near.
fn cut(text: &str) -> &str {
    if text.len() <= MAX_LENGTH {
        return text;
    }
    let end = text.floor_char_boundary(MAX_LENGTH);
    let start = text.get(..end).unwrap_or("");
    match start.rfind('\n') {
        Some(line) if end - line < 4096 => start.get(..line).unwrap_or(start),
        _ => start,
    }
}
