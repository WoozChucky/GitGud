use crate::WebUrl;

/// A text that has been read. What it shows is all in here: there is no kind
/// for pictures or HTML, so nobody can load or run one by mistake.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Document {
    pub blocks: Vec<Block>,
    /// Too long, too deep or too laborious to be shown whole. Say so below it.
    pub shortened: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// All levels look the same, so the level is not told.
    Heading(Vec<Inline>),
    Paragraph(Vec<Inline>),
    /// Shown as it is, without wrapping. No line break at its end.
    Code(String),
    Quote(Vec<Block>),
    List {
        /// The first number, or `None` for bullets.
        start: Option<u32>,
        /// Paragraphs that are directly in an item have no space around them.
        tight: bool,
        items: Vec<Vec<Block>>,
    },
    /// Every row has as many cells as the header.
    Table {
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Rule,
}

/// Blanks are joined as a browser does when it lays out a line: there are never
/// two in a row, none at the start or end of a line, and no line breaks other
/// than [`Inline::Break`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Code(String),
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Strike(Vec<Inline>),
    Break,
    /// Never holds another link.
    Link {
        url: WebUrl,
        label: Vec<Inline>,
    },
}

/// Brings one line of text into the form promised at [`Inline`], without what
/// has nothing to show. Empty if nothing is left.
pub(crate) fn tidy(mut line: Vec<Inline>) -> Vec<Inline> {
    join_blanks(&mut line, &mut true);
    trim_ends(&mut line, &mut true);
    drop_empty(line)
}

fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// `after_blank` tells whether a blank here would follow another, or start a
/// line.
fn join_blanks(line: &mut [Inline], after_blank: &mut bool) {
    for inline in line {
        match inline {
            Inline::Text(text) | Inline::Code(text) => {
                let mut joined = String::with_capacity(text.len());
                for c in text.chars() {
                    let blank = is_blank(c);
                    if !blank {
                        joined.push(c);
                    } else if !*after_blank {
                        joined.push(' ');
                    }
                    *after_blank = blank;
                }
                *text = joined;
            }
            Inline::Break => *after_blank = true,
            Inline::Strong(inner)
            | Inline::Emphasis(inner)
            | Inline::Strike(inner)
            | Inline::Link { label: inner, .. } => join_blanks(inner, after_blank),
        }
    }
}

/// Goes backwards; `at_end` tells whether only blanks followed in this line.
fn trim_ends(line: &mut [Inline], at_end: &mut bool) {
    for inline in line.iter_mut().rev() {
        match inline {
            Inline::Text(text) | Inline::Code(text) => {
                if *at_end && text.ends_with(' ') {
                    text.pop();
                }
                *at_end &= text.is_empty();
            }
            Inline::Break => *at_end = true,
            Inline::Strong(inner)
            | Inline::Emphasis(inner)
            | Inline::Strike(inner)
            | Inline::Link { label: inner, .. } => trim_ends(inner, at_end),
        }
    }
}

fn drop_empty(line: Vec<Inline>) -> Vec<Inline> {
    let mut kept: Vec<Inline> = Vec::with_capacity(line.len());
    for inline in line {
        let inline = match inline {
            Inline::Text(text) => {
                if let Some(Inline::Text(before)) = kept.last_mut() {
                    before.push_str(&text);
                    continue;
                }
                Inline::Text(text)
            }
            Inline::Strong(inner) => Inline::Strong(drop_empty(inner)),
            Inline::Emphasis(inner) => Inline::Emphasis(drop_empty(inner)),
            Inline::Strike(inner) => Inline::Strike(drop_empty(inner)),
            Inline::Link { url, label } => Inline::Link { url, label: drop_empty(label) },
            other => other,
        };
        let empty = match &inline {
            Inline::Text(text) | Inline::Code(text) => text.is_empty(),
            Inline::Strong(inner)
            | Inline::Emphasis(inner)
            | Inline::Strike(inner)
            | Inline::Link { label: inner, .. } => inner.is_empty(),
            Inline::Break => false,
        };
        if !empty {
            kept.push(inline);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Inline {
        Inline::Text(text.into())
    }

    #[test]
    fn blanks_are_joined_across_marks_and_cut_at_the_ends_of_a_line() {
        let line = vec![
            text(" a \n"),
            Inline::Strong(vec![text("\t b "), Inline::Code(" c  d ".into())]),
            text(" "),
            Inline::Break,
            text("  e\u{a0} "),
            Inline::Emphasis(vec![text(" ")]),
        ];
        assert_eq!(
            tidy(line),
            [
                text("a "),
                Inline::Strong(vec![text("b "), Inline::Code("c d".into())]),
                Inline::Break,
                text("e\u{a0}"),
            ]
        );
    }

    #[test]
    fn neighbouring_texts_become_one() {
        assert_eq!(tidy(vec![text("a"), text(""), text(" b"), text(" ")]), [text("a b")]);
        assert_eq!(tidy(vec![text(" "), Inline::Strong(vec![])]), []);
    }
}
