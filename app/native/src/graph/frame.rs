//! One frame of the list: where everything is that can be seen, and what is
//! under the mouse.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{px, Bounds, Pixels, Point, RenderImage, ShapedLine, SharedString};
use gud_graph::geometry::{row_top, Columns, Scale, ROW_HEIGHT};
use gud_graph::paint::GraphPaint;
use gud_graph::GraphModel;

use super::drag::Label;
use super::rows::{Chip, Row, RowText, REFS_PAD};
use super::scroll::Extent;
use crate::ui::SCROLLBAR;

/// The height of a label, in the middle of its row.
pub const CHIP_HEIGHT: Pixels = px(20.);

/// Of authors, by the number they have in the history.
pub type Pictures = Vec<(u32, Arc<RenderImage>)>;

#[derive(Default)]
pub struct Frame {
    /// The list, without the heading above it.
    pub bounds: Bounds<Pixels>,
    pub columns: Option<Columns>,
    pub scale: Option<Scale>,
    /// How far the lanes can be panned.
    pub max_pan: f64,
    pub pan: f64,
    pub extent: Extent,
    /// Whole pixels of the screen, so that text and lines move together.
    pub top: f64,
    pub has_changes: bool,
    pub commits: Range<u32>,
    pub rows: Vec<(Row, Rc<RowText>)>,
    pub band: GraphPaint,
    pub pictures: Pictures,
    /// All labels of the row the mouse is on.
    pub unfolded: Option<(Row, Vec<Chip>)>,
    pub loading: Option<ShapedLine>,
    pub selected: Option<Row>,
    pub hover: Option<Under>,
    /// The label that is dragged, and the commit it is above.
    pub dragged: Option<Label>,
    pub drop_row: Option<Row>,
}

/// What is under the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Under {
    pub row: Row,
    pub part: Part,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Text,
    Band,
    /// The column of the labels, or between two of them.
    Refs,
    /// One label, by its place among those that are shown.
    Chip(usize),
}

impl Under {
    pub fn is_in_refs(self) -> bool {
        matches!(self.part, Part::Refs | Part::Chip(_))
    }
}

impl Frame {
    pub fn columns(&self) -> Columns {
        self.columns.unwrap_or(Columns { refs: 0., band: 0. })
    }

    /// Without the scrollbar.
    pub fn width(&self) -> Pixels {
        let bar = if self.extent.is_scrolled() { SCROLLBAR } else { px(0.) };
        self.bounds.size.width - bar
    }

    pub fn row_bounds(&self, row: Row) -> Bounds<Pixels> {
        let top = match row {
            Row::Changes => -self.top,
            Row::Commit(row) => row_top(row, self.has_changes, self.top),
        };
        let origin = self.bounds.origin + gpui::point(px(0.), px(top as f32));
        Bounds::new(origin, gpui::size(self.width(), px(ROW_HEIGHT as f32)))
    }

    pub fn chip_bounds(&self, row: Row, chip: &Chip) -> Bounds<Pixels> {
        let row = self.row_bounds(row);
        let top = row.top() + (row.size.height - CHIP_HEIGHT) / 2.;
        Bounds::new(gpui::point(row.left() + chip.left, top), gpui::size(chip.width, CHIP_HEIGHT))
    }

    pub fn band_bounds(&self) -> Bounds<Pixels> {
        let Columns { refs, band } = self.columns();
        let origin = self.bounds.origin + gpui::point(px(refs as f32), px(0.));
        Bounds::new(origin, gpui::size(px(band as f32), self.bounds.size.height))
    }

    /// The labels as they are drawn in a row.
    pub fn chips(&self, row: Row) -> &[Chip] {
        if let Some((_, chips)) = self.unfolded.as_ref().filter(|(unfolded, _)| *unfolded == row) {
            return chips;
        }
        let found = self.rows.iter().find(|(other, _)| *other == row);
        found.map_or(&[], |(_, text)| &text.chips)
    }

    /// The name of what is under the mouse, when the end of it is not shown,
    /// and where that is.
    pub fn cut_text(&self) -> Option<(Bounds<Pixels>, SharedString)> {
        let Under { row, part } = self.hover?;
        match part {
            Part::Chip(at) => {
                let chip = self.chips(row).get(at).filter(|chip| chip.is_cut)?;
                Some((self.chip_bounds(row, chip), chip.name.clone()))
            }
            Part::Text => {
                let (_, text) = self.rows.iter().find(|(other, _)| *other == row)?;
                let (whole, bounds) = (text.whole.clone()?, self.row_bounds(row));
                let columns = self.columns();
                let left = bounds.left() + px((columns.refs + columns.band) as f32 + 8.);
                let size = gpui::size(text.subject.width(), bounds.size.height);
                Some((Bounds::new(gpui::point(left, bounds.top()), size), whole))
            }
            Part::Refs | Part::Band => None,
        }
    }

    /// All that a row says, for screen readers.
    pub fn name(&self, row: Row, model: &GraphModel) -> String {
        let Row::Commit(number) = row else {
            let text = self.rows.iter().find(|(other, _)| *other == row);
            return text.map(|(_, text)| text.subject.text.to_string()).unwrap_or_default();
        };
        let Some(commit) = model.commit(number) else { return String::new() };
        let refs = model.refs(number).into_iter().flat_map(|refs| refs.shown());
        let mut parts = vec![commit.subject.to_owned(), commit.author.name.to_string()];
        parts.extend(refs.map(|r| r.name.to_string()));
        parts.join(", ")
    }

    pub fn is_on_scrollbar(&self, at: Point<Pixels>) -> bool {
        self.extent.is_scrolled() && self.bounds.contains(&at) && at.x >= self.bounds.left() + self.width()
    }

    /// `len` is how many commits there are.
    pub fn under(&self, at: Point<Pixels>, len: u32) -> Option<Under> {
        if !self.bounds.contains(&at) || self.is_on_scrollbar(at) {
            return None;
        }
        let index = ((f64::from(at.y - self.bounds.top()) + self.top) / ROW_HEIGHT).floor().max(0.) as u32;
        let row = match index.checked_sub(u32::from(self.has_changes)) {
            None => Row::Changes,
            Some(row) if row < len => Row::Commit(row),
            Some(_) => return None,
        };
        let x = at.x - self.bounds.left();
        let chips = self.chips(row);
        let chip = chips.iter().position(|chip| self.chip_bounds(row, chip).contains(&at));
        let is_unfolded = self.unfolded.as_ref().is_some_and(|(unfolded, _)| *unfolded == row);
        // The mouse may go from one label to the next without folding them.
        let refs = px(self.columns().refs as f32);
        let end =
            chips.last().filter(|_| is_unfolded).map_or(refs, |last| (last.right() + REFS_PAD).max(refs));
        let band = refs + px(self.columns().band as f32);
        let part = match chip {
            Some(chip) => Part::Chip(chip),
            None if x < end => Part::Refs,
            None if x < band => Part::Band,
            None => Part::Text,
        };
        Some(Under { row, part })
    }
}
