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

impl Columns {
    /// The bytes of one row of a line that are in it. Nothing for a row that
    /// ends before it.
    pub fn range_in(&self, rows: &Arranged, flat: u32, row: u32) -> Option<Range<usize>> {
        let at = |corner: Corner| (corner.flat, corner.row);
        let (first, last) = (at(self.from).min(at(self.to)), at(self.from).max(at(self.to)));
        if !(first..=last).contains(&(flat, row)) {
            return None;
        }
        let (left, right) = (self.from.column.min(self.to.column), self.from.column.max(self.to.column));
        let (side, number, pieces) = surface::pieces_at(rows, flat, self.own.side)?;
        let text = rows.sheet.text(side).line(number);
        let piece = pieces.range(text, row);
        let indent = pieces.indent(row);
        let tab = rows.sheet.tab;
        let start = if row == 0 { 0 } else { line::columns_in(text, 0..piece.start, tab) };
        let byte = |column: u32| {
            let wanted = column.saturating_sub(indent);
            let (byte, there) = line::byte_at(text, piece.start, wanted, start, tab, FARTHEST);
            (byte.min(piece.end), there - start)
        };
        let (from, there) = byte(left);
        if there + indent < left {
            return None;
        }
        Some(from..byte(right).0.max(from))
    }

    /// All of it that is copied, the hidden lines too. Removed lines only when
    /// there is nothing else, as everywhere.
    fn text(&self, rows: &Arranged) -> Vec<String> {
        let (sheet, side) = (&rows.sheet, self.own.side);
        let is_removed = |flat: u32| sheet.is_diff() && sheet.flat(flat).new == NONE;
        let flats = self.from.flat.min(self.to.flat)..=self.from.flat.max(self.to.flat);
        let flats = flats.filter(|&flat| sheet.line(flat, side).is_some());
        let is_only_removed = side == Some(Side::Old) || flats.clone().all(is_removed);
        let mut all = Vec::new();
        for flat in flats.filter(|&flat| is_only_removed || !is_removed(flat)) {
            let Some((side, number, pieces)) = surface::pieces_at(rows, flat, side) else { continue };
            let text = sheet.text(side).line(number);
            let parts = (0..pieces.len()).filter_map(|row| self.range_in(rows, flat, row));
            all.extend(parts.map(|part| text.get(part).unwrap_or("").to_owned()));
        }
        all
    }
}

impl Pane {
    /// The column that is selected, if one is.
    pub fn columns(&self) -> Option<&Columns> {
        self.columns.as_ref().filter(|columns| self.selection == Some(columns.own))
    }

    /// What is copied of it. `None` when nothing but empty places is in it.
    pub(super) fn copied_columns(&self) -> Option<String> {
        let parts = self.columns()?.text(&self.shown.as_ref()?.rows);
        parts.iter().any(|part| !part.is_empty()).then(|| parts.join("\r\n"))
    }

    fn corner_of(&self, place: Place, side: Option<Side>) -> Option<Corner> {
        let rows = &self.shown.as_ref()?.rows;
        let (side, number, pieces) = surface::pieces_at(rows, place.flat, side)?;
        let text = rows.sheet.text(side).line(number);
        let row = pieces.find(place.byte as usize);
        let before = pieces.range(text, row).start..place.byte as usize;
        let column = pieces.indent(row) + line::columns_in(text, before, rows.sheet.tab);
        Some(Corner { flat: place.flat, row, column })
    }

    fn set_columns(&mut self, from: Corner, to: Corner, side: Option<Side>, cx: &mut Context<Self>) {
        let own = Selection { side, ..Selection::default() };
        let mut columns = Columns { from, to, own };
        let Some(rows) = self.shown.as_ref().map(|shown| &shown.rows) else { return };
        // The caret is at the moving corner, or at the end of its line.
        let caret = Columns { from: to, ..columns }.range_in(rows, to.flat, to.row);
        let byte = caret.map(|range| range.start).or_else(|| {
            let (side, number, pieces) = surface::pieces_at(rows, to.flat, side)?;
            Some(pieces.range(rows.sheet.text(side).line(number), to.row).end)
        });
        let head = Place { flat: to.flat, byte: byte.unwrap_or(0) as u32 };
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
