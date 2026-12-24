//! Where things are in the terminal: from the mouse to a cell, and the
//! scrollbar.

use std::ops::Range;

use gpui::{point, px, size, Bounds, Pixels, Point, Size};
use gud_screen::{Size as Cells, Spot};

/// Always kept free at the right for the scrollbar, as xterm.js does.
pub(super) const BAR: Pixels = px(14.);
const SMALLEST_THUMB: Pixels = px(20.);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    pub bounds: Bounds<Pixels>,
    pub cell: Size<Pixels>,
}

impl Place {
    /// What fits; `None` while there is no room at all, and then the shell keeps
    /// the size it has.
    pub(super) fn cells(&self) -> Option<Cells> {
        let columns = (self.bounds.size.width - BAR) / self.cell.width;
        let rows = self.bounds.size.height / self.cell.height;
        if columns < 1. || rows < 1. {
            return None;
        }
        Some(Cells { columns: (columns as u16).max(2), rows: (rows as u16).max(2) })
    }

    pub(super) fn corner(&self, row: usize, column: usize) -> Point<Pixels> {
        self.bounds.origin + point(self.cell.width * column as f32, self.cell.height * row as f32)
    }

    pub(super) fn area(&self, row: usize, columns: Range<usize>) -> Bounds<Pixels> {
        let (start, end) = (self.corner(row, columns.start), self.corner(row + 1, columns.end));
        Bounds::from_corners(start, end)
    }

    pub(super) fn spot(&self, at: Point<Pixels>) -> Spot {
        let column = ((at.x - self.bounds.left()) / self.cell.width).max(0.);
        let row = (at.y - self.bounds.top()) / self.cell.height;
        Spot { row: row.floor() as i32, column: column as u16, right_half: column.fract() >= 0.5 }
    }

    /// The closest point on a text of this size. Programs know no other places,
    /// and still have to hear of a button that goes up beside it.
    pub(super) fn within(&self, at: Point<Pixels>, columns: usize, rows: usize) -> Point<Pixels> {
        let from = at - self.bounds.origin;
        let end = point(self.cell.width * columns as f32, self.cell.height * rows as f32);
        let near = |from: Pixels, end: Pixels| from.min(end - px(1.)).max(px(0.));
        self.bounds.origin + point(near(from.x, end.x), near(from.y, end.y))
    }

    /// The same as [`Self::spot`] in pixels from the corner of the text, never
    /// negative.
    pub(super) fn pixel(&self, at: Point<Pixels>) -> (u32, u32) {
        let from = at - self.bounds.origin;
        (f32::from(from.x) as u32, f32::from(from.y) as u32)
    }

    /// How far `at` is above, as a negative number, or below the text.
    pub(super) fn outside(&self, at: Point<Pixels>) -> f32 {
        let (top, bottom) = (self.bounds.top(), self.bounds.bottom());
        if at.y < top {
            (at.y - top).into()
        } else if at.y > bottom {
            (at.y - bottom).into()
        } else {
            0.
        }
    }
}

/// The scrollbar over `track`, for `rows` that are visible and `history` lines
/// above them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bar {
    track: Bounds<Pixels>,
    rows: usize,
    history: usize,
}

impl Bar {
    pub(super) fn new(place: &Place, rows: usize, history: usize) -> Option<Self> {
        // As high as the text, not as the room for it.
        let corner = point(place.bounds.right() - BAR, place.bounds.top());
        let track = Bounds::new(corner, size(BAR, place.cell.height * rows as f32));
        (history > 0 && rows > 0).then_some(Self { track, rows, history })
    }

    fn length(&self) -> Pixels {
        let whole = self.track.size.height;
        (whole * (self.rows as f32 / (self.rows + self.history) as f32)).max(SMALLEST_THUMB).min(whole)
    }

    /// `offset` lines are below what is visible.
    pub(super) fn thumb(&self, offset: usize) -> Bounds<Pixels> {
        let above = self.history.saturating_sub(offset) as f32 / self.history as f32;
        let top = (self.track.size.height - self.length()) * above;
        Bounds::new(self.track.origin + point(px(0.), top), size(BAR, self.length()))
    }

    pub(super) fn has(&self, at: Point<Pixels>) -> bool {
        self.track.contains(&at)
    }

    /// The lines that are below when the top of the thumb is at `top`.
    pub(super) fn offset(&self, top: Pixels) -> usize {
        let room = self.track.size.height - self.length();
        if room <= px(0.) {
            return 0;
        }
        let above = ((top - self.track.top()) / room).clamp(0., 1.);
        self.history - (above * self.history as f32).round() as usize
    }

    /// Where the thumb is held after a press at `at`: a press beside it brings
    /// its middle there.
    pub(super) fn grab(&self, at: Point<Pixels>, offset: usize) -> Pixels {
        let thumb = self.thumb(offset);
        if thumb.contains(&at) {
            at.y - thumb.top()
        } else {
            thumb.size.height / 2.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(width: f32, height: f32) -> Place {
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(width), px(height)));
        Place { bounds, cell: size(px(7.), px(15.)) }
    }

    #[test]
    fn whole_cells_fit_beside_the_scrollbar() {
        let cells = |width, height| place(width, height).cells().map(|cells| (cells.columns, cells.rows));
        assert_eq!(cells(14. + 7. * 80., 15. * 24.), Some((80, 24)));
        assert_eq!(cells(13. + 7. * 80., 15. * 24. - 1.), Some((79, 23)));
        assert_eq!(cells(22., 16.), Some((2, 2)), "no shell can do with less");
        assert_eq!((cells(10., 300.), cells(300., 10.), cells(0., 0.)), (None, None, None));
    }

    #[test]
    fn the_mouse_is_on_a_cell() {
        let place = place(574., 360.);
        let at = |x: f32, y: f32| {
            let spot = place.spot(point(px(x), px(y)));
            (spot.row, spot.column, spot.right_half)
        };
        assert_eq!(at(100., 50.), (0, 0, false));
        assert_eq!(at(104., 65.), (1, 0, true));
        assert_eq!(at(107., 64.), (0, 1, false));
        assert_eq!(at(20., 49.), (-1, 0, false));
        assert_eq!(place.outside(point(px(0.), px(40.))), -10.);
        assert_eq!(place.outside(point(px(0.), px(60.))), 0.);
        assert_eq!(place.outside(point(px(0.), px(430.))), 20.);
        assert_eq!(place.pixel(point(px(20.), px(60.5))), (0, 10));
    }

    #[test]
    fn a_program_is_told_a_place_on_the_text() {
        let place = place(574., 360.);
        let at = |x: f32, y: f32| {
            let near = place.within(point(px(x), px(y)), 80, 24);
            let spot = place.spot(near);
            ((spot.column, spot.row), place.pixel(near))
        };
        assert_eq!(at(108., 66.), ((1, 1), (8, 16)));
        assert_eq!(at(-5., -900.), ((0, 0), (0, 0)));
        assert_eq!(at(9999., 9999.), ((79, 23), (559, 359)));
        // On the scrollbar, and below the last row.
        assert_eq!(at(670., 60.), ((79, 0), (559, 10)));
        let nothing = place.within(point(px(300.), px(300.)), 0, 0);
        assert_eq!(nothing, place.bounds.origin);
    }

    #[test]
    fn the_scrollbar_leads_to_every_line() {
        let place = place(574., 360.);
        assert_eq!(Bar::new(&place, 24, 0), None);
        let bar = Bar::new(&place, 24, 10_000).unwrap();
        assert_eq!(bar.thumb(0).size.height, SMALLEST_THUMB);
        assert_eq!((bar.thumb(0).bottom(), bar.thumb(10_000).top()), (place.bounds.bottom(), px(50.)));
        for offset in [0, 1, 4_321, 10_000] {
            assert!(bar.offset(bar.thumb(offset).top()).abs_diff(offset) <= 1, "{offset}");
        }
        assert_eq!((bar.offset(px(-99.)), bar.offset(px(9999.))), (10_000, 0));

        // Held where it was pressed, or by its middle.
        let thumb = bar.thumb(5_000);
        let at = |y| point(thumb.left() + px(3.), y);
        assert_eq!(bar.grab(at(thumb.top() + px(4.)), 5_000), px(4.));
        assert_eq!(bar.grab(at(px(60.)), 5_000), px(10.));
        assert!(bar.has(at(px(60.))) && !bar.has(point(px(100.), px(60.))));

        let half = Bar::new(&place, 24, 24).unwrap();
        assert_eq!(half.thumb(0).size.height, px(180.));
    }
}
