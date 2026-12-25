//! Blocks of a whole file that are folded: their first line stays, and says how
//! much is behind it. The keys are those of Monaco.

use std::ops::Range;

use gpui::{Context, Window};
use gud_diff::Side;

use super::motion::Step;
use super::pane::Pane;
use super::sheet::{Arranged, Kind, Place, ROW};

/// So many lines stay at the top at most, as in Monaco.
const STUCK: usize = 5;

/// What is folded or shown again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    /// The innermost block of the caret that is open.
    Close,
    /// The block of the caret, if it is folded.
    Open,
    Toggle,
    /// The block of the caret and all in it.
    CloseWithin,
    OpenWithin,
    CloseAll,
    OpenAll,
    /// All that are so deep, counted from 1, but not those around the caret.
    Level(u32),
}

/// What Ctrl+K and then Ctrl and this key do.
pub fn after_chord(key: &str) -> Option<Fold> {
    Some(match key {
        "l" => Fold::Toggle,
        "[" => Fold::CloseWithin,
        "]" => Fold::OpenWithin,
        "0" => Fold::CloseAll,
        "j" => Fold::OpenAll,
        _ => return key.parse().ok().filter(|level| (1..=7).contains(level)).map(Fold::Level),
    })
}

impl Arranged {
    /// The block that begins with a line, and whether it is folded.
    pub fn fold_at(&self, line: u32) -> Option<(u32, bool)> {
        if !matches!(self.sheet.kind, Kind::File) {
            return None;
        }
        let block = self.sheet.blocks(Side::New).at(line)?;
        Some((block, self.folded.contains(&block)))
    }

    /// The lines that are folded away right below one that is seen.
    pub fn hidden_below(&self, line: u32) -> Option<Range<u32>> {
        let at = self.hidden.binary_search_by_key(&(line + 1), |range| range.start).ok()?;
        self.hidden.get(at).cloned()
    }

    /// The folded lines that a line is among.
    pub fn hidden_around(&self, line: u32) -> Option<Range<u32>> {
        let after = self.hidden.partition_point(|range| range.end <= line);
        self.hidden.get(after).filter(|range| range.contains(&line)).cloned()
    }

    /// Finds out what is hidden by what is folded.
    pub(super) fn hide(&mut self) {
        self.hidden.clear();
        let blocks = self.sheet.blocks(Side::New);
        for block in self.folded.iter().filter_map(|&n| blocks.get(n)) {
            // Those within others come after them.
            if self.hidden.last().is_none_or(|last| last.end <= block.first) {
                self.hidden.push(block.first + 1..block.last + 1);
            }
        }
    }

    pub(super) fn fold(&mut self, what: Fold, line: u32) {
        let sheet = self.sheet.clone();
        let blocks = sheet.blocks(Side::New);
        let all = 0..blocks.all().len() as u32;
        let path = blocks.path(line);
        // The one that hides the line, as what is selected stays where it is.
        let hiding = path.iter().copied().find(|n| self.folded.contains(n));
        let own = hiding.or(path.last().copied());
        match what {
            Fold::Close => {
                let open = path.iter().rev().find(|n| !self.folded.contains(n));
                self.folded.extend(open);
            }
            Fold::Open => drop(own.map(|own| self.folded.remove(&own))),
            Fold::Toggle => {
                if let Some(own) = own {
                    self.toggle(own, false);
                }
            }
            Fold::CloseWithin => {
                self.folded
                    .extend(own.into_iter().flat_map(|own| std::iter::once(own).chain(blocks.within(own))));
            }
            Fold::OpenWithin => {
                if let Some(own) = own {
                    self.folded.retain(|n| *n != own && !blocks.within(own).contains(n));
                }
            }
            Fold::CloseAll => self.folded.extend(all),
            Fold::OpenAll => self.folded.clear(),
            Fold::Level(level) => {
                let is_it = |n: &u32| blocks.get(*n).is_some_and(|block| block.depth + 1 == level);
                self.folded.extend(all.filter(|n| is_it(n) && !path.contains(n)));
            }
        }
    }

    /// Folds or opens a block, alone or with all in it.
    pub(super) fn toggle(&mut self, block: u32, with_all: bool) {
        let is_folded = self.folded.contains(&block);
        let within = self.sheet.blocks(Side::New).within(block);
        let which = std::iter::once(block).chain(within.filter(|_| with_all));
        for n in which {
            if is_folded {
                self.folded.remove(&n);
            } else {
                self.folded.insert(n);
            }
        }
    }

    /// Opens whatever hides a line.
    pub(super) fn open_to(&mut self, line: u32) {
        let sheet = self.sheet.clone();
        let blocks = sheet.blocks(Side::New);
        for n in blocks.path(line) {
            if blocks.get(n).is_some_and(|block| block.first < line) {
                self.folded.remove(&n);
            }
        }
    }
}

impl Pane {
    pub fn can_fold(&self) -> bool {
        self.sheet().is_some_and(|sheet| {
            matches!(sheet.kind, Kind::File) && !sheet.blocks(Side::New).all().is_empty()
        })
    }

    /// Folds what the keys or the menu say, at the caret.
    pub fn fold(&mut self, what: Fold, cx: &mut Context<Self>) {
        let line = self.selection.map_or(0, |selection| selection.head.flat);
        self.folding(cx, |rows| rows.fold(what, line));
    }

    pub fn toggle_fold(&mut self, block: u32, with_all: bool, cx: &mut Context<Self>) {
        self.folding(cx, |rows| rows.toggle(block, with_all));
    }

    /// What was pressed is gone afterwards, so the focus goes to the text.
    pub fn open_fold(&mut self, block: u32, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&gpui::Focusable::focus_handle(self, cx), cx);
        self.toggle_fold(block, false, cx);
    }

    /// To the first letter of a line that stayed at the top.
    pub fn go_to_head(&mut self, line: u32, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&gpui::Focusable::focus_handle(self, cx), cx);
        let Some(text) = self.sheet().map(|sheet| sheet.at(line, None)) else { return };
        let byte = (text.len() - text.trim_start().len()) as u32;
        let place = Place { flat: line, byte };
        self.go_to(place..place, None, cx);
    }

    /// Whatever is at the top stays there. A caret in what is hidden goes to
    /// the line that stays for it.
    fn folding(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Arranged)) {
        let (top, (x, y)) = (self.top(), self.scroll.at());
        let has_columns = self.columns().is_some();
        let Some(shown) = self.shown.as_mut().filter(|shown| matches!(shown.rows.sheet.kind, Kind::File))
        else {
            return;
        };
        let rows = &mut shown.rows;
        let first = rows.at(y - top);
        let (line, into) = (rows.line_of(first), y - top - rows.top(first));
        change(rows);
        rows.arrange();
        if y > top {
            let into = if rows.hidden_around(line).is_some() { 0. } else { into };
            self.scroll.put(x, rows.top(rows.row_of(line)) + into + top);
        }
        // What is selected stays so, also where it is not seen.
        if let Some(selection) = self.selection.as_mut().filter(|one| one.is_empty() && !has_columns) {
            if let Some(hidden) = rows.hidden_around(selection.head.flat) {
                let flat = hidden.start.saturating_sub(1);
                selection.head = Place { flat, byte: rows.sheet.at(flat, None).len() as u32 };
                selection.anchor = selection.head;
            }
        }
        cx.notify();
    }

    /// Where a step leads that would end in folded lines: beyond them, or back
    /// to the line above.
    pub(super) fn over_folds(&self, to: Place, step: Step) -> Place {
        let Some((rows, hidden)) =
            self.shown.as_ref().and_then(|shown| Some((&shown.rows, shown.rows.hidden_around(to.flat)?)))
        else {
            return to;
        };
        if matches!(step, Step::Right | Step::WordRight) && hidden.end < rows.sheet.len() {
            return Place { flat: hidden.end, byte: 0 };
        }
        let flat = hidden.start.saturating_sub(1);
        Place { flat, byte: rows.sheet.at(flat, None).len() as u32 }
    }

    /// How many lines can stay at the top: never more than a quarter of all.
    fn most_stuck(&self) -> usize {
        if !self.can_fold() {
            return 0;
        }
        let lines = f32::from(self.scroll.view().size.height) / ROW;
        ((lines / 4.) as usize).min(STUCK)
    }

    /// The room they may need, so that the caret does not go behind them.
    pub(super) fn room_for_stuck(&self) -> f64 {
        self.most_stuck() as f64 * f64::from(ROW)
    }

    /// The first lines of the blocks around what is at the top, and how far from
    /// there each is drawn. The last is pushed out by the end of its block.
    pub fn stuck(&self) -> Vec<(u32, f32)> {
        let mut all = Vec::new();
        let Some(rows) = self.shown.as_ref().map(|shown| &shown.rows) else { return all };
        let blocks = rows.sheet.blocks(Side::New);
        let y = self.scroll.at().1 - self.top();
        for n in 0..self.most_stuck() {
            // What it covers.
            let at = y + n as f64 * f64::from(ROW);
            if at < 0. {
                break;
            }
            let path = blocks.path(rows.line_of(rows.at(at)));
            let Some(block) = path.get(n).and_then(|&block| blocks.get(block)) else { break };
            if rows.top(rows.row_of(block.first)) >= at {
                break;
            }
            let end = rows.top(rows.row_of(block.last) + 1);
            let pushed = (end - at - f64::from(ROW)).min(0.);
            all.push((block.first, (n as f64 * f64::from(ROW) + pushed) as f32));
            if pushed < 0. {
                break;
            }
        }
        all
    }

    /// How many matches are in some lines of the list.
    pub fn found_in(&self, lines: Range<u32>, side: Option<Side>) -> usize {
        if !self.finder.is_marking() {
            return 0;
        }
        let (of, matches) = self.finder.marked();
        if of != side {
            return 0;
        }
        let before = |line: u32| matches.partition_point(|range| range.start.flat < line);
        before(lines.end).saturating_sub(before(lines.start))
    }
}
