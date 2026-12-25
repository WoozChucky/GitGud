//! What belongs to the place of the caret: the bracket that goes with the one
//! beside it, or the two around it, and the guide of its block. Looked for when
//! the caret goes elsewhere, not while scrolling.

use std::ops::Range;

use gud_diff::{Side, Text};

use super::colours::{Bracket, Colours};
use super::pane::Pane;

/// A character of one of the texts: its line and its byte there.
type At = (u32, u32);

/// An opening bracket and the one that closes it.
pub type Pair = [At; 2];

/// The brackets of a line. In texts and comments there are none.
fn brackets<'a>(
    text: &'a Text,
    colours: &'a Colours,
    line: u32,
) -> impl DoubleEndedIterator<Item = (u32, u8)> + 'a {
    let bytes = text.line(line).as_bytes();
    let tokens = colours.line(line).iter().filter(|token| matches!(token.bracket, Bracket::Level(_)));
    tokens.filter_map(|token| Some((token.start.into(), *bytes.get(token.start as usize)?)))
}

fn closes(open: u8) -> Option<u8> {
    match open {
        b'(' => Some(b')'),
        b'[' => Some(b']'),
        b'{' => Some(b'}'),
        _ => None,
    }
}

/// The bracket that closes the one at a place.
fn end_of(text: &Text, colours: &Colours, (line, byte): At, open: u8) -> Option<At> {
    let mut waiting = vec![closes(open)?];
    let rest = brackets(text, colours, line).filter(move |bracket| bracket.0 > byte);
    let rest = rest.map(|bracket| (line, bracket));
    let below = (line + 1..colours.len()).flat_map(|line| {
        let all = brackets(text, colours, line);
        all.map(move |bracket| (line, bracket))
    });
    for (line, (byte, bracket)) in rest.chain(below) {
        if let Some(close) = closes(bracket) {
            waiting.push(close);
            continue;
        }
        // It also ends what was not closed within it.
        let at = waiting.iter().rposition(|&close| close == bracket)?;
        if at == 0 {
            return Some((line, byte));
        }
        waiting.truncate(at);
    }
    None
}

/// The brackets that are open before a place, the innermost first.
fn open_before<'a>(
    text: &'a Text,
    colours: &'a Colours,
    (line, byte): At,
) -> impl Iterator<Item = (At, u8)> + 'a {
    let own = brackets(text, colours, line).rev().filter(move |bracket| bracket.0 < byte);
    let own = own.map(move |bracket| (line, bracket));
    let above = (0..line).rev().flat_map(|line| {
        let all = brackets(text, colours, line).rev();
        all.map(move |bracket| (line, bracket))
    });
    let mut closed: Vec<u8> = Vec::new();
    own.chain(above).filter_map(move |(line, (byte, bracket))| {
        match (closes(bracket), closed.last()) {
            (None, _) => closed.push(bracket),
            (Some(close), Some(&last)) if close == last => drop(closed.pop()),
            // Not closed within others that are.
            (Some(_), Some(_)) => {}
            (Some(_), None) => return Some(((line, byte), bracket)),
        }
        None
    })
}

/// The brackets of the caret: those that it is beside, the one after it
/// first, or else those around it, as in Monaco.
pub fn pair(text: &Text, colours: &Colours, (line, byte): At) -> Option<Pair> {
    let beside = |wanted: u32| {
        let found = brackets(text, colours, line).find(|bracket| bracket.0 == wanted)?;
        let at = (line, found.0);
        if closes(found.1).is_some() {
            return Some([at, end_of(text, colours, at, found.1)?]);
        }
        let mut open = open_before(text, colours, at);
        Some([open.find(|(_, open)| closes(*open) == Some(found.1))?.0, at])
    };
    let around = || {
        open_before(text, colours, (line, byte)).take(100).find_map(|(at, open)| {
            let end = end_of(text, colours, at, open)?;
            (end >= (line, byte)).then_some([at, end])
        })
    };
    beside(byte).or_else(|| beside(byte.checked_sub(1)?)).or_else(around)
}

/// For which place it was looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Made {
    rows: u64,
    side: Side,
    at: At,
    /// How many lines had their colours.
    colours: u32,
}

#[derive(Default)]
pub struct Around {
    made: Option<Made>,
    side: Option<Side>,
    pub pair: Option<Pair>,
    /// Which guide it is, from 1 on, and along which lines.
    guide: Option<(u32, Range<u32>)>,
    #[cfg(test)]
    pub count: u32,
}

impl Around {
    /// The brackets that a line has of the pair, by their bytes.
    pub fn in_line(&self, side: Side, line: u32) -> impl Iterator<Item = u32> + '_ {
        let pair = self.pair.iter().filter(move |_| self.side == Some(side)).flatten();
        pair.filter(move |at| at.0 == line).map(|at| at.1)
    }

    /// Which of the guides in front of a line is that of the caret.
    pub fn guide(&self, side: Side, line: u32) -> Option<u32> {
        let guide = self.guide.as_ref().filter(|_| self.side == Some(side));
        guide.filter(|(_, lines)| lines.contains(&line)).map(|(level, _)| level - 1)
    }
}

impl Pane {
    /// Where the caret is, in the text that it is in.
    fn caret(&self) -> Option<(Side, At)> {
        if !self.has_caret() {
            return None;
        }
        let side = self.side();
        let first = || self.sheet().map(|sheet| sheet.first(side));
        let at = self.selection().map(|selection| selection.head).or_else(first)?;
        let (side, line) = self.sheet()?.line(at.flat, side)?;
        Some((side, (line, at.byte)))
    }

    /// Runs before each picture, and most of the time finds nothing to do.
    pub(super) fn fit_around(&mut self) {
        let (Some(shown), Some((side, at))) = (&self.shown, self.caret()) else {
            self.around = Around::default();
            return;
        };
        let colours = if side == Side::Old { &shown.old } else { &shown.new };
        let made = Made { rows: shown.rows.id(), side, at, colours: colours.len() };
        if self.around.made == Some(made) {
            return;
        }
        let sheet = &shown.rows.sheet;
        let is_only_caret = self.selection().is_none_or(|selection| selection.is_empty());
        let pair = is_only_caret.then(|| pair(sheet.text(side), colours, at)).flatten();
        let guide = sheet.blocks(side).guide(at.0);
        self.around = Around {
            made: Some(made),
            side: Some(side),
            pair,
            guide,
            #[cfg(test)]
            count: self.around.count + 1,
        };
    }

    /// Goes to the other bracket, or from within to the closing one.
    pub(super) fn go_to_bracket(&mut self, cx: &mut gpui::Context<Self>) {
        let (Some((side, at)), Some([open, close])) = (self.caret(), self.around.pair) else { return };
        let is_at = |bracket: At| bracket.0 == at.0 && (bracket.1..=bracket.1 + 1).contains(&at.1);
        let to = if is_at(close) { open } else { close };
        let Some(flat) = self.sheet().and_then(|sheet| sheet.flat_of(side, to.0)) else { return };
        let place = super::sheet::Place { flat, byte: to.1 };
        self.go_to(place..place, self.side(), cx);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    fn found(file: &str, code: &str) -> Option<String> {
        let at = code.find('|').unwrap();
        let text = Text::new(code.replacen('|', "", 1));
        let colours = super::super::colours::whole_with_brackets(file, &text, &AtomicBool::new(false));
        let before = &code[..at];
        let line = before.matches('\n').count() as u32;
        let byte = (at - before.rfind('\n').map_or(0, |end| end + 1)) as u32;
        let pair = pair(&text, &colours, (line, byte))?;
        // The text with the pair in it as «».
        let mut lines: Vec<String> = (0..text.len()).map(|line| text.line(line).to_owned()).collect();
        for ((line, byte), mark) in pair.into_iter().zip(["«", "»"]).rev() {
            lines[line as usize].replace_range(byte as usize..byte as usize + 1, mark);
        }
        Some(lines.join("\n"))
    }

    #[test]
    fn the_bracket_beside_the_caret_has_its_partner() {
        let of = |code| found("a.ts", code);
        assert_eq!(of("f|(a, [b])").as_deref(), Some("f«a, [b]»"));
        assert_eq!(of("f(|a, [b])").as_deref(), Some("f«a, [b]»"));
        assert_eq!(of("f(a, [b])|").as_deref(), Some("f«a, [b]»"));
        // Between two, the one after the caret counts.
        assert_eq!(of("f(|[b])").as_deref(), Some("f(«b»)"));
        assert_eq!(of("f([b]|)").as_deref(), Some("f«[b]»"));
        assert_eq!(of("a {\n  b(\n  );\n}|").as_deref(), Some("a «\n  b(\n  );\n»"));
    }

    #[test]
    fn otherwise_those_around_it_count() {
        let of = |code| found("a.ts", code);
        assert_eq!(of("a {\n  b();\n  c|c;\n  d[1];\n}").as_deref(), Some("a «\n  b();\n  cc;\n  d[1];\n»"));
        assert_eq!(of("a| {}"), None);
    }

    #[test]
    fn brackets_in_text_do_not_count() {
        let of = |code| found("a.ts", code);
        assert_eq!(of("f|(')', /* ) */ a)").as_deref(), Some("f«')', /* ) */ a»"));
        assert_eq!(of("f('|(')").as_deref(), Some("f«'('»"));
    }

    #[test]
    fn what_is_not_closed_has_no_partner() {
        let of = |code| found("a.ts", code);
        assert_eq!(of("f|(a"), None);
        // The bracket around it ends it.
        assert_eq!(of("f{ |( }"), Some("f« ( »".into()));
        assert_eq!(of("f{ ( |}"), Some("f« ( »".into()));
        assert_eq!(of("|) f()"), None);
    }
}
