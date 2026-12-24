//! The text of a selection.

use alacritty_terminal::grid::{Dimensions, Grid, Row};
use alacritty_terminal::index::Line;
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::cell::{Cell, Flags, LineLength};

pub(crate) fn is_blank(grid: &Grid<Cell>, line: Line) -> bool {
    grid[line].line_length().0 == 0
}

/// Whether the text of `row` goes on in the next one.
pub(crate) fn is_wrapped(row: &Row<Cell>) -> bool {
    row[..].last().is_some_and(|cell| cell.flags.contains(Flags::WRAPLINE))
}

/// Columns of the character in cell `at`, 0 for the second half of a wide one.
/// `Term` can leave one half of a wide character behind; that is a blank,
/// which takes one, and `None` here.
pub(crate) fn width(row: &[Cell], at: usize) -> Option<usize> {
    let has =
        |at: Option<usize>, flag| at.and_then(|at| row.get(at)).is_some_and(|cell| cell.flags.contains(flag));
    let (wide, rest) = (Flags::WIDE_CHAR, Flags::WIDE_CHAR_SPACER);
    if has(Some(at), wide) {
        has(Some(at + 1), rest).then_some(2)
    } else if has(Some(at), rest) {
        has(at.checked_sub(1), wide).then_some(0)
    } else {
        Some(1)
    }
}

/// The selected text, with Windows' line ends between lines. Lines that were
/// only wrapped to fit are joined, blanks at the end of a line are left out,
/// and no-break spaces become spaces, all as xterm.js does it.
pub(crate) fn text(grid: &Grid<Cell>, range: SelectionRange) -> String {
    let mut text = String::new();
    let first = range.start.line.max(grid.topmost_line()).0;
    let last = range.end.line.min(grid.bottommost_line()).0;
    for line in first..=last {
        let row = &grid[Line(line)];
        let start = if line == range.start.line.0 || range.is_block { range.start.column.0 } else { 0 };
        let end = if line == range.end.line.0 || range.is_block { range.end.column.0 + 1 } else { row.len() };
        push(&mut text, &row[..], start, end.min(row.line_length().0));
        if line < last && (range.is_block || !is_wrapped(row)) {
            text.push_str("\r\n");
        }
    }
    text
}

fn push(text: &mut String, row: &[Cell], start: usize, end: usize) {
    // A wide character counts as soon as one half of it is selected.
    let start = if width(row, start) == Some(0) { start - 1 } else { start };
    for (at, cell) in row.iter().enumerate().take(end).skip(start) {
        match width(row, at) {
            Some(0) => {}
            Some(_) if cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) => {}
            Some(_) => {
                text.push(if cell.c == '\u{a0}' { ' ' } else { cell.c });
                text.extend(cell.zerowidth().unwrap_or_default());
            }
            None => text.push(' '),
        }
    }
}
