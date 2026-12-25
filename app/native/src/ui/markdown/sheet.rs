//! Draws the lines of a text that are in view, and knows how high the others
//! are, or about how high. What can be asked for from outside while it is drawn
//! is in [`Sheet`].

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    div, point, prelude::*, px, relative, size, AnyElement, App, AvailableSpace, Bounds, Element, ElementId,
    Font, FontStyle, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, Pixels,
    Point, Role, ScrollHandle, SharedString, StrikethroughStyle, Style, StyledText, TextLayout, TextRun,
    UnderlineStyle, WeakEntity, Window,
};
use gpui_base::{
    Scrollbar, TestSupportExt as _, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun,
};

use super::lines::{Line, Lines, Marker, Part, Words};
use super::Markdown;
use crate::theme::{tokens, Tokens};
use crate::ui::press::tip_beside;
use crate::ui::{in_sight, pace, ring, tooltip, SCROLLBAR};

/// So much of a text is measured before it is in view, in microseconds: see
/// [`Words::cost`]. That goes on for some pictures.
const MEASURED_AHEAD: u32 = 20_000;
/// For the widths of all columns of a table, or of a block of code.
const MEASURED_FOR_WIDTH: u32 = 4_000;
/// For so many widths the heights are kept. One picture may ask for several.
const WIDTHS: usize = 3;
/// More links than this in one picture are no links that anybody could hit.
const MOST_LINKS: usize = 300;
/// Above and below the text of a cell, and at its sides.
const CELL: (f32, f32) = (5., 10.);
/// The same for a block of code, with its frame.
const CODE: (f32, f32) = (11., 13.);

/// How large the text is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Look {
    pub size: Pixels,
    /// The height of a line in relation to that.
    pub line: f32,
}

/// Where a piece of text stands: its line, and its cell in a table.
type Place = (usize, usize);

/// A piece of text in the picture of now.
struct Seen {
    at: Place,
    text: SharedString,
    layout: TextLayout,
    bounds: Bounds<Pixels>,
    /// What of it is not covered.
    mask: Bounds<Pixels>,
    selected: Option<Range<usize>>,
}

struct Heights {
    width: Pixels,
    scale: f32,
    /// Of each line, and whether it was measured.
    lines: Vec<(Pixels, bool)>,
    total: Pixels,
    /// The first line that may have to be measured, and what those before it
    /// cost.
    next: usize,
    spent: u32,
}

impl Heights {
    fn learn(&mut self, at: usize, height: Pixels) {
        if let Some(known) = self.lines.get_mut(at) {
            self.total += height - known.0;
            *known = (height, true);
        }
    }

    fn above(&self, line: usize) -> Pixels {
        self.lines.iter().take(line).fold(px(0.), |sum, (height, _)| sum + *height)
    }

    fn is_finished(&self) -> bool {
        self.next >= self.lines.len() || self.spent >= MEASURED_AHEAD
    }
}

/// What the last picture had.
#[derive(Default)]
struct Before {
    picture: u64,
    width: Pixels,
    /// These cost almost nothing in the next one.
    lines: Vec<usize>,
    /// The first line in view, and how high all above it was.
    first: Option<(usize, Pixels)>,
}

/// What is selected, from the top of the text.
struct Selected {
    from: Pixels,
    to: Pixels,
    known: HashMap<Place, Option<Range<usize>>>,
}

pub(super) struct Sheet {
    pub lines: Rc<Lines>,
    pub look: Look,
    pub selection: TextSelectionHandle,
    /// The last ones that were asked for come first.
    heights: RefCell<Vec<Heights>>,
    before: RefCell<Before>,
    /// How wide the columns of each table are when there is room for all.
    columns: RefCell<HashMap<usize, Rc<Vec<Pixels>>>>,
    codes: RefCell<HashMap<usize, Pixels>>,
    scrolls: RefCell<HashMap<ElementId, ScrollHandle>>,
    seen: RefCell<Vec<Seen>>,
    selected: RefCell<Option<Selected>>,
    /// The link with the keyboard has to be brought into view.
    pub reveal: Cell<bool>,
}

impl Sheet {
    pub fn new(lines: Rc<Lines>, look: Look, view: WeakEntity<Markdown>, cx: &mut App) -> Rc<Self> {
        let selection = TextSelectionHandle::new("", cx);
        // A drag changes the selection without a picture of its own.
        let changed = move |_: &_, cx: &mut App| drop(view.update(cx, |_, cx| cx.notify()));
        selection.subscribe(changed, cx).detach();
        let sheet = Rc::new(Self {
            lines,
            look,
            selection: selection.clone(),
            heights: RefCell::default(),
            before: RefCell::default(),
            columns: RefCell::default(),
            codes: RefCell::default(),
            scrolls: RefCell::default(),
            seen: RefCell::default(),
            selected: RefCell::default(),
            reveal: Cell::new(false),
        });
        let copied = Rc::downgrade(&sheet);
        selection.copy_with(move |_| copied.upgrade().map(|sheet| sheet.selected()).unwrap_or_default(), cx);
        sheet
    }

    pub fn height(&self) -> Pixels {
        self.heights.borrow().first().map_or(px(0.), |heights| heights.total)
    }

    /// Whether more of it will be measured in the next picture.
    pub fn is_measured(&self) -> bool {
        self.heights.borrow().first().is_none_or(Heights::is_finished)
    }

    pub fn said(&self, longest: usize) -> SharedString {
        let mut said = String::new();
        let mut left = longest;
        for text in self.lines.lines.iter().flat_map(Line::texts).filter(|text| !text.text.trim().is_empty())
        {
            if !said.is_empty() {
                said.push('\n');
                left = left.saturating_sub(1);
            }
            let from = said.len();
            said.extend(text.all_said().chars().take(left));
            left -= said[from..].chars().count();
            if left == 0 {
                said.push('…');
                break;
            }
        }
        said.into()
    }

    fn scroll(&self, id: ElementId) -> ScrollHandle {
        self.scrolls.borrow_mut().entry(id).or_default().clone()
    }

    // ---- what is selected ----

    /// Also of what is not in view.
    pub fn selected(&self) -> String {
        let (selected, heights) = (self.selected.borrow(), self.heights.borrow());
        let (Some(Selected { from, to, known }), Some(heights)) = (&*selected, heights.first()) else {
            return String::new();
        };
        let mut copied = String::new();
        let mut top = px(0.);
        let mut before: Option<&Line> = None;
        for (at, (line, (height, _))) in self.lines.lines.iter().zip(&heights.lines).enumerate() {
            let bottom = top + *height;
            if bottom > *from && top < *to {
                let is_in = |end: &Pixels| (top..bottom).contains(end);
                let cells = selected_in(at, line, known, (is_in(from), is_in(to)));
                if !cells.is_empty() {
                    if let Some(before) = before {
                        copied.push_str(between(before, line));
                    }
                    copied.push_str(&cells.join("\t"));
                    before = Some(line);
                }
            }
            top = bottom;
        }
        copied
    }

    fn select(&self, bounds: Bounds<Pixels>, cx: &mut App) {
        let mut seen = self.seen.borrow_mut();
        let runs: Vec<_> = (0u64..)
            .zip(&*seen)
            .map(|(at, seen)| {
                let run = TextSelectionRun::new(seen.text.clone(), seen.layout.clone(), seen.bounds);
                run.with_document_order(at)
            })
            .collect();
        let projection = self.selection.update_runs(&runs, cx);
        for (seen, range) in seen.iter_mut().zip(projection.ranges()) {
            seen.selected = range.clone().filter(|range| !range.is_empty());
        }
        let points = self.selection.snapshot(cx).and_then(|selected| selected.window_points());
        let mut selected = self.selected.borrow_mut();
        *selected = points.map(|points| {
            let (one, other) = (points.anchor().y - bounds.top(), points.cursor().y - bounds.top());
            // What went out of view with an end in it stays known.
            let mut known = selected.take().map(|before| before.known).unwrap_or_default();
            known.extend(seen.iter().map(|seen| (seen.at, seen.selected.clone())));
            Selected { from: one.min(other), to: one.max(other), known }
        });
    }

    // ---- sizes ----

    /// The height of all lines for this width. About those that were not in view
    /// it is a guess at first. `ahead` says whether some of them are measured
    /// now, as many as there is time for.
    pub fn measure(&self, width: Pixels, ahead: bool, window: &mut Window, cx: &mut App) -> Pixels {
        let scale = window.scale_factor();
        {
            let mut all = self.heights.borrow_mut();
            let known = all.iter().position(|known| known.width == width && known.scale == scale);
            if known != Some(0) {
                let heights = known.map(|at| all.remove(at)).unwrap_or_else(|| {
                    let guess = |line| (self.guess(line, width, window), false);
                    let lines: Vec<_> = self.lines.lines.iter().map(guess).collect();
                    let total = lines.iter().fold(px(0.), |sum, (height, _)| sum + *height);
                    Heights { width, scale, lines, total, next: 0, spent: 0 }
                });
                all.insert(0, heights);
                all.truncate(WIDTHS);
            }
        }
        while let Some((at, line)) = self.next().filter(|_| ahead) {
            if line.cost <= pace::AHEAD {
                if !pace::ahead(line.cost, cx) {
                    break;
                }
                let height = self.line_height(line, width, window, cx);
                if let Some(heights) = self.heights.borrow_mut().first_mut() {
                    heights.learn(at, height);
                }
            }
            if let Some(heights) = self.heights.borrow_mut().first_mut() {
                heights.next = at + 1;
                heights.spent += line.cost;
            }
        }
        self.height()
    }

    /// The next line to measure ahead.
    fn next(&self) -> Option<(usize, &Line)> {
        let mut heights = self.heights.borrow_mut();
        let heights = heights.first_mut()?;
        while !heights.is_finished() {
            let (at, line) = (heights.next, self.lines.lines.get(heights.next)?);
            if heights.lines.get(at).is_some_and(|(_, is_measured)| !is_measured) {
                return Some((at, line));
            }
            heights.next += 1;
            heights.spent += line.cost;
        }
        None
    }

    /// About how high a line is, without asking how wide its letters are.
    fn guess(&self, line: &Line, width: Pixels, window: &Window) -> Pixels {
        let room = width - px(line.inset);
        let lines = |halves: u32, breaks: u32, room: Pixels| {
            let filled = self.look.size * 0.5 * halves as f32 / room.max(px(20.));
            filled.ceil().max(1.) + breaks.saturating_sub(1) as f32
        };
        let text = |words: &Words, kind| {
            self.look.of(kind).line_height(window) * lines(words.halves, words.breaks, room)
        };
        px(line.above)
            + match &line.part {
                Part::Rule => px(1.),
                Part::Code { is_first, is_last, .. } => {
                    self.code_line(window) + px(CODE.0) * f32::from(u8::from(*is_first) + u8::from(*is_last))
                }
                Part::Text(words) => text(words, Kind::Text),
                Part::Heading(words) => text(words, Kind::Heading),
                Part::Row { cells, row, .. } => {
                    // The columns share the room by what is in them.
                    let halves = cells.iter().map(|cell| cell.halves).fold(0, u32::saturating_add);
                    let room = room - px(CELL.1 * 2.) * cells.len() as f32;
                    self.look.line_height(window) * lines(halves, 1, room)
                        + px(CELL.0 * 2. + if *row == 0 { 2. } else { 1. })
                }
            }
    }

    fn line_height(&self, line: &Line, width: Pixels, window: &mut Window, cx: &mut App) -> Pixels {
        let above = px(line.above);
        above
            + match &line.part {
                Part::Rule => px(1.),
                Part::Code { is_first, is_last, .. } => {
                    let edges = f32::from(u8::from(*is_first) + u8::from(*is_last));
                    let scrolls = *is_last && self.code_scrolls(line, width, window, cx);
                    let bar = if scrolls { SCROLLBAR } else { px(0.) };
                    self.code_line(window) + px(CODE.0) * edges + bar
                }
                Part::Text(words) | Part::Heading(words) => {
                    let kind = if matches!(line.part, Part::Heading(_)) { Kind::Heading } else { Kind::Text };
                    self.text_height(words, kind, width - px(line.inset), window, cx)
                }
                Part::Row { cells, table, row } => {
                    let columns = self.widths(*table, width - px(line.inset), window, cx);
                    let kind = if *row == 0 { Kind::Header } else { Kind::Text };
                    let heights = cells.iter().zip(&columns).map(|(cell, column)| {
                        self.text_height(cell, kind, *column - px(CELL.1 * 2. + 1.), window, cx)
                    });
                    let tallest = heights.fold(px(0.), Pixels::max).max(self.look.line_height(window));
                    let needed = columns.iter().fold(px(1.), |sum, width| sum + *width);
                    let scrolls = needed > width - px(line.inset) && self.is_last_row(*table, *row);
                    let bar = if scrolls { SCROLLBAR } else { px(0.) };
                    tallest + px(CELL.0 * 2. + if *row == 0 { 2. } else { 1. }) + bar
                }
            }
    }

    fn text_height(
        &self,
        words: &Words,
        kind: Kind,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Pixels {
        let look = self.look.of(kind);
        let (width, line) = (width.max(px(20.)), look.line_height(window));
        let runs = runs(words, kind, Hsla::default(), None, &tokens(cx));
        let shaped = window.text_system().shape_text(words.text.clone(), look.size, &runs, Some(width), None);
        let lines = shaped.unwrap_or_default();
        lines.iter().fold(px(0.), |sum, shaped| sum + shaped.size(line).height).max(line)
    }

    /// The height of a line of code.
    fn code_line(&self, window: &Window) -> Pixels {
        self.look.of(Kind::Code).line_height(window)
    }

    /// Of the text alone, on one line. What costs more than `most` is measured in
    /// part, and the rest is taken to be like that.
    fn natural(&self, words: &Words, kind: Kind, most: u32, window: &mut Window, cx: &mut App) -> Pixels {
        let look = self.look.of(kind);
        let beginning = (words.cost > most).then(|| words.beginning(most));
        let measured = beginning.as_ref().unwrap_or(words);
        let runs = runs(measured, kind, Hsla::default(), None, &tokens(cx));
        let shaped = window.text_system().shape_text(measured.text.clone(), look.size, &runs, None, None);
        let lines = shaped.unwrap_or_default();
        let widest = lines.iter().fold(px(0.), |most, line| most.max(line.size(px(1.)).width));
        (widest * (words.halves as f32 / measured.halves.max(1) as f32).max(1.)).ceil()
    }

    /// How wide the columns of a table are, with their edges.
    fn widths(&self, table: usize, room: Pixels, window: &mut Window, cx: &mut App) -> Vec<Pixels> {
        let known = self.columns.borrow().get(&table).cloned();
        let natural = known.unwrap_or_else(|| {
            let columns = self.lines.tables.get(table);
            let candidates = columns.into_iter().flatten().enumerate();
            let count = columns.into_iter().flatten().map(Vec::len).sum::<usize>();
            let most = MEASURED_FOR_WIDTH / u32::try_from(count).unwrap_or(u32::MAX).max(1);
            let widths = candidates.map(|(column, lines)| {
                let widths = lines.iter().filter_map(|line| match &self.lines.lines.get(*line)?.part {
                    Part::Row { cells, row, .. } => {
                        let kind = if *row == 0 { Kind::Header } else { Kind::Text };
                        Some(self.natural(cells.get(column)?, kind, most, window, cx))
                    }
                    _ => None,
                });
                let widest = widths.collect::<Vec<_>>().into_iter().fold(px(0.), Pixels::max);
                widest + px(CELL.1 * 2. + 1.)
            });
            let widths = Rc::new(widths.collect::<Vec<_>>());
            self.columns.borrow_mut().insert(table, widths.clone());
            widths
        });
        fit(&natural, room - px(1.))
    }

    fn is_last_row(&self, table: usize, row: usize) -> bool {
        self.lines.rows.get(table).is_some_and(|rows| row + 1 == *rows)
    }

    /// Whether a block of code is wider than its place.
    fn code_scrolls(&self, line: &Line, width: Pixels, window: &mut Window, cx: &mut App) -> bool {
        let Part::Code { block, .. } = &line.part else { return false };
        self.code_width(*block, window, cx) > width - px(line.inset) - px(2.)
    }

    fn code_width(&self, block: usize, window: &mut Window, cx: &mut App) -> Pixels {
        if let Some(known) = self.codes.borrow().get(&block) {
            return *known;
        }
        let longest = self.lines.codes.get(block).and_then(|line| self.lines.lines.get(*line));
        let words = longest.and_then(|line| line.texts().first());
        let text =
            words.map_or(px(0.), |words| self.natural(words, Kind::Code, MEASURED_FOR_WIDTH, window, cx));
        let width = text + px(CODE.1 * 2.);
        self.codes.borrow_mut().insert(block, width);
        width
    }
}

/// What is selected of a line. `ends` says whether the selection begins and
/// whether it ends there. What is known can be from before the other end was
/// moved away from this line.
fn selected_in(
    at: usize,
    line: &Line,
    known: &HashMap<Place, Option<Range<usize>>>,
    ends: (bool, bool),
) -> Vec<String> {
    let texts = line.texts().iter();
    if ends == (false, false) {
        return texts.map(Words::all_said).filter(|text| !text.is_empty()).collect();
    }
    let known: Vec<_> =
        texts.enumerate().map(|(cell, text)| (text, known.get(&(at, cell)).cloned().flatten())).collect();
    let first = known.iter().position(|(_, part)| part.is_some());
    let last = known.iter().rposition(|(_, part)| part.is_some());
    let (Some(first), Some(last)) = (first, last) else { return Vec::new() };
    let cells = known.into_iter().enumerate().filter_map(|(cell, (text, part))| {
        let part = match ends {
            (true, false) if cell >= first => part.map_or(0, |part| part.start)..text.text.len(),
            (false, true) if cell <= last => 0..part.map_or(text.text.len(), |part| part.end),
            (true, true) => part?,
            _ => return None,
        };
        Some(text.said(part)).filter(|text| !text.is_empty())
    });
    cells.collect()
}

/// What stands between two pieces of text on the clipboard.
fn between(before: &Line, line: &Line) -> &'static str {
    if let Some(joint) = line.joint {
        return joint;
    }
    let is_same = match (&before.part, &line.part) {
        (Part::Code { block: one, .. }, Part::Code { block: other, .. }) => one == other,
        (Part::Row { table: one, .. }, Part::Row { table: other, .. }) => one == other,
        _ => line.marker.is_some() && before.inset > 0.,
    };
    if is_same {
        "\n"
    } else {
        "\n\n"
    }
}

/// Columns that need less than their share keep what they need, and the others
/// share the rest. When even that is too little the table is wider than its
/// room and scrolls.
fn fit(natural: &[Pixels], room: Pixels) -> Vec<Pixels> {
    const NARROWEST: Pixels = px(60.);
    let mut widths: Vec<Option<Pixels>> = vec![None; natural.len()];
    let (mut rest, mut open) = (room, natural.len());
    let mut share = rest;
    loop {
        if open == 0 {
            break;
        }
        share = rest / open as f32;
        let before = open;
        for (width, natural) in widths.iter_mut().zip(natural) {
            if width.is_none() && *natural <= share {
                *width = Some(*natural);
                rest -= *natural;
                open -= 1;
            }
        }
        if open == before {
            break;
        }
    }
    let shared = share.max(NARROWEST).floor();
    let widths = widths.into_iter().zip(natural);
    widths.map(|(width, natural)| width.unwrap_or(shared.min(*natural))).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Heading,
    Header,
    Code,
}

impl Look {
    pub fn line_height(self, window: &Window) -> Pixels {
        window.pixel_snap(self.size * self.line)
    }

    fn of(self, kind: Kind) -> Self {
        match kind {
            Kind::Heading => Self { size: px(14.), line: 1.4 },
            // Its lines are as high as if it was as large as the text.
            Kind::Code => Self { size: self.size * 0.92, line: 1.5 / 0.92 },
            Kind::Text | Kind::Header => self,
        }
    }
}

/// `colour` is that of what has no mark.
fn runs(words: &Words, kind: Kind, colour: Hsla, hovered: Option<usize>, tokens: &Tokens) -> Vec<TextRun> {
    let is_strong = matches!(kind, Kind::Heading | Kind::Header);
    let plain = TextRun {
        len: 0,
        font: Font {
            weight: if is_strong { tokens.semibold } else { gpui::FontWeight::NORMAL },
            ..if kind == Kind::Code { tokens.font_mono.clone() } else { tokens.font_ui.clone() }
        },
        color: if is_strong { tokens.fg } else { colour },
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let mut runs = Vec::with_capacity(words.marks.len() * 2 + 1);
    let mut end = 0;
    for (range, mark) in &words.marks {
        if range.start > end {
            runs.push(TextRun { len: range.start - end, ..plain.clone() });
        }
        let mut run = TextRun { len: range.len(), ..plain.clone() };
        if mark.strong {
            run.font.weight = tokens.semibold;
            run.color = tokens.fg;
        }
        if mark.emphasis {
            run.font.style = FontStyle::Italic;
        }
        if mark.code && !mark.room {
            run.font.family = tokens.font_mono.family.clone();
            run.color = tokens.fg;
        }
        if mark.symbol {
            run.font.family = "Segoe UI Symbol".into();
        }
        if let Some(face) = mark.face {
            run.font.family = face.font().into();
        }
        if let Some(link) = mark.link {
            run.color = tokens.accent;
            let line = UnderlineStyle { thickness: px(1.), color: None, wavy: false };
            run.underline = (hovered == Some(link)).then_some(line);
        }
        if mark.strike {
            run.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
        }
        runs.push(run);
        end = range.end;
    }
    if words.text.len() > end {
        runs.push(TextRun { len: words.text.len() - end, ..plain });
    }
    runs
}

/// A piece of text that can be selected.
struct Piece {
    sheet: Rc<Sheet>,
    at: Place,
    text: SharedString,
    /// What stands on a ground of its own.
    code: Vec<Range<usize>>,
    styled: StyledText,
}

impl Element for Piece {
    type RequestLayoutState = ();
    /// Its place in what is seen.
    type PrepaintState = usize;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.styled.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> usize {
        self.styled.prepaint(id, inspector, bounds, &mut (), window, cx);
        let mut seen = self.sheet.seen.borrow_mut();
        seen.push(Seen {
            at: self.at,
            text: self.text.clone(),
            layout: self.styled.layout().clone(),
            bounds,
            mask: window.content_mask().bounds,
            selected: None,
        });
        seen.len() - 1
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        seen: &mut usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let selected = self.sheet.seen.borrow().get(*seen).and_then(|seen| seen.selected.clone());
        for part in self.code.iter().flat_map(|code| parts(&layout, bounds, code.clone())) {
            // Only as high as its letters.
            let above = (part.size.height - px(17.)).max(px(0.)) / 2.;
            let ground = Bounds::from_corners(
                part.origin + point(px(0.), above),
                part.bottom_right() - point(px(0.), above),
            );
            let tokens = tokens(cx);
            window.paint_quad(gpui::fill(ground, tokens.wash_white_strong).corner_radii(tokens.radius_xs));
        }
        let mut drawn = layout.paint_background(window, cx);
        if let Some(selected) = selected {
            let colour = tokens(cx).accent_selection;
            for part in parts(&layout, bounds, selected) {
                window.paint_quad(gpui::fill(part, colour));
            }
        }
        drawn = drawn.and_then(|()| layout.paint_foreground(window, cx));
        if let Err(error) = drawn {
            log::warn!("a text could not be drawn: {error}");
        }
    }
}

/// Where a part of a text is: a rectangle, or one each for its first line, those
/// in between and the last one.
fn parts(layout: &TextLayout, bounds: Bounds<Pixels>, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    let ends = (layout.position_for_index(range.start), layout.position_for_index(range.end));
    let (Some(start), Some(end)) = ends else { return Vec::new() };
    let line = layout.line_height();
    let row = |from: Point<Pixels>, to: Point<Pixels>| Bounds::from_corners(from, to);
    if start.y >= end.y {
        return vec![row(start, point(end.x, start.y + line))];
    }
    let (left, right) = (bounds.left(), bounds.right());
    let mut parts = vec![row(start, point(right, start.y + line))];
    if end.y > start.y + line {
        parts.push(row(point(left, start.y + line), point(right, end.y)));
    }
    parts.push(row(point(left, end.y), point(end.x, end.y + line)));
    parts.retain(|part| part.size.width > px(0.));
    parts
}

/// All of a text, as an element that is as high as it.
pub(super) struct Body {
    pub sheet: Rc<Sheet>,
    pub view: WeakEntity<Markdown>,
    pub hovered: Option<usize>,
    /// The link with the keyboard.
    pub at: Option<usize>,
    pub focus: gpui::FocusHandle,
    /// Nobody can reach it, so it has no links.
    pub is_still: bool,
}

pub(super) struct Drawn {
    lines: Vec<AnyElement>,
    links: Vec<AnyElement>,
    hitbox: Hitbox,
}

impl Body {
    fn words(&self, words: &Words, at: Place, kind: Kind, colour: Hsla, cx: &App) -> Piece {
        let runs = runs(words, kind, colour, self.hovered, &tokens(cx));
        let styled = StyledText::new(words.text.clone()).with_runs(runs);
        Piece { sheet: self.sheet.clone(), at, text: words.text.clone(), code: words.code(), styled }
    }

    fn line(&self, at: usize, line: &Line, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
        let tokens = tokens(cx);
        let look = self.sheet.look;
        let colour = if line.in_quote() { tokens.fg_dim } else { tokens.fg_soft };
        let room = width - px(line.inset);
        let kind = match line.part {
            Part::Heading(_) => Kind::Heading,
            Part::Code { .. } => Kind::Code,
            _ => Kind::Text,
        };
        let own = look.of(kind);
        let role = match (&line.part, &line.marker) {
            (Part::Heading(_), _) => Role::Heading,
            (Part::Code { .. }, _) => Role::Code,
            (Part::Row { .. }, _) => Role::Row,
            (Part::Text(_), Some(_)) => Role::ListItem,
            (Part::Text(_) | Part::Rule, None) => Role::Paragraph,
            (Part::Rule, Some(_)) => Role::ListItem,
        };
        let content = match &line.part {
            Part::Text(words) | Part::Heading(words) => {
                self.words(words, (at, 0), kind, colour, cx).into_any_element()
            }
            Part::Rule => div().h(px(1.)).w_full().bg(tokens.border).into_any_element(),
            Part::Code { words, block, is_first, is_last } => {
                let piece = self.words(words, (at, 0), kind, tokens.fg, cx);
                let needed = self.sheet.code_width(*block, window, cx);
                let line = div()
                    .w(needed.max(room - px(2.)))
                    .h(own.line_height(window))
                    .px(px(CODE.1 - 1.))
                    .whitespace_nowrap()
                    .child(piece);
                let scrolls = needed > room - px(2.);
                div()
                    .w_full()
                    .relative()
                    .bg(tokens.bg)
                    .border_color(tokens.border)
                    .border_x_1()
                    .when(*is_first, |this| this.border_t_1().rounded_t(tokens.radius_sm).pt(px(CODE.0 - 1.)))
                    .when(*is_last, |this| this.border_b_1().rounded_b(tokens.radius_sm))
                    .child(self.scrolled(
                        line,
                        "code",
                        *block,
                        scrolls.then_some(needed),
                        is_last.then_some(CODE.0 - 1.),
                    ))
                    .into_any_element()
            }
            Part::Row { cells, table, row } => {
                let widths = self.sheet.widths(*table, room, window, cx);
                let needed = widths.iter().fold(px(1.), |sum, width| sum + *width);
                let kind = if *row == 0 { Kind::Header } else { Kind::Text };
                let cells = cells.iter().zip(&widths).enumerate().map(|(column, (words, width))| {
                    div()
                        .flex_none()
                        .w(*width)
                        .px(px(CELL.1))
                        .py(px(CELL.0))
                        .border_r_1()
                        .border_color(tokens.border)
                        .child(self.words(words, (at, column), kind, colour, cx))
                });
                let cells = div()
                    .flex()
                    .w(needed)
                    .border_l_1()
                    .border_b_1()
                    .when(*row == 0, |this| this.border_t_1())
                    .border_color(tokens.border)
                    .children(cells);
                let is_last = self.sheet.is_last_row(*table, *row);
                let scrolls = needed > room;
                self.scrolled(cells, "table", *table, scrolls.then_some(needed), is_last.then_some(0.))
            }
        };
        let label = line.texts().iter().map(Words::all_said).collect::<Vec<_>>().join(" ").replace('\n', " ");
        let marker = line.marker.clone().map(|marker| {
            let place = div().absolute().top(px(line.above));
            match marker {
                Marker::Number(number) => place
                    .left(px(line.inset - 22. - 40.))
                    .w(px(40. + 16.5))
                    .flex()
                    .justify_end()
                    .whitespace_nowrap()
                    .text_color(tokens.accent)
                    .child(number),
                Marker::Bullet(depth) => place
                    .left(px(line.inset - 17.))
                    .h(own.line_height(window))
                    .flex()
                    .items_center()
                    .child(bullet(depth, tokens.accent)),
            }
        });
        let bars = line.bars.iter().map(|bar| {
            let top = if bar.is_first { px(line.above) } else { px(0.) };
            div().absolute().left(px(bar.at)).top(top).bottom_0().w(px(3.)).bg(tokens.border)
        });
        let element = div()
            .relative()
            .w(width)
            .pt(px(line.above))
            .pl(px(line.inset))
            .text_size(own.size)
            .line_height(relative(own.line))
            .children(bars)
            .children(marker)
            .child(content);
        if line.part == Part::Rule {
            return element.into_any_element(); // nothing to say about it
        }
        element.id(("line", at)).test_support().role(role).aria_label(label).into_any_element()
    }

    /// What is too `wide` scrolls to the side, all lines of it together. `below`
    /// is the room under the last of them, and then comes that for the bar.
    fn scrolled(
        &self,
        line: gpui::Div,
        what: &'static str,
        number: usize,
        wide: Option<Pixels>,
        below: Option<f32>,
    ) -> AnyElement {
        let room = px(below.unwrap_or(0.));
        let Some(wide) = wide else { return div().pb(room).child(line).into_any_element() };
        let id = ElementId::from((what, number));
        let scroll = self.sheet.scroll(id.clone());
        let bar = below.map(|_| Scrollbar::horizontal(&scroll));
        let view = div().id(id).w_full().overflow_x_scroll().restrict_scroll_to_axis().track_scroll(&scroll);
        let line = div().w(wide).pb(room + if below.is_some() { SCROLLBAR } else { px(0.) }).child(line);
        div().relative().w_full().child(view.child(line)).children(bar).into_any_element()
    }

    /// The links in view, each as an element above its text.
    fn links(&self, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let radius = tokens(cx).radius_xs;
        let mut elements = Vec::new();
        let seen = self.sheet.seen.borrow();
        let mut count = 0;
        for seen in &*seen {
            let first = self.sheet.lines.links.partition_point(|link| (link.line, link.cell) < seen.at);
            let links = self.sheet.lines.links.iter().enumerate().skip(first);
            for (number, link) in links.take_while(|(_, link)| (link.line, link.cell) == seen.at) {
                let has_keyboard = self.at == Some(number);
                if count >= MOST_LINKS && !has_keyboard {
                    continue;
                }
                let parts = parts(&seen.layout, seen.bounds, link.range.clone());
                let parts = parts.into_iter().map(|part| (part, part.intersect(&seen.mask)));
                let parts: Vec<_> = parts
                    .filter(|(_, visible)| {
                        has_keyboard || (visible.size.width > px(0.) && visible.size.height > px(0.))
                    })
                    .collect();
                count += usize::from(!parts.is_empty());
                for (at, (part, visible)) in parts.into_iter().enumerate() {
                    let view = self.view.clone();
                    let hover = move |over: &bool, _: &mut Window, cx: &mut App| {
                        let over = *over;
                        let _ = view.update(cx, |view, cx| view.hover(number, over, cx));
                    };
                    let view = self.view.clone();
                    let open = move |event: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                        // Whoever drags over it wants its text.
                        if !is_drag(event) {
                            let _ = view.update(cx, |view, cx| view.open(number, cx));
                        }
                    };
                    let is_first = at == 0;
                    let place = if visible.size.width > px(0.) { visible } else { part };
                    let address = super::lines::one_line(link.url.as_str());
                    let is_ringed = has_keyboard && crate::ui::is_ringed(&self.focus, window, cx);
                    let is_told = is_ringed && is_first && visible.size.height > px(0.);
                    let element = div()
                        .id(("link", number * 4 + at))
                        .test_support()
                        .w(place.size.width)
                        .h(place.size.height)
                        .relative()
                        .cursor_pointer()
                        .when(is_first, |this| this.role(Role::Link).aria_label(link.label.clone()))
                        .on_hover(hover)
                        .on_click(open)
                        .aria_description(address.clone())
                        .tooltip(tooltip(address.clone()))
                        .when(has_keyboard && is_first, |this| {
                            this.track_focus(&self.focus.clone().tab_stop(true))
                        })
                        .when(is_ringed, |this| this.child(ring(0., radius, cx)))
                        // The mouse has its tooltip.
                        .when(is_told, |this| this.child(tip_beside(visible, &address, cx)));
                    let mut element = element.into_any_element();
                    let room = size(place.size.width, place.size.height).map(AvailableSpace::Definite);
                    element.prepaint_as_root(place.origin, room, window, cx);
                    if has_keyboard && is_first && self.sheet.reveal.get() {
                        // Until it is there: where a line is that was not drawn
                        // yet is only a guess.
                        self.sheet.reveal.set(visible.size.height < part.size.height);
                        in_sight::want(part, cx);
                    }
                    elements.push(element);
                }
            }
        }
        elements
    }
}

/// Full, empty and square, as in browsers.
fn bullet(depth: usize, colour: Hsla) -> impl IntoElement {
    let bullet = div().size(px(5.));
    match depth {
        0 => bullet.rounded_full().bg(colour),
        1 => bullet.rounded_full().border_1().border_color(colour),
        _ => bullet.bg(colour),
    }
}

/// Whether the mouse was moved between the press and letting go.
fn is_drag(event: &gpui::ClickEvent) -> bool {
    let gpui::ClickEvent::Mouse(event) = event else { return false };
    let moved = event.up.position - event.down.position;
    f32::from(moved.x).abs() + f32::from(moved.y).abs() > 4.
}

impl Element for Body {
    type RequestLayoutState = ();
    type PrepaintState = Drawn;

    fn id(&self) -> Option<ElementId> {
        Some("body".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let sheet = self.sheet.clone();
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                AvailableSpace::MinContent => px(0.),
                AvailableSpace::MaxContent => px(720.),
            });
            size(width, if width > px(0.) { sheet.measure(width, true, window, cx) } else { px(0.) })
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Drawn {
        let sheet = self.sheet.clone();
        let width = bounds.size.width;
        let laid_out = sheet.measure(width, false, window, cx);
        sheet.seen.borrow_mut().clear();
        let view = window.content_mask().bounds;
        let keyboard = self.at.and_then(|link| Some(sheet.lines.links.get(link)?.line));
        let picture = pace::picture(cx);
        let before = sheet.before.take();
        let is_known = |at: usize| {
            before.picture + 1 == picture && before.width == width && before.lines.binary_search(&at).is_ok()
        };
        // What is known better now may have changed how high it is above the view.
        // What is in view stays where it is all the same.
        let mut moved = before.first.map_or(px(0.), |(line, was)| {
            sheet.heights.borrow().first().map_or(px(0.), |heights| heights.above(line) - was)
        });
        let mut lines = Vec::new();
        let (mut drawn, mut first) = (Vec::new(), None);
        let mut is_full = false;
        let mut top = bounds.top() - moved;
        for (at, line) in sheet.lines.lines.iter().enumerate() {
            let known = sheet.heights.borrow().first().and_then(|heights| heights.lines.get(at).copied());
            let (mut height, is_measured) = known.unwrap_or_default();
            let is_seen = top + height >= view.top() && top <= view.bottom();
            let mut is_drawn = is_seen;
            if is_seen && !is_known(at) {
                // The others come with the next pictures, from the top to the
                // bottom.
                is_full = is_full || !pace::in_view(line.cost, cx);
                is_drawn = !is_full;
            }
            // What has the keyboard is there also when it is out of view, or the
            // window would take it for gone.
            if is_drawn || keyboard == Some(at) {
                let mut element = self.line(at, line, width, window, cx);
                let room = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
                let real = element.layout_as_root(room, window, cx).height;
                let mut place = top;
                if !is_measured || (real - height).abs() > px(0.5) {
                    if let Some(heights) = sheet.heights.borrow_mut().first_mut() {
                        heights.learn(at, real);
                    }
                    if top < view.top() {
                        // It comes in from above: its end stays.
                        place -= real - height;
                        moved += real - height;
                    } else {
                        height = real;
                    }
                }
                element.prepaint_at(point(bounds.left(), place), window, cx);
                lines.push(element);
                drawn.push(at);
            }
            top += height;
            if first.is_none() && top > view.top() {
                first = Some(at);
            }
        }
        let first = first.unwrap_or(sheet.lines.lines.len());
        let above = sheet.heights.borrow().first().map_or(px(0.), |heights| heights.above(first));
        sheet.before.replace(Before { picture, width, lines: drawn, first: Some((first, above)) });
        if moved.abs() > px(0.5) {
            in_sight::stay(Bounds::new(point(bounds.left(), view.top()), size(px(1.), px(1.))), moved, cx);
        }
        let is_moved = (sheet.height() - laid_out).abs() > px(0.5);
        // When there was no time left, something else in this picture had it, and
        // what is drawn costs nothing in the next one. So this comes to an end.
        if is_moved || is_full || !sheet.is_measured() {
            let view = self.view.clone();
            cx.defer(move |cx| drop(view.update(cx, |_, cx| cx.notify())));
        }
        let links = if self.is_still { Vec::new() } else { self.links(window, cx) };
        Drawn { lines, links, hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal) }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        drawn: &mut Drawn,
        window: &mut Window,
        cx: &mut App,
    ) {
        let texts = self.sheet.seen.borrow().iter().map(|seen| seen.bounds).collect();
        let registration = TextSelectionRegistration::new(drawn.hitbox.clone(), bounds)
            .with_text_bounds(texts)
            .with_rendered_element(&self.sheet.selection, window, cx)
            .in_paint_order();
        self.sheet.selection.register(registration, window, cx);
        self.sheet.select(bounds, cx);
        for element in drawn.lines.iter_mut().chain(&mut drawn.links) {
            element.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_share_the_room() {
        let fit = |natural: &[f32], room: f32| {
            let natural: Vec<_> = natural.iter().copied().map(px).collect();
            fit(&natural, px(room)).into_iter().map(f32::from).collect::<Vec<_>>()
        };
        assert_eq!(fit(&[50., 80.], 500.), [50., 80.]);
        assert_eq!(fit(&[50., 800., 900.], 450.), [50., 200., 200.]);
        assert_eq!(fit(&[100., 800., 150.], 600.), [100., 350., 150.]);
        assert_eq!(fit(&[800., 800., 20.], 90.), [60., 60., 20.], "it scrolls then");
        assert!(fit(&[], 90.).is_empty());
    }
}
