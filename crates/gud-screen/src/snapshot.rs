//! What an interface draws.

use std::cell::Cell as Changeable;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::{self, CellExtra, Flags, Hyperlink};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::CursorShape;

use crate::colour::{Palette, Rgb};
use crate::copy::{is_wrapped, width};
use crate::emulator::{Answers, Emulator, Own, PICTURE};
use crate::mouse::Tracking;

/// What is visible, with every colour worked out. Keep one per terminal and
/// give it to [`crate::Screen::snapshot`] again: it is changed in place, and
/// each row says when it last changed.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// Counts the snapshots taken into this one.
    pub number: u64,
    pub rows: Vec<Row>,
    pub columns: usize,
    /// `None` when the program hides it or it is scrolled out of view.
    pub cursor: Option<Cursor>,
    pub selected: Option<Selected>,
    /// Lines above the screen.
    pub history: usize,
    /// How many of them the view is scrolled up.
    pub offset: usize,
    pub modes: Modes,
    /// What cells without a background of their own are drawn on.
    pub background: Option<Rgb>,
    pub foreground: Option<Rgb>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// One for each column; a wide character takes two.
    pub cells: Vec<Cell>,
    /// The text goes on in the next row, because it did not fit.
    pub wrapped: bool,
    /// The [`Snapshot::number`] in which this row last changed.
    pub changed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub character: char,
    pub width: Width,
    pub attributes: Attributes,
    pub foreground: Rgb,
    /// `None` for the terminal's own background.
    pub background: Option<Rgb>,
    /// What most cells do not have.
    pub more: Option<Arc<More>>,
}

/// Columns a character takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Width {
    #[default]
    One,
    Two,
    /// The second column of the character before.
    Rest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Attributes {
    /// Already counted in the colour, but also a bold font.
    pub bold: bool,
    /// Text at half its strength.
    pub dim: bool,
    pub italic: bool,
    /// Text is not drawn, only the background.
    pub hidden: bool,
    pub struck: bool,
    /// Always dashed for a link.
    pub underline: Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Wavy,
    Dotted,
    Dashed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct More {
    /// Combining characters, drawn together with the cell's character.
    pub marks: Vec<char>,
    /// `None` when it is the colour of the text.
    pub underline: Option<Rgb>,
    pub link: Option<Link>,
}

/// A link a program printed. Copies share its text, which can be long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link(Hyperlink);

impl Link {
    /// Starts with http:// or https://. The text of the link can claim to lead
    /// somewhere else, so show this before opening it.
    pub fn address(&self) -> &str {
        self.0.uri()
    }

    /// Cells with the same one belong to the same link.
    pub fn id(&self) -> &str {
        self.0.id()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub row: usize,
    pub column: usize,
    /// It is on a wide character.
    pub wide: bool,
    pub shape: Shape,
    pub blinking: bool,
    pub colour: Rgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Block,
    Underline,
    Bar,
}

/// The selection within what is visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selected {
    /// Rows it covers; those out of view are left out.
    first: usize,
    last: usize,
    /// The first column in the first row, or in all of them.
    start: usize,
    /// Behind the last column in the last row, or in all of them.
    end: usize,
    block: bool,
    columns: usize,
}

impl Selected {
    pub fn rows(&self) -> Range<usize> {
        self.first..self.last + 1
    }

    /// The selected columns of a row.
    pub fn columns(&self, row: usize) -> Range<usize> {
        if !self.rows().contains(&row) {
            return 0..0;
        }
        let start = if self.block || row == self.first { self.start } else { 0 };
        let end = if self.block || row == self.last { self.end } else { self.columns };
        start..end
    }
}

/// What the program in the terminal asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modes {
    /// It fills the screen, as editors do; there is nothing to scroll.
    pub other_screen: bool,
    /// It can tell pasted text from typed text.
    pub bracketed_paste: bool,
    /// Arrow keys start with `ESC O`.
    pub application_cursor: bool,
    /// It uses the mouse, so that selecting needs Shift.
    pub mouse: bool,
}

/// Whole pictures, for programs that say when they begin and finish one
/// (`ESC[?2026h` and `ESC[?2026l`).
#[derive(Default)]
pub(crate) struct Pictures {
    /// One was finished that no snapshot has shown.
    pub(crate) unseen: Changeable<bool>,
    /// The last one from before the program began the next.
    kept: Snapshot,
    /// Since when it waits for somebody to look.
    since: Changeable<Option<Instant>>,
    /// How long it took to keep it.
    took: Duration,
}

impl Pictures {
    pub(crate) fn forget(&self) {
        self.unseen.set(false);
        self.since.set(None);
    }
}

/// Keeps what is on the screen, because the program is about to draw over it.
/// A program can begin pictures much faster than anybody looks, so this takes
/// at most a fifth of the time.
pub(crate) fn keep_picture(term: &Term<Answers>, own: &mut Own) {
    let pictures = &own.pictures;
    let needed = match pictures.since.get().map(|since| since.elapsed()) {
        // One that is too old goes even if no other was finished since.
        Some(age) => age >= PICTURE || pictures.unseen.get() && age >= pictures.took * 4,
        None => pictures.unseen.get(),
    };
    if !needed {
        return;
    }
    let start = Instant::now();
    let mut kept = std::mem::take(&mut own.pictures.kept);
    View { term, own }.draw(&mut kept);
    let now = Instant::now();
    own.pictures = Pictures {
        unseen: Changeable::new(false),
        kept,
        since: Changeable::new(Some(now)),
        took: now - start,
    };
}

impl Emulator {
    fn view(&self) -> View<'_> {
        View { term: &self.term, own: &self.own }
    }

    pub(crate) fn modes(&self) -> Modes {
        self.view().modes()
    }

    pub(crate) fn snapshot(&self, into: &mut Snapshot, now: Instant) {
        let pictures = &self.own.pictures;
        if self.drawing(now) {
            // Half a picture is not shown.
            if pictures.since.take().is_some() {
                return into.show(&pictures.kept);
            }
            let grid = self.term.grid();
            if into.columns == grid.columns() && into.rows.len() == grid.screen_lines() {
                return;
            }
        }
        pictures.forget();
        self.view().draw(into);
    }
}

impl Snapshot {
    /// Becomes the same as `other`, except that it counts by itself.
    fn show(&mut self, other: &Snapshot) {
        let mut rows = std::mem::take(&mut self.rows);
        let number = self.number + 1;
        rows.resize_with(other.rows.len(), Row::default);
        for (row, new) in rows.iter_mut().zip(&other.rows) {
            if row.changed == 0 || row.wrapped != new.wrapped || row.cells != new.cells {
                row.cells.clone_from(&new.cells);
                row.wrapped = new.wrapped;
                row.changed = number;
            }
        }
        *self = Snapshot { number, rows, ..*other };
    }
}

/// What there is to draw.
struct View<'a> {
    term: &'a Term<Answers>,
    own: &'a Own,
}

impl View<'_> {
    fn mode(&self, mode: TermMode) -> bool {
        self.term.mode().contains(mode)
    }

    fn palette(&self) -> Palette<'_> {
        Palette { theme: &self.own.theme, changed: self.term.colors() }
    }

    fn modes(&self) -> Modes {
        Modes {
            other_screen: self.mode(TermMode::ALT_SCREEN),
            bracketed_paste: self.mode(TermMode::BRACKETED_PASTE),
            application_cursor: self.mode(TermMode::APP_CURSOR),
            mouse: self.own.tracking != Tracking::Off,
        }
    }

    fn draw(&self, into: &mut Snapshot) {
        let grid = self.term.grid();
        let (columns, rows) = (grid.columns(), grid.screen_lines());
        into.number += 1;
        into.columns = columns;
        into.rows.resize_with(rows, Row::default);

        let palette = self.palette();
        let offset = grid.display_offset() as i32;
        let mut extras = Extras::default();
        for (row, line) in into.rows.iter_mut().zip(-offset..) {
            let from = &grid[Line(line)];
            let mut changed = row.cells.len() != columns || row.changed == 0;
            row.cells.truncate(columns);
            for (at, cell) in from[..].iter().enumerate() {
                let mut new = Cell::new(cell, &palette, &mut extras);
                if cell.flags.intersects(Flags::WIDE_CHAR | Flags::WIDE_CHAR_SPACER) {
                    match width(&from[..], at) {
                        Some(2) => new.width = Width::Two,
                        Some(_) => new.width = Width::Rest,
                        None => (new.character, new.more) = (' ', None),
                    }
                }
                match row.cells.get_mut(at) {
                    // Shares what is equal, so that it is the same next time.
                    Some(old) if *old == new => old.more = new.more,
                    Some(old) => {
                        *old = new;
                        changed = true;
                    }
                    None => row.cells.push(new),
                }
            }
            let wrapped = is_wrapped(from);
            if changed || wrapped != row.wrapped {
                row.changed = into.number;
            }
            row.wrapped = wrapped;
        }
        into.cursor = self.cursor();
        into.selected = self.selected();
        into.history = self.term.history_size();
        into.offset = grid.display_offset();
        into.modes = self.modes();
        into.background = Some(palette.background());
        into.foreground = Some(palette.foreground());
    }

    fn cursor(&self) -> Option<Cursor> {
        let grid = self.term.grid();
        let at = grid.cursor.point;
        let row = usize::try_from(at.line.0).ok()? + grid.display_offset();
        if !self.mode(TermMode::SHOW_CURSOR) || row >= grid.screen_lines() {
            return None;
        }
        let style = self.term.cursor_style();
        let shape = match style.shape {
            CursorShape::Hidden => return None,
            CursorShape::Underline => Shape::Underline,
            CursorShape::Beam => Shape::Bar,
            CursorShape::Block | CursorShape::HollowBlock => Shape::Block,
        };
        let width = width(&grid[at.line][..], at.column.0);
        let rest = width == Some(0);
        Some(Cursor {
            row,
            column: at.column.0.saturating_sub(usize::from(rest)),
            wide: rest || width == Some(2),
            shape,
            blinking: style.blinking,
            colour: self.palette().cursor(),
        })
    }

    fn selected(&self) -> Option<Selected> {
        let range = self.term.selection.as_ref()?.to_range(self.term)?;
        let grid = self.term.grid();
        let (columns, last_row) = (grid.columns(), grid.bottommost_line().0);
        let offset = grid.display_offset() as i32;
        let (first, last) = (range.start.line.0 + offset, range.end.line.0 + offset);
        if last < 0 || first > last_row {
            return None;
        }
        let block = range.is_block;
        Some(Selected {
            first: usize::try_from(first).unwrap_or(0),
            last: usize::try_from(last.min(last_row)).unwrap_or(0),
            start: if block || first >= 0 { range.start.column.0 } else { 0 },
            end: if block || last <= last_row { range.end.column.0 + 1 } else { columns },
            block,
            columns,
        })
    }
}

/// Cells written one after the other share what most do not have, and what is
/// drawn of it.
#[derive(Default)]
struct Extras<'a> {
    /// Of the last cell that had some, with whether it was bold.
    last: Option<(&'a Arc<CellExtra>, bool)>,
    more: Option<Arc<More>>,
}

impl<'a> Extras<'a> {
    fn of(&mut self, cell: &'a cell::Cell, palette: &Palette<'_>) -> Option<Arc<More>> {
        let extra = cell.extra.as_ref()?;
        let bold = cell.flags.contains(Flags::BOLD);
        if !self.last.is_some_and(|last| Arc::ptr_eq(last.0, extra) && last.1 == bold) {
            self.last = Some((extra, bold));
            self.more = More::new(cell, palette, bold);
        }
        self.more.clone()
    }
}

impl Cell {
    #[inline]
    fn new<'a>(cell: &'a cell::Cell, palette: &Palette<'_>, extras: &mut Extras<'a>) -> Cell {
        let flags = cell.flags;
        let bold = flags.contains(Flags::BOLD);
        let (foreground, background) = palette.cell(cell.fg, cell.bg, bold, flags.contains(Flags::INVERSE));
        let more = if cell.extra.is_some() { extras.of(cell, palette) } else { None };
        let mut attributes = if flags.is_empty() { Attributes::default() } else { Attributes::new(flags) };
        if more.as_ref().is_some_and(|more| more.link.is_some()) {
            attributes.underline = Underline::Dashed;
        }
        Cell { character: cell.c, width: Width::One, attributes, foreground, background, more }
    }
}

impl Attributes {
    fn new(flags: Flags) -> Attributes {
        Attributes {
            bold: flags.contains(Flags::BOLD),
            dim: flags.contains(Flags::DIM),
            italic: flags.contains(Flags::ITALIC),
            hidden: flags.contains(Flags::HIDDEN),
            struck: flags.contains(Flags::STRIKEOUT),
            underline: if flags.contains(Flags::UNDERLINE) {
                Underline::Single
            } else if flags.contains(Flags::DOUBLE_UNDERLINE) {
                Underline::Double
            } else if flags.contains(Flags::UNDERCURL) {
                Underline::Wavy
            } else if flags.contains(Flags::DOTTED_UNDERLINE) {
                Underline::Dotted
            } else if flags.contains(Flags::DASHED_UNDERLINE) {
                Underline::Dashed
            } else {
                Underline::None
            },
        }
    }
}

impl More {
    fn new(cell: &cell::Cell, palette: &Palette<'_>, bold: bool) -> Option<Arc<More>> {
        let more = More {
            marks: cell.zerowidth().unwrap_or_default().to_vec(),
            underline: cell.underline_color().map(|colour| palette.underline(colour, bold)),
            link: cell.hyperlink().map(Link),
        };
        (!more.marks.is_empty() || more.underline.is_some() || more.link.is_some()).then(|| Arc::new(more))
    }
}
