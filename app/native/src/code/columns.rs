//! A column of the text that is selected with Alt: the same part of each line,
//! whatever stands around it.

use std::ops::Range;

use gpui::{Context, Pixels, Point, Window};
use gud_diff::Side;

use super::line;
use super::pane::{Aim, Drag, Pane, Selection};
use super::sheet::{Arranged, Place, NONE};
use super::surface::{self, Hit};

/// More than a line can have.
const FARTHEST: usize = 1_000_000;

/// A corner of the column. It can be beside the text, where a line is short.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corner {
    pub flat: u32,
    /// The row, in a line that goes on below.
    pub row: u32,
    pub column: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Columns {
    from: Corner,
    to: Corner,
    /// What the caret was given with it. Once that is another one, whatever
    /// moved it, there is no column any more.
    own: Selection,
}

/// One row of a line, as it is drawn.
pub struct Row<'a> {
    pub flat: u32,
    pub row: u32,
    /// The whole line, and the bytes of it that are in this row.
    pub line: &'a str,
    pub range: Range<usize>,
    pub indent: u32,
    /// The column of the line that it begins with, for tabs.
    pub column: u32,
}

impl Columns {
    /// The bytes of a row that are in it. Nothing for a row that ends before it.
    pub fn range_in(&self, row: &Row, tab: u32) -> Option<Range<usize>> {
        let at = |corner: Corner| (corner.flat, corner.row);
        let (first, last) = (at(self.from).min(at(self.to)), at(self.from).max(at(self.to)));
        if !(first..=last).contains(&(row.flat, row.row)) {
            return None;
        }
        let (left, right) = (self.from.column.min(self.to.column), self.from.column.max(self.to.column));
        let byte = |column: u32| {
            let wanted = column.saturating_sub(row.indent);
            let (byte, there) = line::byte_at(row.line, row.range.start, wanted, row.column, tab, FARTHEST);
            (byte.min(row.range.end), there - row.column)
        };
        let (from, there) = byte(left);
        if there + row.indent < left {
            return None;
        }
        Some(from..byte(right).0.max(from))
    }

    /// Each part of it that is copied, of the hidden lines too. Removed lines
    /// only when there is nothing else, as everywhere.
    fn parts<'a>(&'a self, rows: &'a Arranged) -> impl Iterator<Item = &'a str> {
        let (sheet, side) = (&rows.sheet, self.own.side);
        let is_removed = |flat: u32| sheet.is_diff() && sheet.flat(flat).new == NONE;
        let flats = self.from.flat.min(self.to.flat)..=self.from.flat.max(self.to.flat);
        let flats = flats.filter(move |&flat| sheet.line(flat, side).is_some());
        let is_only_removed = side == Some(Side::Old) || flats.clone().all(is_removed);
        flats
            .filter(move |&flat| is_only_removed || !is_removed(flat))
            .flat_map(move |flat| rows_of(rows, flat, side))
            .filter_map(|row| row.line.get(self.range_in(&row, rows.sheet.tab)?))
    }
}

/// The rows of a line. Its columns are counted once for all of them: a line can
/// have thousands.
fn rows_of(rows: &Arranged, flat: u32, side: Option<Side>) -> impl Iterator<Item = Row<'_>> {
    let tab = rows.sheet.tab;
    surface::pieces_at(rows, flat, side).into_iter().flat_map(move |(side, number, pieces)| {
        let mut column = surface::first_column(&rows.sheet, number);
        let line = rows.sheet.text(side).line(number);
        (0..pieces.len()).map(move |row| {
            let range = pieces.range(line, row);
            let one = Row { flat, row, line, range: range.clone(), indent: pieces.indent(row), column };
            // Very long lines are drawn without, as counting takes too long.
            if line.len() < line::LONG {
                column = line::column_after(line, range, column, tab);
            }
            one
        })
    })
}

impl Pane {
    /// The column that is selected, if one is.
    pub fn columns(&self) -> Option<&Columns> {
        self.columns.as_ref().filter(|columns| self.selection == Some(columns.own))
    }

    /// What is copied of it. `None` when nothing but empty places is in it.
    pub(super) fn copied_columns(&self) -> Option<String> {
        if !self.has_columns_to_copy() {
            return None;
        }
        let parts: Vec<_> = self.columns()?.parts(&self.shown.as_ref()?.rows).collect();
        Some(parts.join("\r\n"))
    }

    /// Only looks as far as the first of it.
    pub(super) fn has_columns_to_copy(&self) -> bool {
        let Some((columns, shown)) = self.columns().zip(self.shown.as_ref()) else { return false };
        columns.parts(&shown.rows).any(|part| !part.is_empty())
    }

    pub(super) fn corner_of(&self, place: Place, side: Option<Side>) -> Option<Corner> {
        let rows = &self.shown.as_ref()?.rows;
        let byte = place.byte as usize;
        // Between two rows it is the lower one.
        let one = rows_of(rows, place.flat, side).take_while(|one| one.range.start <= byte).last()?;
        let end = line::column_after(one.line, one.range.start..byte, one.column, rows.sheet.tab);
        Some(Corner { flat: place.flat, row: one.row, column: one.indent + end - one.column })
    }

    pub(super) fn set_columns(
        &mut self,
        from: Corner,
        to: Corner,
        side: Option<Side>,
        cx: &mut Context<Self>,
    ) {
        let own = Selection { side, ..Selection::default() };
        let mut columns = Columns { from, to, own };
        let Some(rows) = self.shown.as_ref().map(|shown| &shown.rows) else { return };
        // The caret is at the moving corner, or at the end of its line.
        let caret = rows_of(rows, to.flat, side).nth(to.row as usize).map(|row| {
            let range = Columns { from: to, ..columns }.range_in(&row, rows.sheet.tab);
            range.map_or(row.range.end, |range| range.start)
        });
        let head = Place { flat: to.flat, byte: caret.unwrap_or(0) as u32 };
        columns.own = Selection { anchor: head, head, side };
        self.selection = Some(columns.own);
        self.columns = Some(columns);
        cx.notify();
    }

    /// With Shift it goes from the caret to the mouse, or on from where it was.
    pub(super) fn start_columns(
        &mut self,
        hit: &Hit,
        at: Point<Pixels>,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let old = self.columns().map(|columns| columns.from).or_else(|| {
            let old = self.selection.filter(|old| old.side == hit.side)?;
            self.corner_of(old.anchor, old.side)
        });
        let from = old.filter(|_| extend).unwrap_or(hit.corner);
        self.goal = None;
        self.set_columns(from, hit.corner, hit.side, cx);
        self.drag = Some(Drag::Columns { at });
    }

    pub(super) fn pull_columns(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(shown), Some(columns)) = (&self.shown, self.columns().copied()) else { return };
        let side = columns.own.side;
        let Some(hit) = surface::place_at(self, shown, at, Some(side), window) else { return };
        if hit.corner != columns.to {
            self.set_columns(columns.from, hit.corner, side, cx);
        }
    }

    /// Ctrl, Shift and Alt with an arrow or a key for pages.
    pub(super) fn step_columns(
        &mut self,
        key: &str,
        page: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let down = match key {
            "left" | "right" => 0,
            "up" => -1,
            "down" => 1,
            "pageup" => -page,
            "pagedown" => page,
            _ => return false,
        };
        let side = self.side();
        let start = self.selection.unwrap_or_else(|| {
            let start = self.sheet().map(|sheet| sheet.first(side)).unwrap_or_default();
            Selection { anchor: start, head: start, side }
        });
        let corners = match self.columns() {
            Some(columns) => Some((columns.from, columns.to)),
            None => self.corner_of(start.anchor, side).zip(self.corner_of(start.head, side)),
        };
        let (Some((from, mut to)), Some(shown)) = (corners, &self.shown) else { return true };
        let rows = &shown.rows;
        match key {
            "left" => to.column = to.column.saturating_sub(1),
            "right" => {
                // As far as the longest line goes.
                let flats = from.flat.min(to.flat)..=from.flat.max(to.flat);
                let ends = flats.filter_map(|flat| rows.sheet.line(flat, side));
                let most = ends.map(|(side, line)| rows.sheet.columns(side, line)).max().unwrap_or(0);
                to.column = (to.column + 1).min(most.min(rows.room(side.unwrap_or(Side::New))));
            }
            _ => {
                let there = surface::rows_away(&self.lanes, rows, start, down, 0., window);
                if let Some(corner) = self.corner_of(there, side) {
                    (to.flat, to.row) = (corner.flat, corner.row);
                }
            }
        }
        self.set_columns(from, to, side, cx);
        self.aim = self.selection.map(|selection| Aim::Near(selection.head));
        true
    }
}
