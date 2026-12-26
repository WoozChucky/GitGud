//! The colours of a text that somebody writes in. After a change only the lines
//! are coloured again that it can have to do with; for as long as that takes
//! more than a moment, the rest is done off the interface's thread.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{prelude::*, rgb, Context, FontStyle, FontWeight, HighlightStyle, SharedString, Task, Window};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope, RopeExt as _,
};
use gud_highlight::{colour, Highlighter, LanguageId, State, Style, Token};

/// What a key may take of the time until the next picture.
const AT_ONCE: Duration = Duration::from_millis(3);
/// So much is done elsewhere before some of it is shown.
const PART: Duration = Duration::from_millis(40);

#[derive(Clone, Default)]
struct Line {
    tokens: Vec<Token>,
    /// For the line below.
    after: State,
}

/// The colours of the field, which the kit owns a part of.
#[derive(Clone)]
pub struct Paint(Rc<RefCell<Painted>>);

struct Painted {
    language: LanguageId,
    text: Rope,
    lines: Vec<Line>,
    /// The first line whose colours are from before a change, or not there yet.
    known: usize,
    /// Goes up with each change.
    version: u64,
    rest: Option<Task<()>>,
}

fn style(style: Style) -> HighlightStyle {
    let of = colour(style);
    let colour = rgb(u32::from_be_bytes([0, of.red, of.green, of.blue]));
    HighlightStyle {
        color: Some(colour.into()),
        font_weight: style.bold().then_some(FontWeight::BOLD),
        font_style: style.italic().then_some(FontStyle::Italic),
        ..HighlightStyle::default()
    }
}

fn paint(language: LanguageId, text: &Rope, row: usize, before: &State) -> Line {
    let line = text.slice_line(row).to_string();
    let line = line.strip_suffix('\r').unwrap_or(&line);
    let (tokens, after) = Highlighter::new(language).line(line, before);
    Line { tokens, after }
}

impl Painted {
    fn before(&self, row: usize) -> State {
        row.checked_sub(1)
            .and_then(|row| self.lines.get(row))
            .map(|line| line.after.clone())
            .unwrap_or_default()
    }

    /// The text became another one, in these lines only.
    fn change(&mut self, text: &Rope, old: Range<usize>, new: Range<usize>) {
        self.version += 1;
        self.text = text.clone();
        let old = old.start.min(self.lines.len())..old.end.min(self.lines.len());
        self.lines.splice(old.clone(), std::iter::repeat_n(Line::default(), new.len()));
        self.lines.resize(text.lines_len(), Line::default());
        let is_known = self.known >= old.end;
        let behind = if is_known { self.known - old.end + new.end } else { 0 };
        self.known = self.known.min(new.start);
        self.go_on(new.end, behind.min(self.lines.len()));
    }

    /// Colours what is not known, for a moment. From `same` on the lines are the
    /// old ones, and right up to `behind` as soon as one leaves off as before.
    fn go_on(&mut self, same: usize, behind: usize) {
        let start = Instant::now();
        let mut state = self.before(self.known);
        while let Some(old) = self.lines.get_mut(self.known) {
            let row = self.known;
            let line = paint(self.language, &self.text, row, &state);
            state = line.after.clone();
            let is_as_before = row >= same && row < behind && old.after == state;
            *old = line;
            self.known = row + 1;
            if is_as_before {
                self.known = behind.max(self.known);
                return;
            }
            if start.elapsed() > AT_ONCE {
                return;
            }
        }
    }
}

impl Paint {
    pub fn new(language: LanguageId) -> Self {
        let text = Rope::new();
        Self(Rc::new(RefCell::new(Painted {
            language,
            text,
            lines: Vec::new(),
            known: 0,
            version: 0,
            rest: None,
        })))
    }

    /// Whether every line has its colours.
    pub fn is_done(&self) -> bool {
        let painted = self.0.borrow();
        painted.known == painted.lines.len()
    }

    fn do_the_rest(&self, cx: &mut Context<EditorState>) {
        let mut painted = self.0.borrow_mut();
        if painted.rest.is_some() || painted.known == painted.lines.len() {
            return;
        }
        let paint_all = Rc::downgrade(&self.0);
        painted.rest = Some(cx.spawn(async move |field, cx| loop {
            let Some(painted) = paint_all.upgrade() else { return };
            let (language, text, from, before, version) = {
                let mut painted = painted.borrow_mut();
                if painted.known == painted.lines.len() {
                    painted.rest = None;
                    return;
                }
                let before = painted.before(painted.known);
                (painted.language, painted.text.clone(), painted.known, before, painted.version)
            };
            drop(painted);
            let part = cx.background_spawn(async move {
                let start = Instant::now();
                let mut state = before;
                let mut part = Vec::new();
                for row in from..text.lines_len() {
                    let line = paint(language, &text, row, &state);
                    state = line.after.clone();
                    part.push(line);
                    if start.elapsed() > PART {
                        break;
                    }
                }
                part
            });
            let part = part.await;
            let Some(painted) = paint_all.upgrade() else { return };
            {
                let mut painted = painted.borrow_mut();
                if painted.version == version {
                    painted.known = from + part.len();
                    painted.lines.splice(from..from + part.len(), part);
                }
            }
            if field.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
        }));
    }
}

impl InputHighlighter for Paint {
    fn language(&self) -> SharedString {
        SharedString::default()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        {
            let mut painted = self.0.borrow_mut();
            let all = 0..painted.lines.len();
            // A new field begins with an edit of a text that nobody has told of.
            let known = edit.filter(|_| painted.text.lines_len() == painted.lines.len());
            let (old, new) = match known {
                Some(edit) => {
                    let first = edit.start_position.row;
                    (first..edit.old_end_position.row + 1, first..edit.new_end_position.row + 1)
                }
                None => (all, 0..text.lines_len()),
            };
            painted.change(text, old, new);
        }
        self.do_the_rest(cx);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let painted = self.0.borrow();
        let text = &painted.text;
        let mut styles = Vec::new();
        let mut at = range.start;
        let mut row = text.offset_to_point(range.start.min(text.len())).row;
        while at < range.end {
            let start = text.line_start_offset(row);
            let end = text.line_start_offset(row + 1).max(start).min(range.end);
            let Some(Line { tokens, .. }) = painted.lines.get(row) else { break };
            for (n, token) in tokens.iter().enumerate() {
                // Those of a line from before the change can be too long for it.
                let from = text.floor_char_boundary((start + token.start as usize).min(end)).max(at);
                let to = tokens.get(n + 1).map_or(end, |next| start + next.start as usize);
                let to = text.floor_char_boundary(to.min(end));
                if from > at {
                    styles.push((at..from, HighlightStyle::default()));
                    at = from;
                }
                if to > at {
                    styles.push((at..to, style(token.style)));
                    at = to;
                }
            }
            if end > at {
                styles.push((at..end, HighlightStyle::default()));
                at = end;
            }
            row += 1;
        }
        if at < range.end {
            styles.push((at..range.end, HighlightStyle::default()));
        }
        styles
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANGUAGE: &str = "a.ts";

    fn new(text: &str) -> Painted {
        let language = gud_highlight::language_of(LANGUAGE, "").unwrap();
        let Paint(painted) = Paint::new(language);
        let mut painted = Rc::into_inner(painted).unwrap().into_inner();
        let text = Rope::from(text);
        let lines = text.lines_len();
        painted.change(&text, 0..0, 0..lines);
        painted
    }

    /// What is done elsewhere when it takes long.
    fn finish(painted: &mut Painted) {
        while painted.known < painted.lines.len() {
            let end = painted.lines.len();
            painted.go_on(end, 0);
        }
    }

    fn colours(painted: &Painted) -> Vec<Vec<(u32, String)>> {
        let line = |line: &Line| {
            line.tokens.iter().map(|of| (of.start, format!("{:?}", colour(of.style)))).collect()
        };
        painted.lines.iter().map(line).collect()
    }

    /// However a text came to be, it has the colours that it would have if it was
    /// opened like that.
    #[test]
    fn colours_follow_what_is_typed() {
        let mut text = "let a = 1;\n".repeat(30);
        let mut painted = new(&text);
        finish(&mut painted);
        let typed = ["/*", "*/", "`", "\n", "x", "\"b\"", "", "let c\n/* d", "\n\n"];
        let mut random = 7usize;
        let mut next = |most: usize| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345) % (1 << 31);
            (random >> 8) % most
        };
        for round in 0..400 {
            let start = next(text.len() + 1);
            let end = (start + next(20)).min(text.len());
            let with = typed[next(typed.len())];
            let rows = |of: &str, end: usize| {
                let row = |at: usize| of[..at].matches('\n').count();
                row(start)..row(end) + 1
            };
            let old = rows(&text, end);
            text.replace_range(start..end, with);
            let new_rows = rows(&text, start + with.len());
            painted.change(&Rope::from(text.as_str()), old, new_rows);
            // Now and then the next key comes before all of it has its colours.
            if round % 3 > 0 {
                finish(&mut painted);
                assert_eq!(
                    colours(&painted),
                    colours(&{
                        let mut whole = new(&text);
                        finish(&mut whole);
                        whole
                    }),
                    "after round {round}"
                );
            }
        }
    }
}
