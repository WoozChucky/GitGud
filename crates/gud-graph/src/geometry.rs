//! Measures of the graph: lanes, columns and rows. All values are logical
//! pixels, in `f64`, because a million rows are too tall for exact `f32`.
//!
//! The web interface has the same numbers in `features/graph/layout.ts`, except
//! that it has no pictures when they would get smaller than [`AVATAR_MIN`].

use std::ops::Range;

pub const ROW_HEIGHT: f64 = 28.0;
pub const AVATAR_RING: f64 = 2.0;
/// Room left and right of the lanes.
const PAD: f64 = 8.0;
/// At full width an avatar clears its neighbours; at the least, lines and dots
/// can still be told apart.
const LANE_MAX: f64 = 26.0;
const LANE_MIN: f64 = 9.0;
const AVATAR_MAX: f64 = 10.0;
/// Even at the least pitch this and its ring leave the lines beside it alone.
pub const AVATAR_MIN: f64 = 6.0;

pub const REF_MIN: f64 = 60.0;
pub const BAND_MIN: f64 = 60.0;
pub const MESSAGE_MIN: f64 = 80.0;
/// A message column below this has no room for author and time.
const MESSAGE_FULL: f64 = 260.0;

/// How lanes are drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// From one lane to the next.
    pub pitch: f64,
    /// Radius of a commit.
    pub dot: f64,
    /// Radius of a picture.
    pub avatar: f64,
}

/// Squeezes the lanes into the column, so a busy history gets denser instead
/// of being cut off. Only below the least pitch does the graph need panning.
/// Pictures get smaller but stay, because busy lanes far down also squeeze the
/// ones in view.
pub fn fit_lanes(lanes: u32, band: f64) -> Scale {
    let pitch = ((band - 2.0 * PAD) / f64::from(lanes.max(1))).clamp(LANE_MIN, LANE_MAX);
    Scale {
        pitch,
        dot: (pitch / 2.0 - 1.0).min(4.0),
        avatar: (pitch / 2.0 - AVATAR_RING - 0.5).clamp(AVATAR_MIN, AVATAR_MAX),
    }
}

/// Width of all lanes at a pitch.
pub fn graph_width(lanes: u32, pitch: f64) -> f64 {
    2.0 * PAD + f64::from(lanes) * pitch
}

/// Width at which nothing is squeezed.
pub fn wanted_width(lanes: u32) -> f64 {
    graph_width(lanes, LANE_MAX)
}

/// Middle of a lane, without panning.
pub fn lane_x(lane: u32, pitch: f64) -> f64 {
    PAD + (f64::from(lane) + 0.5) * pitch
}

/// How far lanes that do not fit can be panned. Rounding the column leaves a
/// trace of a pixel, which counts as nothing.
pub fn max_pan(lanes: u32, pitch: f64, band: f64) -> f64 {
    let hidden = graph_width(lanes, pitch) - band;
    if hidden < 0.5 {
        0.0
    } else {
        hidden
    }
}

/// Widths of the first two columns; the message gets the rest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Columns {
    pub refs: f64,
    pub band: f64,
}

impl Columns {
    /// Remembered widths, unless they make no sense.
    pub fn saved(refs: f64, band: f64) -> Option<Self> {
        (refs >= REF_MIN && band >= BAND_MIN && refs.is_finite() && band.is_finite())
            .then_some(Self { refs, band })
    }

    /// Whether the message is too narrow to show author and time as well.
    pub fn narrow(&self, available: f64) -> bool {
        available > 0.0 && available - self.refs - self.band < MESSAGE_FULL
    }
}

/// The least wins when both limits cannot be kept.
fn clamp_round(value: f64, min: f64, max: f64) -> f64 {
    value.min(max.max(min)).max(min).round()
}

/// Column widths for the space available, without the scrollbar. `wanted`
/// shows the graph at full size, which it gets for up to a third of the pane. A
/// saved preference is only clamped for display, so it returns when the window
/// grows again.
pub fn fit_columns(available: f64, wanted: f64, saved: Option<Columns>) -> Columns {
    let mut columns = saved.unwrap_or_else(|| Columns {
        refs: 140.0,
        band: clamp_round(wanted, 96.0, (available / 3.0).max(260.0)),
    });
    if available <= 0.0 {
        return columns;
    }
    if saved.is_none() && available < columns.refs + columns.band + 180.0 {
        columns.refs = 84.0;
        columns.band = columns.band.min(available - columns.refs - 180.0).max(BAND_MIN);
    }
    let refs = clamp_round(columns.refs, REF_MIN, available - BAND_MIN - MESSAGE_MIN);
    Columns { refs, band: clamp_round(columns.band, BAND_MIN, available - refs - MESSAGE_MIN) }
}

/// Rows above the first commit: the one for uncommitted changes, or none.
fn offset(changes: bool) -> f64 {
    f64::from(u8::from(changes))
}

/// Top of a commit's row in the view.
pub fn row_top(row: u32, changes: bool, scroll: f64) -> f64 {
    (f64::from(row) + offset(changes)) * ROW_HEIGHT - scroll
}

/// Middle of a commit's row in the view.
pub fn row_middle(row: u32, changes: bool, scroll: f64) -> f64 {
    row_top(row, changes, scroll) + ROW_HEIGHT / 2.0
}

/// Commits to draw: the visible ones and one more on each side, whose lines
/// bend into the view.
pub fn visible_rows(scroll: f64, height: f64, changes: bool, len: u32) -> Range<u32> {
    let first = (scroll / ROW_HEIGHT).floor() - offset(changes) - 1.0;
    let last = ((scroll + height) / ROW_HEIGHT).ceil() - offset(changes) + 1.0;
    // Casting cuts off what is below 0.
    let end = ((last + 1.0) as u32).min(len);
    (first as u32).min(end)..end
}

/// How many commits the web interface would have wanted to have loaded for this
/// view, for [`GraphModel::lanes_for`](crate::GraphModel::lanes_for): it loads
/// more when less than four rows are left below.
pub fn rows_reached(scroll: f64, height: f64, changes: bool) -> u32 {
    ((scroll + height) / ROW_HEIGHT + 4.0 - offset(changes)).floor() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lanes, then the band at 620, 900 and 1240, then pitch, dot, avatar and
    /// panning at 900.
    #[test]
    fn columns_and_lanes_have_the_widths_of_the_web_interface() {
        let table = [
            (1, [96, 96, 96], 26.0, 4.0, 10.0, 0.0),
            (5, [146, 146, 146], 26.0, 4.0, 10.0, 0.0),
            (10, [260, 276, 276], 26.0, 4.0, 10.0, 0.0),
            (12, [260, 300, 328], 23.667, 4.0, 9.333, 0.0),
            (14, [260, 300, 380], 20.286, 4.0, 7.643, 0.0),
            (16, [260, 300, 413], 17.75, 4.0, 6.375, 0.0),
            (18, [260, 300, 413], 15.778, 4.0, 6.0, 0.0),
            (30, [260, 300, 413], 9.467, 3.733, 6.0, 0.0),
            (40, [260, 300, 413], 9.0, 3.5, 6.0, 76.0),
            (100, [260, 300, 413], 9.0, 3.5, 6.0, 616.0),
        ];
        for (lanes, bands, pitch, dot, avatar, pan) in table {
            for (available, band) in [620.0, 900.0, 1240.0].into_iter().zip(bands) {
                let columns = fit_columns(available, wanted_width(lanes), None);
                assert_eq!(columns, Columns { refs: 140.0, band: f64::from(band) }, "{lanes} at {available}");
            }
            let band = f64::from(bands[1]);
            let scale = fit_lanes(lanes, band);
            for (is, should) in [(scale.pitch, pitch), (scale.dot, dot), (scale.avatar, avatar)] {
                assert!((is - should).abs() < 0.001, "{lanes}: {scale:?}");
            }
            assert_eq!(max_pan(lanes, scale.pitch, band), pan, "{lanes}");
        }
    }

    #[test]
    fn less_than_half_a_pixel_is_nothing_to_pan() {
        for (band, pan) in [(376.0, 0.0), (375.75, 0.0), (375.5, 0.5), (375.0, 1.0), (400.0, 0.0)] {
            assert_eq!(max_pan(40, fit_lanes(40, band).pitch, band), pan, "{band}");
        }
        // The lanes that fit exactly before the column is rounded.
        assert_eq!(max_pan(12, fit_lanes(12, 299.7).pitch, 299.7_f64.floor() + 0.5), 0.0);
    }

    #[test]
    fn columns_leave_room_for_the_message_in_any_window() {
        for available in [300.0, 500.0, 900.0, 2000.0] {
            for saved in [None, Columns::saved(900.0, 900.0)] {
                let Columns { refs, band } = fit_columns(available, 1200.0, saved);
                assert!(refs >= REF_MIN && band >= BAND_MIN);
                assert!(refs + band <= available - MESSAGE_MIN, "{refs} {band} of {available}");
            }
        }
        // Narrower than all minimums: they win.
        assert_eq!(fit_columns(100.0, 500.0, None), Columns { refs: 60.0, band: 60.0 });
        // Before the first layout the widths are not squeezed.
        assert_eq!(
            fit_columns(0.0, 500.0, Columns::saved(200.0, 150.0)),
            Columns { refs: 200.0, band: 150.0 }
        );
    }

    #[test]
    fn saved_widths_return_when_the_window_grows() {
        let saved = Columns::saved(200.0, 400.0);
        assert_eq!(fit_columns(500.0, 100.0, saved), Columns { refs: 200.0, band: 220.0 });
        assert_eq!(fit_columns(900.0, 100.0, saved), Columns { refs: 200.0, band: 400.0 });
        for (refs, band) in [(-5.0, 100.0), (100.0, 59.0), (f64::NAN, 100.0), (100.0, f64::INFINITY)] {
            assert_eq!(Columns::saved(refs, band), None);
        }
    }

    #[test]
    fn author_and_time_need_room() {
        let columns = Columns { refs: 140.0, band: 100.0 };
        assert!(columns.narrow(499.0) && !columns.narrow(500.0) && !columns.narrow(0.0));
    }

    #[test]
    fn lanes_get_narrower_instead_of_being_cut_off() {
        for lanes in [1, 4, 9, 15, 26] {
            let Scale { pitch, .. } = fit_lanes(lanes, 260.0);
            assert!(graph_width(lanes, pitch) <= 260.0 && lane_x(lanes - 1, pitch) < 260.0);
        }
        let full = fit_lanes(9, 260.0);
        assert_eq!((full.pitch, full.avatar), (26.0, 10.0));
    }

    #[test]
    fn pictures_stay_and_leave_the_lines_beside_them_alone() {
        let line = f64::from(crate::paint::LINE_WIDTH) / 2.0;
        for (lanes, band) in (1..80).flat_map(|lanes| [60.0, 150.0, 260.0].map(|band| (lanes, band))) {
            let Scale { pitch, dot, avatar } = fit_lanes(lanes, band);
            assert!(2.0 * dot < pitch && dot >= 3.0, "{lanes} in {band}");
            assert!(avatar >= AVATAR_MIN && avatar + AVATAR_RING < pitch - line, "{lanes} in {band}");
        }
    }

    #[test]
    fn rows_are_exact_a_million_rows_down() {
        let scroll = 1_000_000.0 * ROW_HEIGHT + 0.25;
        assert_eq!(row_top(1_000_000, false, scroll), -0.25);
        assert_eq!(row_middle(1_000_000, true, scroll), 41.75);
        assert_eq!(visible_rows(scroll, 280.0, false, 2_000_000), 999_999..1_000_013);
        assert_eq!(visible_rows(scroll, 280.0, true, 2_000_000), 999_998..1_000_012);
    }

    #[test]
    fn only_existing_rows_are_visible() {
        assert_eq!(visible_rows(0.0, 280.0, false, 5), 0..5);
        assert_eq!(visible_rows(0.0, 280.0, true, 100), 0..11);
        assert_eq!(visible_rows(0.0, 280.0, true, 0), 0..0);
        // Scrolled past the end, as while the history gets shorter.
        assert_eq!(visible_rows(9000.0, 280.0, false, 5), 5..5);
    }

    #[test]
    fn four_rows_before_the_end_count_as_reached() {
        // 500 rows are 14,000 px; the web loads more from 13,888 on.
        assert_eq!(rows_reached(13_388.0, 500.0, false), 500);
        assert_eq!(rows_reached(13_387.0, 500.0, false), 499);
        assert_eq!(rows_reached(13_388.0, 500.0, true), 499);
    }
}
