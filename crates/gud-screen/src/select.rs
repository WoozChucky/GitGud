//! Selecting with the mouse, with xterm.js' idea of words and lines.

use std::ops::Range;

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};

use crate::copy::is_wrapped;
use crate::emulator::Emulator;

/// Where the mouse points. Rows count from the top of what is visible; above
/// it they are negative, below it they are at least the number of rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub row: i32,
    pub column: u16,
    /// Right of the middle of the cell. A selection starts and ends at the
    /// edge that is closer.
    pub right_half: bool,
}

/// What the mouse does to the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Select {
    /// The left button went down: once for characters, twice for the word,
    /// three times for the line. `block` (Alt) selects a rectangle.
    Press {
        at: Spot,
        clicks: u8,
        block: bool,
    },
    /// The same with Shift: the selection now ends here.
    Extend {
        at: Spot,
    },
    /// The mouse moved with the button down. While it is above or below the
    /// text, scroll by [`crate::drag_scroll`] every 50 ms and repeat this.
    Drag {
        at: Spot,
    },
    /// Alt and a click of less than half a second: moves the shell's cursor
    /// there by sending arrow keys, unless more than one character is
    /// selected or the view is scrolled up.
    MoveCursor {
        at: Spot,
    },
    All,
    Clear,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Unit {
    #[default]
    Character,
    Word,
    Line,
}

/// How the selection at hand grows. `Term` holds where it is, because it
/// moves it along with the text.
#[derive(Default)]
pub(crate) struct Selecting {
    unit: Unit,
    /// Cells of the word or line that was clicked first; it stays selected.
    anchor: usize,
    /// The mouse is before that word or line.
    backwards: bool,
}

/// Characters that end a word, besides blanks.
const SEPARATORS: &str = " ()[]{}',\"`";

/// Rows a word is followed over. A longer one is most likely no word.
const WORD_ROWS: usize = 1000;

impl Emulator {
    /// Returns what to send to the shell.
    pub(crate) fn select(&mut self, action: Select) -> Option<Vec<u8>> {
        match action {
            Select::Press { at, clicks: 0 | 1, block } => {
                let kind = if block { SelectionType::Block } else { SelectionType::Simple };
                let (point, side) = self.edge(at, block);
                self.selecting = Selecting::default();
                self.term.selection = Some(Selection::new(kind, point, side));
            }
            Select::Press { at, clicks, .. } => {
                let unit = if clicks == 2 { Unit::Word } else { Unit::Line };
                let point = self.cell(at);
                let grid = self.term.grid();
                let (start, end) =
                    if unit == Unit::Word { word(grid, point) } else { line(grid, point.line) };
                self.selecting =
                    Selecting { unit, anchor: number(grid, end) - number(grid, start) + 1, backwards: false };
                self.set_range(start, end, false);
            }
            Select::Extend { at } | Select::Drag { at } => self.extend(at),
            Select::MoveCursor { at } => return self.move_cursor(at),
            Select::All => {
                let grid = self.term.grid();
                let start = Point::new(grid.topmost_line(), Column(0));
                let end = Point::new(grid.bottommost_line(), grid.last_column());
                self.selecting = Selecting::default();
                self.set_range(start, end, false);
            }
            Select::Clear => self.term.selection = None,
        }
        None
    }

    pub(crate) fn range(&self) -> Option<SelectionRange> {
        self.term.selection.as_ref()?.to_range(&self.term)
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        let text = crate::copy::text(self.term.grid(), self.range()?);
        (!text.is_empty()).then_some(text)
    }

    /// The cell under the mouse, or the closest one.
    fn cell(&self, at: Spot) -> Point {
        let grid = self.term.grid();
        let row = at.row.clamp(0, grid.bottommost_line().0);
        let column = usize::from(at.column).min(grid.last_column().0);
        Point::new(Line(row - grid.display_offset() as i32), Column(column))
    }

    /// The edge between two cells that is closest to the mouse. Above and
    /// below the text it is the beginning and the end of what is visible.
    fn edge(&self, at: Spot, block: bool) -> (Point, Side) {
        let grid = self.term.grid();
        let mut point = self.cell(at);
        if !block && at.row < 0 {
            return (Point::new(point.line, Column(0)), Side::Left);
        }
        let last = grid.last_column();
        if usize::from(at.column) > last.0 || (!block && at.row > grid.bottommost_line().0) {
            return (Point::new(point.line, last), Side::Right);
        }
        // Not through the middle of a wide character.
        let flags = grid[point.line][point.column].flags;
        if flags.contains(Flags::WIDE_CHAR) && at.right_half {
            point.column = (point.column + 1).min(last);
            return (point, Side::Right);
        }
        let right = at.right_half || flags.contains(Flags::WIDE_CHAR_SPACER);
        (point, if right { Side::Right } else { Side::Left })
    }

    /// Selects from `start` to `end`, both included. Going backwards the end
    /// is what stays when it is changed again.
    fn set_range(&mut self, start: Point, end: Point, backwards: bool) {
        let (fixed, moving) = ((start, Side::Left), (end, Side::Right));
        let (fixed, moving) = if backwards { (moving, fixed) } else { (fixed, moving) };
        let mut selection = Selection::new(SelectionType::Simple, fixed.0, fixed.1);
        selection.update(moving.0, moving.1);
        self.term.selection = Some(selection);
        self.selecting.backwards = backwards;
    }

    fn extend(&mut self, at: Spot) {
        let Some(selection) = &self.term.selection else { return };
        let block = selection.ty == SelectionType::Block;
        if self.selecting.unit == Unit::Character {
            let (point, side) = self.edge(at, block);
            if let Some(selection) = &mut self.term.selection {
                selection.update(point, side);
            }
            return;
        }
        let Some(range) = self.range() else { return };
        let grid = self.term.grid();
        // What was clicked first.
        let more = self.selecting.anchor.saturating_sub(1);
        let (first, last) = if self.selecting.backwards {
            (point(grid, number(grid, range.end).saturating_sub(more)), range.end)
        } else {
            (range.start, point(grid, number(grid, range.start) + more))
        };
        let outside = at.row < 0 || at.row > grid.bottommost_line().0;
        let (start, end) = match self.selecting.unit {
            Unit::Word if !outside => word(grid, self.cell(at)),
            Unit::Word => (self.edge(at, false).0, self.edge(at, false).0),
            _ => {
                let line = self.cell(at).line;
                (Point::new(line, Column(0)), Point::new(line, grid.last_column()))
            }
        };
        if start < first {
            self.set_range(start, last, true);
        } else {
            self.set_range(first, end.max(last), false);
        }
    }

    fn move_cursor(&mut self, at: Spot) -> Option<Vec<u8>> {
        let grid = self.term.grid();
        let inside =
            (0..=grid.bottommost_line().0).contains(&at.row) && usize::from(at.column) < grid.columns();
        let selected = self.selected_text().is_some_and(|text| text.chars().nth(1).is_some());
        if !inside || selected || grid.display_offset() != 0 {
            return None;
        }
        let other = self.mode(alacritty_terminal::term::TermMode::ALT_SCREEN);
        let keys = arrows(grid, self.cell(at), other);
        let start =
            if self.mode(alacritty_terminal::term::TermMode::APP_CURSOR) { b"\x1bO" } else { b"\x1b[" };
        Some(
            keys.into_iter()
                .flat_map(|(key, count)| [start.as_slice(), &[key]].concat().repeat(count))
                .collect(),
        )
    }
}

/// The position of a cell, counted from the first one in the history.
fn number(grid: &Grid<Cell>, at: Point) -> usize {
    let line = usize::try_from(at.line.0 - grid.topmost_line().0).unwrap_or(0);
    line * grid.columns() + at.column.0
}

fn point(grid: &Grid<Cell>, number: usize) -> Point {
    let number = number.min(grid.total_lines() * grid.columns() - 1);
    let line = grid.topmost_line() + (number / grid.columns());
    Point::new(line, Column(number % grid.columns()))
}

/// The first and last cell of the line that `at` belongs to, with everything
/// that was wrapped to fit.
fn line(grid: &Grid<Cell>, at: Line) -> (Point, Point) {
    let (mut first, mut last) = (at, at);
    while first > grid.topmost_line() && is_wrapped(&grid[first - 1i32]) {
        first -= 1i32;
    }
    while last < grid.bottommost_line() && is_wrapped(&grid[last]) {
        last += 1i32;
    }
    (Point::new(first, Column(0)), Point::new(last, grid.last_column()))
}

fn is_space(cell: Option<&Cell>) -> bool {
    cell.is_none_or(|cell| {
        cell.c == ' '
            && !cell.flags.contains(Flags::WIDE_CHAR_SPACER)
            && cell.zerowidth().unwrap_or_default().is_empty()
    })
}

/// The first and last cell of the word at `at`, or of the blanks there.
fn word(grid: &Grid<Cell>, at: Point) -> (Point, Point) {
    let last = grid.last_column().0;
    let (start, end) = within(&grid[at.line][..], at.column.0);
    let (mut start, mut end) = (Point::new(at.line, Column(start)), Point::new(at.line, Column(end)));
    for _ in 0..WORD_ROWS {
        if start.column.0 > 0 || start.line <= grid.topmost_line() || is_space(grid[start.line][..].first()) {
            break;
        }
        let above = &grid[start.line - 1i32];
        // A wide character that did not fit leaves the last cell empty.
        let gap = above[..].last().is_some_and(|cell| cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER));
        let from = last - usize::from(gap);
        if !is_wrapped(above) || is_space(above[..].get(from)) {
            break;
        }
        start = Point::new(start.line - 1i32, Column(within(&above[..], from).0));
    }
    for _ in 0..WORD_ROWS {
        let row = &grid[end.line];
        let gap = row[..].last().is_some_and(|cell| cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER));
        let reaches = end.column.0 + usize::from(gap) >= last;
        if !reaches
            || !is_wrapped(row)
            || end.line >= grid.bottommost_line()
            || is_space(row[..].get(end.column.0))
        {
            break;
        }
        let below = &grid[end.line + 1i32][..];
        if is_space(below.first()) {
            break;
        }
        end = Point::new(end.line + 1i32, Column(within(below, 0).1));
    }
    (start, end)
}

/// The same within one row.
fn within(row: &[Cell], at: usize) -> (usize, usize) {
    let half = |at: usize| row.get(at).is_some_and(|cell| cell.flags.contains(Flags::WIDE_CHAR_SPACER));
    let spaces = is_space(row.get(at));
    let belongs = |at: usize| match row.get(at) {
        None => false,
        Some(_) if spaces => is_space(row.get(at)),
        Some(cell) => half(at) || !(is_space(Some(cell)) || SEPARATORS.contains(cell.c)),
    };
    let (mut start, mut end) = (at, at);
    while half(start) && start > 0 {
        start -= 1;
    }
    while start > 0 && belongs(start - 1) {
        start -= 1;
    }
    while belongs(end + 1) {
        end += 1;
    }
    (start, end)
}

/// The arrow keys that take the shell's cursor to `target`, with how often.
fn arrows(grid: &Grid<Cell>, target: Point, other_screen: bool) -> Vec<(u8, usize)> {
    let (up, down, right, left) = (b'A', b'B', b'C', b'D');
    let columns = grid.columns();
    let cursor = &grid.cursor;
    let place = |line: Line, column: usize| line.0.max(0) as usize * columns + column;
    let (start_line, start_column) =
        (cursor.point.line, cursor.point.column.0 + usize::from(cursor.input_needs_wrap));
    let sideways = |from: usize, to: usize| if from < to { right } else { left };
    if !other_screen {
        // Shells go on in the next row at the end of one.
        let (from, to) = (place(start_line, start_column), place(target.line, target.column.0));
        return vec![(sideways(from, to), from.abs_diff(to))];
    }
    // Editors have lines, which can take several rows, and move by characters.
    let first_row = |mut at: Line| {
        while at > 0 && is_wrapped(&grid[at - 1i32]) {
            at -= 1i32;
        }
        at
    };
    let characters = |from: usize, to: usize| {
        let cells = |range: Range<usize>| {
            range.filter(|cell| {
                let row = &grid[Line((cell / columns) as i32).min(grid.bottommost_line())][..];
                !row.get(cell % columns).is_some_and(|cell| cell.flags.contains(Flags::WIDE_CHAR_SPACER))
            })
        };
        cells(from.min(to)..from.max(to)).count()
    };
    let (from_line, to_line) = (first_row(start_line), first_row(target.line));
    let to = place(target.line, target.column.0);
    if from_line == to_line {
        let from = place(start_line, start_column);
        return vec![(sideways(from, to), characters(from, to))];
    }
    let between = from_line.min(to_line).0..from_line.max(to_line).0;
    let lines = between.filter(|&line| !is_wrapped(&grid[Line(line)])).count();
    let from = place(to_line, start_column);
    vec![
        (left, characters(place(from_line, start_column), place(start_line, start_column))),
        (if from_line > to_line { up } else { down }, lines),
        (sideways(from, to), characters(from, to)),
    ]
}
