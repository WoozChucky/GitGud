//! Draws the lines of a [`Pane`]: one element for all of them, which only looks
//! at the rows that are seen. The bars, the heads of hunks and the commits
//! beside the lines are elements of their own on top of it, so that they can be
//! pressed, reached with Tab and read aloud.

use std::ops::Range;

use gpui::{
    fill, pattern_slash, point, prelude::*, px, rgb, rgba, size, AnyElement, App, AvailableSpace, Background,
    Bounds, ContentMask, CursorStyle, DispatchPhase, ElementId, Entity, FontStyle, FontWeight,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, ShapedLine, SharedString, Size, Style,
    TextAlign, TextRun, UnderlineStyle, Window, WindowTextSystem,
};
use gud_diff::{Side, BAR_HEIGHT};
use gud_highlight::{colour, Style as Look};

use super::bars::{self, Glyph};
use super::colours::{is_comment, Bracket, Token};
use super::columns::{self, Corner};
use super::line::{self, Drawn, Odd, Pieces};
use super::motion;
use super::pane::{Pane, Selection, Shown};
use super::sheet::{Arranged, Content, Kind, Mark, Place, Sheet, NONE, ROW};
use super::words::{about, say, Word};
use crate::theme::{tokens, Tokens};
use crate::ui::SCROLLBAR;

const TEXT: Pixels = px(12.);
/// Lines without wrapping are drawn in windows of so many columns, once they
/// are longer than one.
const WINDOW: u32 = 512;
/// Only so much of a line that is not plain is looked at to find its window.
const FARTHEST: usize = 1_000_000;

/// The width of the numbers and signs in front of the text, as Monaco has them.
const FEWEST_DIGITS: u32 = 5;
const SIGN: f32 = 10.;
const GLYPHS: f32 = 16.;
const FOLDING: f32 = 26.;
/// What the web interface gives them in hunks and blame.
const HUNK_NUMBER: f32 = 52.;
pub const GUTTER: f32 = 270.;

// The colours of Monaco's dark theme.
const NUMBER: u32 = 0x858585;
const NUMBER_ACTIVE: u32 = 0xc6c6c6;
const CODE: u32 = 0xd4d4d4;
const ADDED: u32 = 0x9bb95533;
const REMOVED: u32 = 0xff000033;
const ADDED_PART: u32 = 0x9ccc2c33;
const REMOVED_PART: u32 = 0xff000033;
const SHOWN_AGAIN: u32 = 0x74747429;
/// The same colours in the strip over the scrollbar, where Monaco has them
/// twice as strong.
pub const ADDED_FAR: u32 = 0x9bb95566;
pub const REMOVED_FAR: u32 = 0xff000066;
const STRIPES: u32 = 0xcccccc33;
const SELECTED: u32 = 0x264f78ff;
const SELECTED_INACTIVE: u32 = 0x3a3d41ff;
const SAME_TEXT: u32 = 0xadd6ff26;
const SAME_WORD: u32 = 0x575757b8;
pub const MATCH: u32 = 0xea5c0055;
pub const CURRENT_MATCH: u32 = 0x515c6aff;
const CURRENT_LINE: u32 = 0x282828ff;
pub const CARET: u32 = 0xaeafad;
const GUIDE: u32 = 0x404040ff;
const GUIDE_OF_CARET: u32 = 0x707070ff;
const FOLD: u32 = 0xc5c5c5;
const FOLDED: u32 = 0x264f784d;
const PAIR: u32 = 0x0064001a;
const PAIR_FRAME: u32 = 0x888888;
const HIDDEN_CHARACTER: u32 = 0xc80000ff;
const MISLEADING: u32 = 0xcca700;
const BRACKETS: [u32; 3] = [0xffd700, 0xda70d6, 0x179fff];
const BRACKET_ALONE: u32 = 0xff1212cc;

/// One text with its numbers: all of it, or one of two sides.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub side: Option<Side>,
    /// From the left of the view.
    pub left: f32,
    pub width: f32,
    /// Where things are within it: the right ends of the old and the new
    /// numbers, the sign, and the text.
    numbers: [Option<f32>; 2],
    sign: Option<f32>,
    pub text: f32,
    /// The numbers stay when the text is scrolled sideways.
    is_fixed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lanes {
    all: Vec<Lane>,
    /// The width of a character.
    pub advance: f32,
    view: Size<Pixels>,
}

impl Lane {
    /// Where the sign of a changed line is.
    pub fn sign_at(&self) -> Option<f32> {
        self.sign
    }
}

impl Lanes {
    pub fn new(rows: &Arranged, view: Size<Pixels>, ratio: f32, split: bool, window: &Window) -> Self {
        let system = window.text_system();
        let font = system.resolve_font(&gpui::font("Consolas"));
        let advance = system.advance(font, TEXT, '0').map_or(6.6, |advance| f32::from(advance.width));
        let sheet = &rows.sheet;
        let width = f32::from(view.width);
        let most = sheet.old.len().max(sheet.new.len());
        let digits = most.checked_ilog10().unwrap_or(0) + 1;
        let number = digits.max(FEWEST_DIGITS) as f32 * advance;
        let whole = |numbers, sign, text, is_fixed| Lane {
            side: None,
            left: 0.,
            width,
            numbers,
            sign,
            text,
            is_fixed,
        };
        let all = match &sheet.kind {
            Kind::Hunks(_) => {
                let numbers = [Some(HUNK_NUMBER - 8.), Some(2. * HUNK_NUMBER - 8.)];
                vec![whole(numbers, None, 2. * HUNK_NUMBER, false)]
            }
            Kind::Blame(_) => {
                let text = GUTTER + HUNK_NUMBER;
                vec![whole([None, Some(text - 10.)], None, text, false)]
            }
            Kind::Message => vec![whole([None, None], None, 16., false)],
            Kind::File => vec![whole([None, Some(number)], None, number + FOLDING, true)],
            Kind::Diff if !split => {
                let both = 2. * number;
                vec![whole([Some(number), Some(both)], Some(both), both + SIGN, true)]
            }
            Kind::Diff => {
                let half = (width * ratio).floor();
                let old = Lane {
                    side: Some(Side::Old),
                    left: 0.,
                    width: half,
                    numbers: [Some(GLYPHS + number), None],
                    sign: Some(GLYPHS + number),
                    text: GLYPHS + number + SIGN,
                    is_fixed: true,
                };
                let new = Lane {
                    side: Some(Side::New),
                    left: half,
                    width: width - half,
                    numbers: [None, Some(number)],
                    sign: Some(number),
                    text: number + SIGN,
                    is_fixed: true,
                };
                vec![old, new]
            }
        };
        Self { all, advance, view }
    }

    pub fn all(&self) -> &[Lane] {
        &self.all
    }

    pub fn is_split(&self) -> bool {
        self.all.len() > 1
    }

    pub fn of(&self, side: Option<Side>) -> Option<&Lane> {
        self.all.iter().find(|lane| lane.side == side).or(self.all.first())
    }

    /// How many columns fit in the text of the old and the new file.
    pub fn room(&self) -> [u32; 2] {
        // Room for the scrollbar and the caret, as in Monaco.
        let columns = |lane: &Lane| ((lane.width - lane.text - 16.) / self.advance).floor().max(8.) as u32;
        match self.all.as_slice() {
            [one] => [columns(one); 2],
            [old, new] => [columns(old), columns(new)],
            _ => [u32::MAX; 2],
        }
    }

    pub fn content_width(&self, rows: &Arranged) -> f64 {
        let view = f64::from(self.view.width);
        let Some(lane) = self.all.first() else { return view };
        let after = match rows.sheet.kind {
            Kind::Diff | Kind::Message => return view,
            Kind::File => 30.,
            Kind::Hunks(_) => 12.,
            Kind::Blame(_) => 14.,
        };
        // Beside the scrollbar, not below it.
        let bar = if rows.height() > f64::from(self.view.height) { f64::from(SCROLLBAR) } else { 0. };
        let text = f64::from(rows.sheet.widest) * f64::from(self.advance);
        (f64::from(lane.text) + text + after + bar).max(view)
    }
}

// ---- from places to pixels and back ----

fn is_head(sheet: &Sheet, flat: u32) -> bool {
    matches!(&sheet.kind, Kind::Hunks(hunks) if hunks.heads.binary_search(&flat).is_ok())
}

/// Where the text of a row begins in its lane: heads of hunks have no numbers.
fn text_of(sheet: &Sheet, lane: &Lane, flat: u32) -> f32 {
    if is_head(sheet, flat) {
        8.
    } else {
        lane.text
    }
}

/// The column that a line begins at, for its tabs: the sign before a line of a
/// hunk is not part of the code.
pub fn first_column(sheet: &Sheet, line: u32) -> u32 {
    match &sheet.kind {
        Kind::Hunks(hunks) if hunks.numbers.get(line as usize) != Some(&(NONE, NONE)) => sheet.tab - 1,
        _ => 0,
    }
}

fn plain_run(length: usize, colour: Hsla) -> TextRun {
    TextRun {
        len: length,
        font: gpui::font("Consolas"),
        color: colour,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// A piece of a line that is drawn at once.
struct Piece {
    /// Its bytes in the line.
    range: Range<usize>,
    /// How far it is moved in, in columns.
    indent: u32,
    drawn: Drawn,
    /// The column of the line that it begins with, for tabs.
    column: u32,
}

/// `from` is the first column that is seen, for lines too long to draw whole.
fn piece(sheet: &Sheet, side: Side, number: u32, pieces: &Pieces, row: u32, from: u32) -> Piece {
    let text = sheet.text(side).line(number);
    let start = first_column(sheet, number);
    if !matches!(pieces, Pieces::Whole(_)) || text.len() <= WINDOW as usize * 4 {
        let range = pieces.range(text, row);
        // Counting is only worth it where a tab can follow.
        let column = if row == 0 || text.len() >= line::LONG {
            start
        } else {
            line::columns_in(text, 0..range.start, sheet.tab)
        };
        let drawn = Drawn::new(text, range.clone(), column, sheet.tab);
        return Piece { range, indent: pieces.indent(row), drawn, column };
    }
    // Two windows cover whatever is seen, however it is scrolled.
    let first = from / WINDOW * WINDOW;
    let (begin, column) = line::byte_at(text, 0, first, start, sheet.tab, FARTHEST);
    let range = begin..line::byte_at(text, begin, 4 * WINDOW, 0, sheet.tab, FARTHEST).0;
    let drawn = Drawn::new(text, range.clone(), column, sheet.tab);
    Piece { range, indent: column - start, drawn, column }
}

fn shape(piece: &Piece, window: &Window) -> ShapedLine {
    let text: SharedString = piece.drawn.text.clone().into();
    let run = [plain_run(text.len(), Hsla::default())];
    window.text_system().shape_line(text, TEXT, &run, None)
}

/// The side of a letter that is nearest. For all of the last one GPUI says the
/// end, also for its left half.
fn nearest(shaped: &ShapedLine, x: Pixels) -> usize {
    let index = shaped.closest_index_for_x(x);
    let last = shaped.index_for_x(x).filter(|&last| last < index && index == shaped.len());
    let is_left = |last: &usize| x - shaped.x_for_index(*last) < shaped.width() - x;
    last.filter(is_left).unwrap_or(index)
}

/// The rows of the line at a place of the list.
pub fn pieces_at(rows: &Arranged, flat: u32, side: Option<Side>) -> Option<(Side, u32, Pieces)> {
    let (side, number) = rows.sheet.line(flat, side)?;
    let room = if rows.sheet.wraps() { rows.room(side) } else { u32::MAX };
    let text = rows.sheet.text(side).line(number);
    let columns = rows.sheet.columns(side, number);
    Some((side, number, Pieces::new(text, columns, room, rows.sheet.tab)))
}

/// Where a place is: from the top of all rows and from the start of the text.
pub struct Spot {
    pub x: f32,
    pub y: f64,
    pub height: f32,
}

pub fn spot(
    lanes: &Lanes,
    rows: &Arranged,
    place: Place,
    side: Option<Side>,
    window: &Window,
) -> Option<Spot> {
    let row = rows.row_of(place.flat);
    let (of, number, pieces) = pieces_at(rows, place.flat, side)?;
    let n = pieces.find(place.byte as usize);
    let (before, height) = rows.lines_of(row);
    // The window of a very long line begins shortly before the place.
    let text = rows.sheet.text(of).line(number);
    let from = match pieces {
        Pieces::Whole(length) if length > WINDOW as usize * 4 => {
            let before = 0..line::floor(text, place.byte as usize);
            line::columns_in(text, before, rows.sheet.tab).saturating_sub(WINDOW)
        }
        _ => 0,
    };
    let piece = piece(&rows.sheet, of, number, &pieces, n, from);
    let at = piece.drawn.to_drawn((place.byte as usize).saturating_sub(piece.range.start));
    let x = piece.indent as f32 * lanes.advance + f32::from(shape(&piece, window).x_for_index(at));
    Some(Spot { x, y: rows.top(row) + f64::from(before) + f64::from(n as f32 * height), height })
}

/// What is under the mouse.
/// What of the text is something by itself.
#[derive(Default)]
pub struct Seen {
    pub links: Vec<Link>,
    /// Characters that are not what they look like.
    pub odd: Vec<(Bounds<Pixels>, Odd)>,
}

/// So many of them say what they are. A picture with more is in a language that
/// has them.
const MOST_ODD: usize = 200;

pub struct Hit {
    pub place: Place,
    pub side: Option<Side>,
    pub is_number: bool,
    /// The block that a click here folds, and whether it is folded.
    pub fold: Option<(u32, bool)>,
    /// The same place for a column, which can be beside the text.
    pub corner: Corner,
}

impl Hit {
    /// Not in a line, but where the next one is.
    fn near(place: Place, side: Option<Side>, column: u32) -> Self {
        let corner = Corner { flat: place.flat, row: 0, column };
        Self { place, side, is_number: false, fold: None, corner }
    }
}

/// `side` keeps to one of the texts, for selecting. In a gap, a bar and beyond
/// the ends it is the nearest place there is.
pub fn place_at(
    pane: &Pane,
    shown: &Shown,
    at: Point<Pixels>,
    side: Option<Option<Side>>,
    window: &Window,
) -> Option<Hit> {
    let (view, lanes, rows) = (pane.scroll.view(), pane.lanes(), &shown.rows);
    let inside = at - view.origin;
    let lane = match side {
        Some(side) => lanes.of(side)?,
        None => lanes.all.iter().rev().find(|lane| f32::from(inside.x) >= lane.left).or(lanes.all.first())?,
    };
    let side = lane.side;
    let first = f64::from(pane.offset(0));
    let y = f64::from(inside.y) - first;
    let columns = |text: f32, slide: f32| {
        ((f32::from(inside.x) - lane.left - text + slide) / lanes.advance).round().max(0.) as u32
    };
    let slide = pane.scroll.at().0 as f32;
    let column = columns(lane.text, slide);
    if y < 0. {
        return Some(Hit::near(rows.sheet.first(side), side, column));
    }
    if y >= rows.height() {
        return Some(Hit::near(rows.sheet.last(side), side, column));
    }
    let row = rows.at(y);
    let end_above = |flat: u32| {
        let flat = rows.sheet.beside(flat, side, false)?;
        Some(Place { flat, byte: rows.sheet.at(flat, side).len() as u32 })
    };
    let flat = match rows.get(row) {
        Content::Line(old, new) => {
            let own = if side == Some(Side::Old) { old } else { new };
            match own {
                Some(flat) => flat,
                None => {
                    let place = end_above(old.or(new)?).unwrap_or(rows.sheet.first(side));
                    return Some(Hit::near(place, side, column));
                }
            }
        }
        Content::Bar(region) => {
            let region = rows.reveal.regions().get(region as usize)?;
            let first = rows.sheet.flat_of(Side::New, region.hidden_new().start)?;
            let place = end_above(first).unwrap_or(Place { flat: first, byte: 0 });
            return Some(Hit::near(place, side, column));
        }
    };
    let (of, number, pieces) = pieces_at(rows, flat, side)?;
    let (before, height) = rows.lines_of(row);
    let down = (y - rows.top(row)) as f32 - before;
    let n = ((down / height).max(0.) as u32).min(pieces.len() - 1);
    let text = text_of(&rows.sheet, lane, flat);
    // The heads of hunks stay where they are.
    let slide = if is_head(&rows.sheet, flat) { 0. } else { slide };
    let x = f32::from(inside.x) - lane.left - text + slide;
    let from = (slide / lanes.advance) as u32;
    let piece = piece(&rows.sheet, of, number, &pieces, n, from);
    let shaped = shape(&piece, window);
    let drawn = nearest(&shaped, px(x - piece.indent as f32 * lanes.advance));
    let mut byte = (piece.range.start + piece.drawn.to_source(drawn)).min(piece.range.end);
    if n + 1 < pieces.len() && byte == piece.range.end {
        // That place is at the start of the next row.
        byte = line::floor(rows.sheet.text(of).line(number), byte.saturating_sub(1)).max(piece.range.start);
    }
    let is_number = f32::from(inside.x) - lane.left < text - if lane.sign.is_some() { SIGN } else { 0. };
    let is_beside = is_number && f32::from(inside.x) - lane.left >= text - FOLDING;
    let fold = rows.fold_at(flat).filter(|_| is_beside);
    let corner = Corner { flat, row: n, column: columns(text, slide) };
    Some(Hit { place: Place { flat, byte: byte as u32 }, side, is_number, fold, corner })
}

/// The place so many rows down or up, as far to the right as `goal`.
pub fn rows_away(
    lanes: &Lanes,
    rows: &Arranged,
    from: Selection,
    away: i32,
    goal: f32,
    window: &Window,
) -> Place {
    let (side, start) = (from.side, from.head);
    let Some((_, _, mut pieces)) = pieces_at(rows, start.flat, side) else { return start };
    let (mut flat, mut n) = (start.flat, pieces.find(start.byte as usize));
    let mut row = rows.row_of(flat);
    for _ in 0..away.unsigned_abs() {
        if away > 0 && n + 1 < pieces.len() {
            n += 1;
            continue;
        }
        if away < 0 && n > 0 {
            n -= 1;
            continue;
        }
        // The next row that has a line on this side; bars are passed over.
        let next = |row: usize| match rows.get(row) {
            Content::Line(old, new) => {
                if side == Some(Side::Old) { old } else { new }.map(|flat| (row, flat))
            }
            Content::Bar(_) => None,
        };
        let found =
            if away > 0 { (row + 1..rows.len()).find_map(next) } else { (0..row).rev().find_map(next) };
        let Some((at, there)) = found else {
            // Beyond the ends it goes to the end of the line.
            return end_of_row(lanes, rows, Selection { head: Place { flat, ..start }, ..from }, away > 0);
        };
        (row, flat) = (at, there);
        let Some((_, _, all)) = pieces_at(rows, flat, side) else { return start };
        pieces = all;
        n = if away > 0 { 0 } else { pieces.len() - 1 };
    }
    let Some((of, number, pieces)) = pieces_at(rows, flat, side) else { return start };
    let piece = piece(&rows.sheet, of, number, &pieces, n, (goal / lanes.advance) as u32);
    let x = px(goal - piece.indent as f32 * lanes.advance);
    let drawn = nearest(&shape(&piece, window), x);
    let mut byte = (piece.range.start + piece.drawn.to_source(drawn)).min(piece.range.end);
    if n + 1 < pieces.len() && byte == piece.range.end {
        byte = line::floor(rows.sheet.text(of).line(number), byte.saturating_sub(1)).max(piece.range.start);
    }
    Place { flat, byte: byte as u32 }
}

/// Where Home and End go: to the first character that is no blank, and then to
/// the start; to the end of this row, and then to that of the line.
pub fn end_of_row(_: &Lanes, rows: &Arranged, from: Selection, is_end: bool) -> Place {
    let Place { flat, byte } = from.head;
    let Some((side, number, pieces)) = pieces_at(rows, flat, from.side) else { return from.head };
    let text = rows.sheet.text(side).line(number);
    let n = pieces.find(byte as usize);
    let range = pieces.range(text, n);
    let to = if is_end {
        let last = if n + 1 < pieces.len() { line::floor(text, range.end - 1) } else { range.end };
        if byte as usize == last {
            text.len()
        } else {
            last
        }
    } else {
        let part = text.get(range.clone()).unwrap_or("");
        let blanks = part.len() - part.trim_start_matches([' ', '\t']).len();
        let first = range.start + if n == 0 && blanks < part.len() { blanks } else { 0 };
        if byte as usize == first {
            range.start
        } else {
            first
        }
    };
    Place { flat, byte: to as u32 }
}

// ---- drawing ----

/// What is drawn within one frame that clips it.
struct Layer {
    clip: Bounds<Pixels>,
    glyphs: Vec<(Bounds<Pixels>, Glyph)>,
    under: Vec<(Bounds<Pixels>, Background)>,
    texts: Vec<(Point<Pixels>, Pixels, ShapedLine)>,
    over: Vec<(Bounds<Pixels>, Hsla)>,
}

impl Layer {
    fn new(clip: Bounds<Pixels>) -> Self {
        Self { clip, glyphs: Vec::new(), under: Vec::new(), texts: Vec::new(), over: Vec::new() }
    }

    /// One pixel wide, within the bounds.
    fn frame(&mut self, Bounds { origin, size: all }: Bounds<Pixels>, colour: u32) {
        let (dot, far) = (px(1.), origin + point(all.width, all.height));
        for (at, size) in [
            (origin, size(all.width, dot)),
            (point(origin.x, far.y - dot), size(all.width, dot)),
            (origin, size(dot, all.height)),
            (point(far.x - dot, origin.y), size(dot, all.height)),
        ] {
            self.over.push((Bounds::new(at, size), rgb(colour).into()));
        }
    }

    fn paint(self, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(ContentMask { bounds: self.clip }), |window| {
            for (bounds, colour) in self.under {
                window.paint_quad(fill(bounds, colour));
            }
            for (at, height, line) in self.texts {
                // A font that cannot be drawn leaves its place empty.
                let _ = line.paint(at, height, TextAlign::Left, None, window, cx);
            }
            for (bounds, glyph) in self.glyphs {
                glyph.paint(bounds, rgb(FOLD), window, cx);
            }
            for (bounds, colour) in self.over {
                window.paint_quad(fill(bounds, colour));
            }
        });
    }
}

pub struct Prepared {
    hitbox: Hitbox,
    layers: Vec<Layer>,
    children: Vec<(Bounds<Pixels>, AnyElement)>,
    /// The lines that stay at the top, above all others, and what makes them
    /// something to press.
    stuck: Vec<Layer>,
    above: Vec<(Bounds<Pixels>, AnyElement)>,
    /// What is read aloud, a line each.
    spoken: Vec<Spoken>,
}

struct Spoken {
    flat: u32,
    text: String,
    /// Whether its block is open, if it begins one.
    is_open: Option<bool>,
}

pub struct Surface {
    pane: Entity<Pane>,
}

impl Surface {
    pub fn new(pane: Entity<Pane>) -> Self {
        Self { pane }
    }
}

fn hsla(colour: u32) -> Hsla {
    rgba(colour).into()
}

/// The runs of a piece, with the colours of its tokens.
fn runs(piece: &Piece, tokens: &[Token], plain: Hsla, links: &[Range<usize>]) -> Vec<TextRun> {
    let length = piece.drawn.text.len();
    // Only the last token before the piece still counts for it.
    let first = tokens.partition_point(|token| (token.start as usize) <= piece.range.start).saturating_sub(1);
    let tokens = tokens.get(first..).unwrap_or(&[]);
    let mut runs: Vec<TextRun> = Vec::with_capacity(tokens.len().min(256) + 1);
    let mut at = 0;
    let mut push = |to: usize, token: Option<&Token>, at: &mut usize| {
        if to <= *at {
            return;
        }
        let look = token.map_or(Look::PLAIN, |token| token.style);
        let colour = match token.map(|token| token.bracket) {
            None => plain,
            Some(Bracket::Level(level)) => rgb(BRACKETS.get(level as usize).copied().unwrap_or(CODE)).into(),
            Some(Bracket::Alone) => hsla(BRACKET_ALONE),
            Some(Bracket::None) => {
                let colour = colour(look);
                rgb(u32::from_be_bytes([0, colour.red, colour.green, colour.blue])).into()
            }
        };
        let mut run = plain_run(to - *at, colour);
        if look.bold() {
            run.font.weight = FontWeight::BOLD;
        }
        if look.italic() {
            run.font.style = FontStyle::Italic;
        }
        runs.push(run);
        *at = to;
    };
    let mut before = None;
    for token in tokens {
        let start = (token.start as usize).saturating_sub(piece.range.start);
        if token.start as usize >= piece.range.end {
            break;
        }
        push(piece.drawn.to_drawn(start), before, &mut at);
        before = Some(token);
    }
    push(length, before, &mut at);
    for link in links {
        change(&mut runs, link, |run| {
            run.underline = Some(UnderlineStyle { thickness: px(1.), color: Some(run.color), wavy: false });
        });
    }
    for &(from, to) in &piece.drawn.hidden {
        // Whatever the code around it looks like, this can be read on red.
        change(&mut runs, &(from as usize..to as usize), |run| run.color = gpui::white());
    }
    runs
}

/// Changes how a part of the text looks.
fn change(runs: &mut Vec<TextRun>, part: &Range<usize>, look: impl Fn(&mut TextRun)) {
    let mut at = 0;
    let old = std::mem::take(runs);
    for run in old {
        let end = at + run.len;
        for (from, to, is_in) in [
            (at, end.min(part.start), false),
            (at.max(part.start), end.min(part.end), true),
            (at.max(part.end), end, false),
        ] {
            if from < to {
                let mut piece = TextRun { len: to - from, ..run.clone() };
                if is_in {
                    look(&mut piece);
                }
                runs.push(piece);
            }
        }
        at = end;
    }
}

/// The web addresses in a text, in bytes.
pub fn links(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text.get(from..).and_then(|rest| rest.find("http")) {
        let start = from + at;
        let rest = text.get(start..).unwrap_or("");
        if !(rest.starts_with("http://") || rest.starts_with("https://")) {
            from = start + 4;
            continue;
        }
        let end = rest.find(|char: char| char.is_whitespace() || "\"'`<>{}|\\^[]".contains(char));
        let link = rest.get(..end.unwrap_or(rest.len())).unwrap_or("");
        let mut link = link.trim_end_matches(['.', ',', ';', ':', '!', '?', '*']);
        // A bracket at the end belongs to it only if it was opened in it.
        while link.ends_with(')') && link.matches(')').count() > link.matches('(').count() {
            link = link.get(..link.len() - 1).unwrap_or("");
        }
        if link.len() > "https://".len() {
            found.push(start..start + link.len());
        }
        from = start + link.len().max(4);
    }
    found
}

/// Around a part of a very long line so much is looked at for its links.
const LONGEST_LINK: usize = 2000;

/// The web addresses that a part of a line has something of. They are found in
/// the whole line, because one can go on in the next row.
pub fn links_in(line: &str, part: &Range<usize>) -> Vec<Range<usize>> {
    let from = if line.len() < line::LONG { 0 } else { part.start.saturating_sub(LONGEST_LINK) };
    let to = if line.len() < line::LONG { line.len() } else { part.end + LONGEST_LINK };
    let (from, to) = (line::floor(line, from), line::floor(line, to));
    let found = links(line.get(from..to).unwrap_or("")).into_iter();
    let found = found.map(|link| link.start + from..link.end + from);
    // One that is cut off there would lead somewhere else.
    let is_whole = |link: &Range<usize>| link.end < to || to == line.len();
    found.filter(|link| is_whole(link) && link.start < part.end && link.end > part.start).collect()
}

/// A web address that is seen, or the part of it that is in one row.
pub struct Link {
    pub id: u64,
    pub bounds: Bounds<Pixels>,
    pub url: SharedString,
}

/// One line in one lane.
struct Line<'a> {
    flat: u32,
    side: Side,
    number: u32,
    line: &'a str,
    is_head: bool,
    is_changed: bool,
    /// What is selected on its side, wherever that is.
    selection: Option<Selection>,
    /// The lane, and where the text begins, which can be scrolled out of it.
    left: Pixels,
    right: Pixels,
    start: Pixels,
    height: f32,
}

/// One row of a line, ready to be drawn.
struct Part {
    piece: Piece,
    shaped: ShapedLine,
    origin: Point<Pixels>,
    height: f32,
    /// Which one of the line, and whether it is the last.
    row: u32,
    is_last: bool,
}

impl Part {
    fn band(&self, from: Pixels, to: Pixels) -> Bounds<Pixels> {
        Bounds::new(point(from, self.origin.y), size((to - from).max(px(0.)), px(self.height)))
    }

    /// Between two bytes of what is drawn.
    fn between(&self, from: usize, to: usize) -> Bounds<Pixels> {
        let x = |byte| self.origin.x + self.shaped.x_for_index(byte);
        self.band(x(from), x(to))
    }

    /// Where a byte of the line is.
    fn x(&self, byte: usize) -> Pixels {
        let range = &self.piece.range;
        let inside = byte.clamp(range.start, range.end) - range.start;
        self.origin.x + self.shaped.x_for_index(self.piece.drawn.to_drawn(inside))
    }

    /// What of a stretch of the line is in this row, up to `edge` when it goes on.
    fn stretch(&self, from: usize, to: Option<usize>, edge: Pixels) -> Option<Bounds<Pixels>> {
        let range = &self.piece.range;
        let to = to.unwrap_or(usize::MAX);
        if from > range.end || (from == range.end && !self.is_last) || to < range.start {
            return None;
        }
        Some(self.band(self.x(from), if to > range.end { edge } else { self.x(to) }))
    }
}

/// Everything that is the same for all rows of one picture.
struct Brush<'a> {
    scale: f32,
    system: &'a WindowTextSystem,
    pane: &'a Pane,
    shown: &'a Shown,
    view: Bounds<Pixels>,
    tokens: &'a Tokens,
    is_focused: bool,
    /// The first column that is seen of lines that are scrolled sideways.
    from: u32,
    slide: Pixels,
    /// What else is marked because it is the same as what is selected.
    same: Option<(String, bool)>,
    /// The words for an added and a removed line.
    words: [SharedString; 2],
}

impl Brush<'_> {
    fn number(&self, layer: &mut Layer, number: u32, end: Point<Pixels>, height: f32, colour: Hsla) {
        let text: SharedString = number.to_string().into();
        let run = [plain_run(text.len(), colour)];
        let line = self.system.shape_line(text, TEXT, &run, None);
        layer.texts.push((point(end.x - line.width(), end.y), px(height), line));
    }

    /// One line in one lane. Gives back what is read aloud.
    fn line(
        &self,
        lane: &Lane,
        front: &mut Layer,
        text: &mut Layer,
        flat: u32,
        row: usize,
        seen: &mut Seen,
    ) -> Option<(String, Option<Odd>)> {
        let (sheet, advance) = (&self.shown.rows.sheet, self.pane.lanes().advance);
        let (side, number, pieces) = pieces_at(&self.shown.rows, flat, lane.side)?;
        let (before, height) = self.shown.rows.lines_of(row);
        let line = sheet.text(side).line(number);
        let is_head = is_head(sheet, flat);
        let top = self.view.origin.y + px(self.pane.offset(row) + before);
        let left = self.view.origin.x + px(lane.left);
        let start = left + px(text_of(sheet, lane, flat)) - if is_head { px(0.) } else { self.slide };
        let mark = sheet.mark(side, number);
        let selection = self.pane.selection().filter(|selection| selection.side == lane.side);
        let one = Line {
            flat,
            side,
            number,
            line,
            is_head,
            selection,
            left,
            start,
            right: left + px(lane.width),
            height,
            is_changed: mark.is_some(),
        };

        let numbers = self.front(lane, &one, front, top, number);
        let fold = self.shown.rows.fold_at(flat);
        if let Some((_, is_folded)) = fold.filter(|fold| fold.1 || self.pane.is_beside) {
            // In the middle of the room for it.
            let at = point(left + px(lane.text - FOLDING + 8.), top);
            let glyph = if is_folded { Glyph::Folded } else { Glyph::Open };
            front.glyphs.push((Bounds::new(at, size(px(16.), px(height))), glyph));
            if is_folded {
                let whole = Bounds::new(point(left, top), size(px(lane.width), px(height)));
                text.under.push((whole, hsla(FOLDED).into()));
            }
        }
        let row_at = |y: Pixels| (f32::from(y - top) / height).max(0.);
        let first = row_at(self.view.top()).floor() as u32;
        let last = row_at(self.view.bottom()).ceil() as u32;
        let colours = if side == Side::Old { &self.shown.old } else { &self.shown.new };
        let colours = colours.line(number);
        let mut odd = None;
        for n in first..last.min(pieces.len()) {
            self.sign(lane, &one, front, top + px(n as f32 * height));
            let piece = piece(sheet, side, number, &pieces, n, self.from);
            let links = if self.pane.has_caret() { links_in(line, &piece.range) } else { Vec::new() };
            let inside = |byte: usize| {
                piece.drawn.to_drawn(byte.clamp(piece.range.start, piece.range.end) - piece.range.start)
            };
            let parts: Vec<_> = links.iter().map(|link| inside(link.start)..inside(link.end)).collect();
            let is_code = matches!(sheet.kind, Kind::Diff | Kind::File);
            let plain = match sheet.kind {
                Kind::Message => self.tokens.fg_dim,
                _ if is_code => rgb(CODE).into(),
                _ => self.tokens.fg,
            };
            let mut runs = runs(&piece, colours, plain, &parts);
            if let (Kind::Hunks(_), 0, false) = (&sheet.kind, piece.range.start, is_head) {
                match line.as_bytes().first() {
                    Some(b'+') => lead(&mut runs, self.tokens.green),
                    Some(b'-') => lead(&mut runs, self.tokens.red),
                    _ => {}
                }
            }
            let shaped = self.system.shape_line(piece.drawn.text.clone().into(), TEXT, &runs, None);
            let origin = point(start + px(piece.indent as f32 * advance), top + px(n as f32 * height));
            let is_last = n + 1 == pieces.len();
            let part = Part { piece, shaped, origin, height, row: n, is_last };

            self.back(&one, &part, mark.as_ref(), text);
            let written = line.get(part.piece.range.clone()).unwrap_or("");
            for (place, what) in part.piece.drawn.odd(written) {
                let bounds = part.between(place.start, place.end).intersect(&text.clip);
                if seen.odd.len() < MOST_ODD && !bounds.is_empty() {
                    seen.odd.push((bounds, what));
                }
                odd = odd.or(Some(what));
            }
            if matches!(sheet.kind, Kind::Blame(_)) && before > 0. {
                let line = Bounds::new(point(left, top - px(before)), size(px(lane.width), px(before)));
                text.under.push((line, self.tokens.border.into()));
            }
            let caret = selection.filter(|_| self.pane.has_caret()).map(|selection| selection.head);
            let caret = caret.filter(|head| head.flat == flat && pieces.find(head.byte as usize) == n);
            let is_current = match selection {
                Some(selection) => caret.is_some() && selection.is_empty(),
                None => n == 0 && self.is_first(lane, &one, number),
            };
            if is_current {
                for y in [origin.y, origin.y + px(height - 2.)] {
                    let bounds = Bounds::new(point(start, y), size(px(lane.width - lane.text), px(2.)));
                    text.under.push((bounds, hsla(CURRENT_LINE).into()));
                }
            }
            if n == 0 && self.pane.has_caret() {
                let of_caret = self.pane.around.guide(side, number);
                for level in 0..sheet.blocks(side).level(number) {
                    let x = start + px((level * sheet.indent()) as f32 * advance);
                    let bounds = Bounds::new(point(x, origin.y), size(px(1.), px(height)));
                    let colour = if of_caret == Some(level) { GUIDE_OF_CARET } else { GUIDE };
                    text.under.push((bounds, hsla(colour).into()));
                }
            }
            for (link, part_of) in links.into_iter().zip(parts) {
                let bounds = part.between(part_of.start, part_of.end).intersect(&text.clip);
                let url = line.get(link.clone()).unwrap_or("").to_owned().into();
                if !bounds.is_empty() {
                    // Within a line they differ by where they begin, and by the row.
                    let id = (u64::from(flat) << 32) + ((link.start as u64) << 12) + u64::from(n % 4096);
                    seen.links.push(Link { id, bounds, url });
                }
            }
            self.selected(lane, &one, &part, colours, text);
            text.texts.push((origin, px(height), part.shaped.clone()));
            if let Some(head) = caret.filter(|_| self.is_focused) {
                let at = point(part.x(head.byte as usize), origin.y);
                text.over.push((Bounds::new(at, size(px(2.), px(height))), rgb(CARET).into()));
            }
        }
        let [added, removed] = &self.words;
        let change =
            one.is_changed.then(|| if side == Side::Old { removed.as_ref() } else { added.as_ref() });
        Some((speak(numbers, change, line), odd))
    }

    /// A line that stays at the top, without anything that is marked in it.
    fn stuck(&self, lane: &Lane, front: &mut Layer, text: &mut Layer, line: u32, top: Pixels) {
        let rows = &self.shown.rows;
        let Some((side, number, pieces)) = pieces_at(rows, line, lane.side) else { return };
        let left = self.view.origin.x + px(lane.left);
        for layer in [&mut *front, &mut *text] {
            let whole = Bounds::new(point(layer.clip.left(), top), size(layer.clip.size.width, px(ROW)));
            layer.under.push((whole, self.tokens.bg.into()));
        }
        if let Some(at) = lane.numbers.into_iter().flatten().next_back() {
            self.number(front, number + 1, point(left + px(at), top), ROW, rgb(NUMBER).into());
        }
        let piece = piece(&rows.sheet, side, number, &pieces, 0, self.from);
        let runs = runs(&piece, self.shown.new.line(number), rgb(CODE).into(), &[]);
        let shaped = self.system.shape_line(piece.drawn.text.clone().into(), TEXT, &runs, None);
        let start = left + px(lane.text) - self.slide;
        let at = point(start + px(piece.indent as f32 * self.pane.lanes().advance), top);
        text.texts.push((at, px(ROW), shaped));
    }

    /// Whether this is where the caret is before anybody has put it elsewhere,
    /// which only shows once the keyboard is there.
    fn is_first(&self, lane: &Lane, one: &Line, number: u32) -> bool {
        number == 0 && one.side == lane.side.unwrap_or(Side::New) && self.pane.has_caret()
    }

    /// The numbers, which stand in the first row of a line.
    fn front(&self, lane: &Lane, one: &Line, front: &mut Layer, top: Pixels, number: u32) -> [u32; 2] {
        let sheet = &self.shown.rows.sheet;
        let numbers = match &sheet.kind {
            Kind::Hunks(hunks) => {
                let (old, new) = hunks.numbers.get(number as usize).copied().unwrap_or((NONE, NONE));
                [old, new]
            }
            Kind::Diff => {
                let both = sheet.flat(one.flat);
                [both.old, both.new].map(|n| if n == NONE { NONE } else { n + 1 })
            }
            Kind::Message => [NONE, NONE],
            Kind::File | Kind::Blame(_) => [NONE, number + 1],
        };
        let is_current = match one.selection {
            Some(selection) => selection.head.flat == one.flat,
            None => self.is_first(lane, one, number),
        };
        let colour = match self.pane.has_caret() {
            true if is_current => rgb(NUMBER_ACTIVE).into(),
            true => rgb(NUMBER).into(),
            false => self.tokens.fg_faint,
        };
        let left = if lane.is_fixed { one.left } else { one.left - self.slide };
        for (number, at) in numbers.into_iter().zip(lane.numbers) {
            if let Some(at) = at.filter(|_| number != NONE) {
                self.number(front, number, point(left + px(at), top), one.height, colour);
            }
        }
        numbers
    }

    /// The sign of a changed line, in each of its rows as Monaco has it: lines
    /// of one dot, as its icons are.
    fn sign(&self, lane: &Lane, one: &Line, front: &mut Layer, top: Pixels) {
        let Some(at) = lane.sign.filter(|_| one.is_changed) else { return };
        let dot = 1. / self.scale;
        let middle = top + px(((one.height / 2. - 1.) * self.scale).round() * dot);
        let long = (9. * self.scale / 2.).floor() * 2. * dot + dot;
        let (start, half) = (one.left + px(at + 1.), (long - dot) / 2.);
        let colour = Hsla::from(rgb(CODE)).opacity(0.7);
        let mut add = |x: Pixels, y: Pixels, width: f32, height: f32| {
            front.over.push((Bounds::new(point(x, y), size(px(width), px(height))), colour));
        };
        add(start, middle, long, dot);
        if one.side == Side::New {
            add(start + px(half), middle - px(half), dot, half);
            add(start + px(half), middle + px(dot), dot, half);
        }
    }

    /// What is behind the text because of the change it belongs to.
    fn back(&self, one: &Line, part: &Part, mark: Option<&Mark>, text: &mut Layer) {
        let sheet = &self.shown.rows.sheet;
        let whole = part.band(one.start.max(one.left), one.right);
        if let Some(mark) = mark {
            let is_removed = one.side == Side::Old;
            let (back, front) = if is_removed { (REMOVED, REMOVED_PART) } else { (ADDED, ADDED_PART) };
            // Between the lines of the new file the old ones are only text.
            let end = part.origin.x + part.shaped.width();
            let edge = if is_removed && !self.pane.lanes().is_split() { end } else { one.right };
            text.under.push((whole, hsla(back).into()));
            if mark.whole {
                text.under.push((part.band(one.start.max(one.left), edge), hsla(front).into()));
            }
            for &(from, to) in &mark.parts {
                let Some(mut bounds) = part.stretch(from, to, edge) else { continue };
                if to == Some(from) {
                    bounds.size.width = px(3.);
                }
                text.under.push((bounds, hsla(front).into()));
            }
        } else if one.is_head {
            text.under.push((part.band(one.left, one.right), self.tokens.wash_hunk.into()));
        } else if let Kind::Hunks(_) = sheet.kind {
            let wash = match one.line.as_bytes().first() {
                Some(b'+') => self.tokens.wash_diff_add,
                Some(b'-') => self.tokens.wash_diff_del,
                _ => return,
            };
            text.under.push((part.band(one.left, one.right), wash.into()));
        } else if sheet
            .line(one.flat, Some(one.side))
            .is_some_and(|(_, line)| self.is_shown_again(one.side, line))
        {
            text.under.push((whole, hsla(SHOWN_AGAIN).into()));
        }
    }

    /// Hidden characters, what is found, what is selected and what is the same.
    fn selected(&self, lane: &Lane, one: &Line, part: &Part, colours: &[Token], text: &mut Layer) {
        for (from, to) in &part.piece.drawn.hidden {
            let bounds = part.between(*from as usize, *to as usize);
            text.under.push((bounds, hsla(HIDDEN_CHARACTER).into()));
        }
        for &(from, to, source) in &part.piece.drawn.misleading {
            let byte = part.piece.range.start + source as usize;
            let after = colours.partition_point(|token| token.start as usize <= byte);
            let token = after.checked_sub(1).and_then(|token| colours.get(token));
            if !token.is_some_and(|token| is_comment(token.style)) {
                text.frame(part.between(from as usize, to as usize), MISLEADING);
            }
        }
        for byte in self.pane.around.in_line(one.side, one.number).filter(|_| self.is_focused) {
            let range = &part.piece.range;
            if range.contains(&(byte as usize)) {
                let inside = |byte: usize| part.piece.drawn.to_drawn(byte - range.start);
                let bounds = part.between(inside(byte as usize), inside(byte as usize + 1));
                text.under.push((bounds, hsla(PAIR).into()));
                text.frame(bounds, PAIR_FRAME);
            }
        }
        let selected = one.selection.map(|selection| selection.range());
        // They lie on the selection, which is often one of them.
        let mut words = Vec::new();
        if let Some((same, is_word)) = &self.same {
            let drawn = &part.piece.drawn;
            for (at, _) in drawn.text.match_indices(same.as_str()) {
                let end = at + same.len();
                let byte = (part.piece.range.start + drawn.to_source(at)) as u32;
                let from = Place { flat: one.flat, byte };
                let is_own = !is_word && selected.as_ref().is_some_and(|own| own.start == from);
                if (*is_word && motion::word_at(&drawn.text, at) != (at..end)) || is_own {
                    continue;
                }
                let marks = if *is_word { &mut words } else { &mut text.under };
                let colour = hsla(if *is_word { SAME_WORD } else { SAME_TEXT });
                marks.push((part.between(at, end), colour.into()));
            }
        }
        // The end of a line that is selected too is as wide as a character.
        let edge = part.origin.x + part.shaped.width() + px(self.pane.lanes().advance);
        let mut add = |range: &Range<Place>, colour: Hsla| {
            if range.is_empty() || !(range.start.flat..=range.end.flat).contains(&one.flat) {
                return;
            }
            let from = if range.start.flat == one.flat { range.start.byte as usize } else { 0 };
            let to = (range.end.flat == one.flat).then_some(range.end.byte as usize);
            if let Some(bounds) = part.stretch(from, to, edge) {
                text.under.push((bounds, colour.into()));
            }
        };
        for range in self.pane.finder.matches_in(one.flat, lane.side) {
            let is_chosen = selected.as_ref() == Some(&range);
            add(&range, hsla(if is_chosen { CURRENT_MATCH } else { MATCH }));
        }
        let is_found = self.pane.finder.is_open() && self.pane.finder.chosen(one.selection).is_some();
        if let Some(range) = selected.filter(|_| !is_found) {
            let colour = match (self.pane.has_caret(), self.is_focused) {
                (false, _) => self.tokens.accent_selection,
                (true, true) => hsla(SELECTED),
                (true, false) => hsla(SELECTED_INACTIVE),
            };
            add(&range, colour);
        }
        if let Some(columns) = self.pane.columns().filter(|_| one.selection.is_some()) {
            let Piece { range, indent, column, .. } = &part.piece;
            let (range, indent, column) = (range.clone(), *indent, *column);
            let row = columns::Row { flat: one.flat, row: part.row, line: one.line, range, indent, column };
            if let Some(range) = columns.range_in(&row, self.shown.rows.sheet.tab) {
                if let Some(mut bounds) = part.stretch(range.start, Some(range.end), edge) {
                    // Where nothing is in it, it can be seen that it goes on.
                    bounds.size.width = bounds.size.width.max(px(1.));
                    let colour = if self.is_focused { SELECTED } else { SELECTED_INACTIVE };
                    text.under.push((bounds, hsla(colour).into()));
                }
            }
        }
        text.under.extend(words);
    }

    /// Whether a line was hidden at first.
    fn is_shown_again(&self, side: Side, line: u32) -> bool {
        let regions = self.shown.rows.reveal.regions();
        let start = |region: &gud_diff::Region| if side == Side::Old { region.old } else { region.new };
        let after = regions.partition_point(|region| start(region) + region.len <= line);
        regions.get(after).is_some_and(|region| start(region) <= line)
    }
}

/// Gives the first character a colour of its own.
fn lead(runs: &mut Vec<TextRun>, colour: Hsla) {
    let Some(first) = runs.first_mut() else { return };
    if first.len == 1 {
        first.color = colour;
        return;
    }
    first.len -= 1;
    let sign = TextRun { len: 1, color: colour, font: gpui::font("Consolas"), ..first.clone() };
    runs.insert(0, sign);
}

/// A line for a screen reader.
fn speak(numbers: [u32; 2], change: Option<&str>, line: &str) -> String {
    let mut said = String::new();
    if let Some(number) = numbers.into_iter().rev().find(|&number| number != NONE) {
        said = format!("{number} ");
    }
    if let Some(change) = change {
        said.push_str(change);
        said.push_str(": ");
    }
    said.push_str(line.get(..line::floor(line, 1000)).unwrap_or(""));
    said
}

impl Element for Surface {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn id(&self) -> Option<ElementId> {
        Some("lines".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let whole = gpui::relative(1.).into();
        let style = Style { size: size(whole, whole), ..Style::default() };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        view: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepared {
        self.pane.update(cx, |pane, cx| pane.fit(view, window, cx));
        let hitbox = window.insert_hitbox(view, HitboxBehavior::Normal);
        let tokens = tokens(cx);
        let mut prepared = Prepared {
            hitbox,
            layers: Vec::new(),
            children: Vec::new(),
            stuck: Vec::new(),
            above: Vec::new(),
            spoken: Vec::new(),
        };
        let pane = self.pane.read(cx);
        let Some(shown) = &pane.shown else { return prepared };
        let (rows, lanes) = (&shown.rows, pane.lanes());
        let slide = pane.scroll.at().0;
        let is_focused =
            gpui::Focusable::focus_handle(pane, cx).is_focused(window) && window.is_window_active();
        let brush = Brush {
            scale: window.scale_factor(),
            system: window.text_system(),
            pane,
            shown,
            view,
            tokens: &tokens,
            is_focused,
            from: (slide / f64::from(lanes.advance)) as u32,
            slide: px(slide as f32),
            same: same(pane, is_focused),
            words: [say(Word::Added, cx), say(Word::Removed, cx)],
        };

        let mut layers: Vec<(Layer, Layer)> = lanes
            .all
            .iter()
            .map(|lane| {
                let left = view.origin.x + px(lane.left);
                let front = Bounds::new(point(left, view.top()), size(px(lane.width), view.size.height));
                let mut text = front;
                if lane.is_fixed {
                    // Half a pixel more, so that no letter loses its left edge.
                    text.origin.x += px(lane.text - 1.);
                    text.size.width -= px(lane.text - 1.);
                } else if matches!(rows.sheet.kind, Kind::Blame(_)) {
                    text.origin.x += px(GUTTER);
                    text.size.width -= px(GUTTER);
                }
                let numbers = if lane.is_fixed { front } else { text };
                (Layer::new(numbers), Layer::new(text))
            })
            .collect();
        let mut found = Seen::default();
        for row in pane.visible() {
            let y = view.top() + px(pane.offset(row));
            let bottom = view.top() + px(pane.offset(row + 1));
            let Content::Line(old, new) = rows.get(row) else { continue };
            for (lane, (front, text)) in lanes.all.iter().zip(&mut layers) {
                let own = if lane.side == Some(Side::Old) { old } else { new };
                let mut from = y;
                if let Some(flat) = own {
                    let said = brush.line(lane, front, text, flat, row, &mut found);
                    // What did not change is on both sides, and read once.
                    let said = said.filter(|_| lane.side != Some(Side::Old) || new != own);
                    let is_open = rows.fold_at(flat).map(|(_, is_folded)| !is_folded);
                    prepared.spoken.extend(said.map(|(mut text, odd)| {
                        if let Some(odd) = odd {
                            text = format!("{text}. {}", about(odd, cx));
                        }
                        Spoken { flat, text, is_open }
                    }));
                    if lane.side.is_none() {
                        continue;
                    }
                    let count = pieces_at(rows, flat, lane.side).map_or(1, |all| all.2.len());
                    from += px(count as f32 * ROW);
                }
                // The other side has more, or something of its own.
                if from < bottom {
                    let left = view.origin.x + px(lane.left + lane.text);
                    let gap = Bounds::new(point(left, from), size(px(lane.width - lane.text), bottom - from));
                    text.under.push((gap, pattern_slash(hsla(STRIPES), 1., 7.)));
                }
            }
        }
        if let [_, (front, _)] = layers.as_mut_slice() {
            let line = Bounds::new(front.clip.origin, size(px(1.), view.size.height));
            front.over.push((line, tokens.border));
        }
        let stuck = pane.stuck();
        if let ([(front, text)], [lane], Some((_, last))) = (&layers[..], lanes.all(), stuck.last()) {
            let height = px(last + ROW);
            let within =
                |clip: Bounds<Pixels>| Layer::new(Bounds::new(clip.origin, size(clip.size.width, height)));
            let (mut front, mut text) = (within(front.clip), within(text.clip));
            // The last one is pushed away by the end of its block, so it is below the others.
            for &(line, y) in stuck.iter().rev() {
                brush.stuck(lane, &mut front, &mut text, line, view.top() + px(y));
            }
            // A shadow on what goes on below.
            let mut shadow = Layer::new(view);
            for (n, dark) in [0.35, 0.2, 0.08].into_iter().enumerate() {
                let at = point(view.left(), view.top() + height + px(n as f32));
                shadow
                    .over
                    .push((Bounds::new(at, size(view.size.width, px(1.))), gpui::black().opacity(dark)));
            }
            prepared.stuck = vec![shadow, front, text];
        }
        prepared.layers = layers.into_iter().flat_map(|(front, text)| [front, text]).collect();
        if let Kind::Blame(blame) = &rows.sheet.kind {
            // Behind the commits, in one piece, so that nothing shows between them.
            let mut side = Layer::new(view);
            let mut add = |x: f32, y: Pixels, width: f32, height: Pixels, colour: Hsla| {
                let at = point(view.left() + px(x), y);
                side.over.push((Bounds::new(at, size(px(width), height)), colour));
            };
            add(0., view.top(), GUTTER, view.size.height, tokens.bg_alt);
            add(GUTTER - 1., view.top(), 1., view.size.height, tokens.border);
            for row in pane.visible().filter(|&row| blame.starts(row as u32)) {
                add(0., view.top() + px(pane.offset(row)), GUTTER, px(1.), tokens.border);
            }
            prepared.layers.push(side);
        }

        let entity = self.pane.clone();
        for (at, mut child) in bars::all(&entity, view, found, window, cx) {
            let room = at.size.map(AvailableSpace::Definite);
            window.with_content_mask(Some(ContentMask { bounds: view }), |window| {
                child.layout_as_root(room, window, cx);
                child.prepaint_at(at.origin, window, cx);
            });
            prepared.children.push((at, child));
        }
        for (at, mut child) in bars::stuck(&entity, view, stuck, cx) {
            child.layout_as_root(at.size.map(AvailableSpace::Definite), window, cx);
            child.prepaint_at(at.origin, window, cx);
            prepared.above.push((at, child));
        }
        prepared
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        view: Bounds<Pixels>,
        _: &mut (),
        prepared: &mut Prepared,
        window: &mut Window,
        cx: &mut App,
    ) {
        listen(&self.pane, &prepared.hitbox, window, cx);
        for layer in prepared.layers.drain(..) {
            layer.paint(window, cx);
        }
        window.with_content_mask(Some(ContentMask { bounds: view }), |window| {
            for (_, child) in &mut prepared.children {
                child.paint(window, cx);
            }
            for layer in prepared.stuck.drain(..) {
                layer.paint(window, cx);
            }
            for (_, child) in &mut prepared.above {
                child.paint(window, cx);
            }
        });
    }

    fn a11y_role(&self) -> Option<gpui::accesskit::Role> {
        Some(gpui::accesskit::Role::List)
    }

    fn a11y_synthetic_children(&mut self, prepared: &mut Prepared, builder: &mut gpui::A11ySubtreeBuilder) {
        for Spoken { flat, text, is_open } in prepared.spoken.drain(..) {
            let mut node = gpui::accesskit::Node::new(gpui::accesskit::Role::ListItem);
            node.set_label(text);
            is_open.into_iter().for_each(|is_open| node.set_expanded(is_open));
            let id = builder.synthetic_node_id(flat);
            builder.push_child(id, node);
        }
    }
}

/// What the mouse does to the text.
fn listen(pane: &Entity<Pane>, hitbox: &Hitbox, window: &mut Window, cx: &App) {
    let is_beside = pane.read(cx).is_beside;
    window.set_cursor_style(if is_beside { CursorStyle::PointingHand } else { CursorStyle::IBeam }, hitbox);
    if pane.read(cx).can_fold() {
        let (of, at) = (pane.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let x = f32::from(event.position.x - at.bounds.left());
            let text = of.read(cx).lanes().all().first().map_or(0., |lane| lane.text);
            let is_beside = at.is_hovered(window) && (text - FOLDING..text).contains(&x);
            if of.read(cx).is_beside != is_beside {
                of.update(cx, |pane, cx| {
                    pane.is_beside = is_beside;
                    cx.notify();
                });
            }
        });
    }
    // With Ctrl a link looks as if it can be pressed. When the keys go
    // elsewhere, only the mouse tells about it.
    let (of, at, was) = (pane.clone(), hitbox.clone(), window.modifiers().control);
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && event.modifiers.control != was && at.is_hovered(window) {
            of.update(cx, |_, cx| cx.notify());
        }
    });
    let (of, at) = (pane.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || !at.is_hovered(window) {
            return;
        }
        match event.button {
            MouseButton::Left | MouseButton::Middle => {
                of.update(cx, |pane, cx| pane.mouse_down(event, window, cx));
            }
            MouseButton::Right => of.update(cx, |pane, cx| pane.open_menu(Some(event.position), window, cx)),
            _ => {}
        }
    });
    let (of, at) = (pane.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && at.should_handle_scroll(window) {
            of.update(cx, |pane, cx| pane.wheel(event, cx));
            cx.stop_propagation();
        }
    });
    if !pane.read(cx).is_dragging() {
        return;
    }
    let of = pane.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            of.update(cx, |pane, cx| match event.pressed_button {
                Some(MouseButton::Left | MouseButton::Middle) => pane.mouse_move(event.position, window, cx),
                // It was let go outside the window.
                _ => pane.mouse_up(cx),
            });
        }
    });
    let of = pane.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && matches!(event.button, MouseButton::Left | MouseButton::Middle)
        {
            of.update(cx, |pane, cx| pane.mouse_up(cx));
        }
    });
}

fn same(pane: &Pane, is_focused: bool) -> Option<(String, bool)> {
    let (selection, sheet) = (pane.selection().filter(|_| pane.has_caret() && is_focused)?, pane.sheet()?);
    let Range { start, end } = selection.range();
    let line = sheet.at(start.flat, selection.side);
    (start.flat == end.flat).then(|| same_as(line, start.byte as usize..end.byte as usize))?
}

/// What is marked wherever it is seen: the word at the caret or around what is
/// selected, which is said with it, or else the selected text.
fn same_as(line: &str, selected: Range<usize>) -> Option<(String, bool)> {
    let around = motion::word_at(line, selected.start);
    let is_within = selected.end <= around.end;
    let word = line.get(around).filter(|word| is_within && motion::is_word(word));
    if word.is_some() || selected.is_empty() {
        return word.map(|word| (word.to_owned(), true));
    }
    let text = line.get(selected)?;
    (text.len() <= 200 && !text.trim().is_empty()).then(|| (text.to_owned(), false))
}

/// How high the bar in place of hidden lines is.
pub const BAR: Pixels = px(BAR_HEIGHT);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_addresses_end_where_they_end() {
        let of = |text: &str| links(text).into_iter().map(|link| text[link].to_owned()).collect::<Vec<_>>();
        assert_eq!(of("see https://a.b/c?d=1, or (http://x.y/z)."), ["https://a.b/c?d=1", "http://x.y/z"]);
        assert_eq!(of("https://a.b/c_(d) \"https://q.r\""), ["https://a.b/c_(d)", "https://q.r"]);
        assert_eq!(of("http https:// httpx://a"), Vec::<String>::new());
        // One that goes on in the next row is whole in both.
        let first = |part| links_in("a https://a.b/c d", &part).first().cloned();
        assert_eq!(first(0..9), Some(2..15));
        assert_eq!(first(9..17), Some(2..15));
        assert_eq!(first(15..17), None);
        let long = format!("{}https://a.b/{}", "x ".repeat(5000), "c".repeat(5000));
        assert!(links_in(&long, &(9_900..10_100)).is_empty(), "its end is too far away");
        assert!(links_in(&long, &(14_000..14_100)).is_empty());
    }

    #[test]
    fn a_word_is_marked_as_one_also_when_it_is_selected() {
        let marked = |selected| same_as("let price = a.price();", selected);
        let (price, text) = (Some(("price".to_owned(), true)), |text: &str| Some((text.to_owned(), false)));
        assert_eq!(marked(6..6), price, "at the caret");
        assert_eq!((marked(4..9), marked(5..7)), (price.clone(), price));
        assert_eq!(marked(4..11), text("price ="));
        assert_eq!((marked(10..11), marked(10..10)), (text("="), None));
        assert_eq!(marked(9..10), None, "nothing but a space");
    }

    #[test]
    fn a_part_of_the_runs_looks_different() {
        let mut runs = vec![plain_run(4, Hsla::default()), plain_run(4, Hsla::default())];
        change(&mut runs, &(2..6), |run| run.color = gpui::white());
        let seen: Vec<_> = runs.iter().map(|run| (run.len, run.color == gpui::white())).collect();
        assert_eq!(seen, [(2, false), (2, true), (2, true), (2, false)]);
    }
}
