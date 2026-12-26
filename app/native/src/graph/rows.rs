//! What a row says: its labels, its subject, who wrote it and when, cut to the
//! width of the columns.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{px, App, Font, FontStyle, FontWeight, Hsla, Pixels, ShapedLine, SharedString, TextRun, Window};
use gud_graph::geometry::Columns;
use gud_graph::model::{Commit, RefKind};
use gud_graph::GraphModel;

use crate::dates;
use crate::texts::texts;
use crate::theme::{tokens, Tokens};

/// A line of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Row {
    /// What is not committed yet. It is above all commits.
    Changes,
    Commit(u32),
}

/// Left and right of the labels, and between them.
pub const REFS_PAD: Pixels = px(8.);
pub const GAP: Pixels = px(4.);
/// Left and right of the text in a label, with its border.
const CHIP_PAD: Pixels = px(8.);
/// The least of it, before a label is left out for want of room.
const CHIP_PAD_MIN: Pixels = px(2.);
const CHECK: Pixels = px(11.);
/// A label is not cut before it is this wide when all of them are shown.
const CHIP_MAX: Pixels = px(280.);

const SUBJECT_LEFT: Pixels = px(8.);
const SUBJECT_RIGHT: Pixels = px(14.);
const META_GAP: Pixels = px(10.);
/// The most that author and time take of the column.
const META: f32 = 0.45;

/// No screen is wide enough for more, and shaping all of it would take long.
const LONGEST: usize = 1000;

/// The name of a branch or a tag.
#[derive(Clone)]
pub struct Chip {
    /// None says that HEAD is here and on no branch.
    pub kind: Option<RefKind>,
    pub name: SharedString,
    pub is_current: bool,
    /// The end of its name is not shown.
    pub is_cut: bool,
    /// From the left end of the row.
    pub left: Pixels,
    pub width: Pixels,
    /// Left and right of its text.
    pub pad: Pixels,
    pub text: ShapedLine,
}

impl Chip {
    pub fn right(&self) -> Pixels {
        self.left + self.width
    }

    /// Where its text begins.
    pub fn text_left(&self) -> Pixels {
        self.left + self.pad + self.check()
    }

    fn check(&self) -> Pixels {
        if self.is_current {
            CHECK + GAP
        } else {
            px(0.)
        }
    }

    fn frame(&self) -> Pixels {
        self.pad * 2. + self.check()
    }
}

pub struct RowText {
    pub lane: u32,
    /// The first label; all of them are made when the mouse is there.
    pub chips: Vec<Chip>,
    /// How many labels more there are, and where that is said.
    pub more: Option<(Pixels, ShapedLine)>,
    pub subject: ShapedLine,
    /// All of the subject, when its end is not shown.
    pub whole: Option<SharedString>,
    /// Author and time, and where they begin.
    pub meta: Option<(Pixels, ShapedLine)>,
}

/// What the texts were made for. Anything else needs others.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// Of the model. The same row may be another commit in the next one.
    pub revision: u64,
    pub columns: Columns,
    /// Without the scrollbar.
    pub width: f64,
    pub changes: usize,
    pub conflicts: usize,
    /// Times are told in minutes at the least.
    pub minute: i64,
    pub absolute: bool,
    /// Another one after the user has chosen another language.
    pub texts: usize,
}

/// The texts of the rows that were visible in the last frame.
#[derive(Default)]
pub struct RowTexts {
    shape: Option<Shape>,
    rows: HashMap<Row, Rc<RowText>>,
}

impl RowTexts {
    /// The texts of these rows. Only what was not visible before is made anew.
    pub fn take(
        &mut self,
        rows: impl Iterator<Item = Row>,
        shape: Shape,
        model: &GraphModel,
        window: &Window,
        cx: &App,
    ) -> Vec<(Row, Rc<RowText>)> {
        if self.shape.as_ref() != Some(&shape) {
            self.rows.clear();
        }
        let shaper = Shaper::new(window, cx);
        let mut before = std::mem::take(&mut self.rows);
        let mut list = Vec::new();
        for row in rows {
            let text = match before.remove(&row) {
                Some(text) => text,
                None => Rc::new(shaper.row(row, model, &shape, cx)),
            };
            self.rows.insert(row, text.clone());
            list.push((row, text));
        }
        self.shape = Some(shape);
        list
    }
}

/// Turns text into glyphs.
pub struct Shaper<'a> {
    window: &'a Window,
    tokens: std::sync::Arc<Tokens>,
}

/// The parts of a style that differ here.
#[derive(Clone, Copy)]
struct Ink {
    size: Pixels,
    weight: FontWeight,
    style: FontStyle,
    colour: Hsla,
}

impl<'a> Shaper<'a> {
    pub fn new(window: &'a Window, cx: &App) -> Self {
        Self { window, tokens: tokens(cx) }
    }

    fn shape(&self, text: &str, ink: Ink) -> ShapedLine {
        let font = Font { weight: ink.weight, style: ink.style, ..self.tokens.font_ui.clone() };
        let run = TextRun {
            len: text.len(),
            font,
            color: ink.colour,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        self.window.text_system().shape_line(SharedString::from(text.to_owned()), ink.size, &[run], None)
    }

    /// As much of the text as there is room for, and whether that is not all.
    fn fit(&self, text: &str, ink: Ink, room: Pixels) -> (ShapedLine, bool) {
        let start = head(text, LONGEST);
        let whole = self.shape(start, ink);
        if whole.width() <= room && start.len() == text.len() {
            return (whole, false);
        }
        let dots = self.shape("…", ink).width();
        let end = whole.index_for_x((room - dots).max(px(0.))).unwrap_or(start.len());
        // As in a browser, the first character stays where there is no room for it.
        let end = end.max(start.chars().next().map_or(0, char::len_utf8));
        let kept = start.get(..end).unwrap_or_default();
        (self.shape(&format!("{kept}…"), ink), true)
    }

    fn subject_ink(&self) -> Ink {
        let tokens = &self.tokens;
        Ink { size: tokens.text_lg, weight: FontWeight::NORMAL, style: FontStyle::Normal, colour: tokens.fg }
    }

    fn small_ink(&self) -> Ink {
        Ink { size: self.tokens.text_md, ..self.subject_ink() }
    }

    fn row(&self, row: Row, model: &GraphModel, shape: &Shape, cx: &App) -> RowText {
        let left = px((shape.columns.refs + shape.columns.band) as f32) + SUBJECT_LEFT;
        let right = px(shape.width as f32) - SUBJECT_RIGHT;
        let room = (right - left).max(px(0.));
        let commit = match row {
            Row::Changes => None,
            Row::Commit(row) => model.commit(row).map(|commit| (row, commit)),
        };
        let Some((row, commit)) = commit else {
            let texts = texts(cx);
            let (style, colour, text) = if shape.conflicts > 0 {
                let text = texts.with("conflicts.waiting", &[("n", &shape.conflicts)]);
                (FontStyle::Normal, self.tokens.amber, format!("!  {text}"))
            } else {
                let text = texts.with("tabs.commits.wip", &[("n", &shape.changes)]);
                (FontStyle::Italic, self.tokens.fg_dim, text)
            };
            let ink = Ink { style, colour, ..self.subject_ink() };
            let (subject, _) = self.fit(&text, ink, room);
            return RowText { lane: 0, chips: Vec::new(), more: None, subject, whole: None, meta: None };
        };
        let meta = (!shape.columns.narrow(shape.width)).then(|| self.meta(&commit, room, cx));
        let taken = meta.as_ref().map_or(px(0.), |meta| meta.width() + META_GAP);
        let is_head = model.head_row == Some(row);
        let weight = if is_head { self.tokens.semibold } else { FontWeight::NORMAL };
        let (subject, is_cut) = self.fit(commit.subject, Ink { weight, ..self.subject_ink() }, room - taken);
        let whole = is_cut.then(|| SharedString::from(commit.subject.to_owned()));
        let (chips, more) = self.folded(row, model, px(shape.columns.refs as f32));
        let meta = meta.map(|meta| (right - meta.width(), meta));
        RowText { lane: commit.lane, chips, more, subject, whole, meta }
    }

    fn meta(&self, commit: &Commit, room: Pixels, cx: &App) -> ShapedLine {
        let ink = Ink { colour: self.tokens.fg_dim, ..self.small_ink() };
        let text = format!("{} · {}", commit.author.name, dates::when(commit.time, cx));
        // A name can hold anything but a new line.
        self.fit(&text.replace(['\n', '\r'], " "), ink, room * META).0
    }

    /// All labels of a commit in the order they are shown.
    fn labels(&self, row: u32, model: &GraphModel) -> Vec<Chip> {
        let is_head = model.head_row == Some(row);
        let chip = |kind, name: &str, is_current| Chip {
            kind,
            name: SharedString::from(name.to_owned()),
            is_current,
            is_cut: false,
            left: px(0.),
            width: px(0.),
            pad: CHIP_PAD,
            text: ShapedLine::default(),
        };
        let detached = (is_head && model.head_branch.is_none()).then(|| chip(None, "HEAD", false));
        let refs = model.refs(row);
        let current = refs.and_then(|refs| refs.current());
        let shown = refs.into_iter().flat_map(|refs| refs.shown());
        let named = shown.map(|r| chip(Some(r.kind), &r.name, current == Some(r)));
        detached.into_iter().chain(named).collect()
    }

    fn chip_ink(&self, chip: &Chip) -> Ink {
        let is_bold = chip.is_current || chip.kind.is_none();
        let weight = if is_bold { self.tokens.semibold } else { FontWeight::NORMAL };
        Ink { weight, ..self.small_ink() }
    }

    /// Cuts the text of a label to `room` and says how wide it became.
    fn cut(&self, chip: &mut Chip, room: Pixels) {
        let inside = (room - chip.frame()).max(px(0.));
        let (text, is_cut) = self.fit(&chip.name, self.chip_ink(chip), inside);
        chip.width = chip.frame() + if is_cut { inside } else { text.width() };
        (chip.text, chip.is_cut) = (text, is_cut);
    }

    /// What is left and right of the texts of these labels when the last one is cut
    /// and still says that it is, with its first letter and the dots. In a narrow
    /// column that is less than usual, and can be less than nothing.
    fn pad(&self, chips: &[Chip], room: Pixels) -> Pixels {
        let Some((last, before)) = chips.split_last() else { return CHIP_PAD };
        let whole = |chip: &Chip| self.shape(head(&chip.name, LONGEST), self.chip_ink(chip)).width();
        let least = self.fit(&last.name, self.chip_ink(last), px(0.)).0.width().min(whole(last));
        let texts = before.iter().fold(least, |sum, chip| sum + whole(chip) + chip.check() + GAP);
        ((room - texts - last.check()) / (2. * chips.len() as f32)).min(CHIP_PAD)
    }

    /// The first label and how many more there are.
    fn folded(
        &self,
        row: u32,
        model: &GraphModel,
        column: Pixels,
    ) -> (Vec<Chip>, Option<(Pixels, ShapedLine)>) {
        let mut chips = self.labels(row, model);
        if chips.is_empty() {
            return (chips, None);
        }
        // That HEAD is detached is said beside the first label.
        let shown = if chips.first().is_some_and(|chip| chip.kind.is_none()) { 2 } else { 1 };
        let all = chips.len();
        chips.truncate(shown);
        let ink = Ink { size: self.tokens.text_sm, colour: self.tokens.fg_dim, ..self.subject_ink() };
        let (more, end, pad) = loop {
            let hidden = all - chips.len();
            let more = (hidden > 0).then(|| self.shape(&format!("+{hidden}"), ink));
            let more_width = more.as_ref().map_or(px(0.), |more| more.width() + GAP);
            let end = column - REFS_PAD - more_width;
            let pad = self.pad(&chips, end - REFS_PAD);
            if pad >= CHIP_PAD_MIN || chips.len() == 1 {
                break (more, end, pad.max(CHIP_PAD_MIN));
            }
            // A label nobody could read is better one of those that are counted.
            chips.pop();
        };
        let mut left = REFS_PAD;
        for chip in &mut chips {
            (chip.left, chip.pad) = (left, pad);
            self.cut(chip, end - left);
            left = chip.right() + GAP;
        }
        (chips, more.map(|more| (left, more)))
    }

    /// All labels beside each other, over the graph if they have to.
    pub fn unfolded(&self, row: u32, model: &GraphModel, column: f64) -> Vec<Chip> {
        let room = CHIP_MAX.max(px(column as f32) - REFS_PAD * 2.);
        let mut chips = self.labels(row, model);
        let mut left = REFS_PAD;
        for chip in &mut chips {
            chip.left = left;
            self.cut(chip, room);
            left = chip.right() + GAP;
        }
        chips
    }

    /// Below the last commit, while more of them are read.
    pub fn loading(&self, text: &str) -> ShapedLine {
        let ink = Ink { style: FontStyle::Italic, colour: self.tokens.fg_dim, ..self.subject_ink() };
        self.shape(text, ink)
    }
}

/// The beginning of a text, at most `bytes` long.
fn head(text: &str, bytes: usize) -> &str {
    let end = (0..=bytes.min(text.len())).rev().find(|&end| text.is_char_boundary(end));
    text.get(..end.unwrap_or(0)).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_never_cut_inside_of_a_character() {
        assert_eq!(head("Größe", 100), "Größe");
        assert_eq!(head("Größe", 3), "Gr");
        assert_eq!(head("Größe", 4), "Grö");
        assert_eq!(head("", 4), "");
    }
}
