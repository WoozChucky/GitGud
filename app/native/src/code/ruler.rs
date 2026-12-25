//! The strip over the scrollbar: where in the whole file something changed, was
//! found, and where the caret is. It is worked out when one of these changes,
//! or the height, and never while scrolling.

use std::ops::Range;

use gpui::{
    canvas, div, fill, point, prelude::*, px, rgb, rgba, size, Bounds, Context, Div, Hsla, MouseButton,
    MouseDownEvent, Pixels,
};
use gud_diff::Row;

use super::finder::Search;
use super::pane::Pane;
use super::sheet::{Arranged, Place};
use super::surface::{ADDED_FAR, CARET, CURRENT_MATCH, MATCH, REMOVED_FAR};

/// As wide as Monaco's.
const WIDTH: f32 = 14.;
/// Nothing is lower than this, or nobody would see it.
const LOWEST: usize = 2;
/// The shortest thumb of a scrollbar.
const THUMB: f32 = 48.;

/// What stands next to each other in the strip: a changed line is often both a
/// removed one and an added one at the same height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Removed,
    Added,
    Matches,
}

impl Lane {
    const ALL: [Self; 3] = [Self::Removed, Self::Added, Self::Matches];

    fn place(self) -> (f32, f32) {
        match self {
            Self::Removed => (0., 4.),
            Self::Added => (4., 4.),
            Self::Matches => (8., 6.),
        }
    }

    fn colour(self) -> Hsla {
        rgba(match self {
            Self::Removed => REMOVED_FAR,
            Self::Added => ADDED_FAR,
            Self::Matches => MATCH,
        })
        .into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RulerMark {
    pub lane: Lane,
    /// From the top of the strip.
    pub top: f32,
    pub height: f32,
}

/// How what scrolls fits into the strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    pub height: f32,
    /// What is above the first row.
    pub above: f64,
    /// The height of everything that scrolls. In less than the view, marks are
    /// beside their lines.
    pub content: f64,
}

impl Strip {
    /// The pixels that something is drawn in.
    fn dots(&self, from: f64, to: f64) -> Range<usize> {
        let scale = f64::from(self.height) / self.content.max(f64::from(self.height)).max(1.);
        let most = self.height.max(0.) as usize;
        let start = ((from + self.above) * scale) as usize;
        let end = (((to + self.above) * scale).round() as usize).max(start + LOWEST).min(most);
        start.min(end.saturating_sub(LOWEST))..end
    }
}

/// Goes through all rows once, and says of each what there is in it.
fn each(rows: &Arranged, search: Option<&Search>, mut of: impl FnMut([bool; 3], f64, f64)) {
    let (side, matches) = search.map_or((None, [].as_slice()), Search::marked);
    let mut matches = matches.iter().peekable();
    // The last line with something of the matches that have begun.
    let mut found = None;
    let mut top = 0.;
    for (row, height) in rows.all() {
        let last = rows.last_in(row, side);
        while let Some(range) = matches.next_if(|range| last.is_some_and(|last| range.start.flat <= last)) {
            found = found.max(Some(last_of(range)));
        }
        let first = rows.first_in(row, side);
        let is_found = first.is_some_and(|first| found.is_some_and(|found| found >= first));
        let (removed, added) = match row {
            Row::Removed { .. } => (true, false),
            Row::Added { .. } => (false, true),
            Row::Pair { old, new } => (old.is_some(), new.is_some()),
            Row::Context { .. } | Row::Hidden { .. } => (false, false),
        };
        let end = top + f64::from(height);
        if removed || added || is_found {
            of([removed, added, is_found], top, end);
        }
        top = end;
    }
}

fn last_of(range: &Range<Place>) -> u32 {
    // One that ends before the first character of a line has nothing of it.
    let is_above = range.end.byte == 0 && range.end.flat > range.start.flat;
    range.end.flat - u32::from(is_above)
}

/// What is drawn: neighbours are one mark, so there are never more than pixels.
pub fn marks(rows: &Arranged, search: Option<&Search>, strip: &Strip) -> Vec<RulerMark> {
    let empty = || vec![false; strip.height.max(0.) as usize];
    let mut dots = [empty(), empty(), empty()];
    each(rows, search, |is_in, from, to| {
        let range = strip.dots(from, to);
        for (dots, _) in dots.iter_mut().zip(is_in).filter(|(_, is_in)| *is_in) {
            dots.get_mut(range.clone()).unwrap_or_default().fill(true);
        }
    });
    let mut marks = Vec::new();
    for (lane, dots) in Lane::ALL.into_iter().zip(&dots) {
        let mut at = 0;
        for run in dots.chunk_by(|a, b| a == b) {
            if run.first() == Some(&true) {
                marks.push(RulerMark { lane, top: at as f32, height: run.len() as f32 });
            }
            at += run.len();
        }
    }
    marks
}

/// The row with something in it that is nearest to a place in the strip, if one
/// is drawn there: where it begins and ends.
pub fn nearest(rows: &Arranged, search: Option<&Search>, strip: &Strip, at: f32) -> Option<(f64, f64)> {
    let at = at.max(0.) as usize;
    let wanted = at as f64 / f64::from(strip.height) * strip.content.max(f64::from(strip.height));
    let away = |(from, to): (f64, f64)| ((from + to) / 2. + strip.above - wanted).abs();
    let mut best: Option<(f64, f64)> = None;
    each(rows, search, |_, from, to| {
        let is_near = strip.dots(from, to).contains(&at);
        if is_near && best.is_none_or(|best| away((from, to)) < away(best)) {
            best = Some((from, to));
        }
    });
    best
}

/// What the marks were worked out for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Made {
    rows: u64,
    search: Option<u64>,
    height: f32,
    above: f64,
}

/// The one line that stands out: that of the caret, or of the match that is
/// selected.
#[derive(Clone, Copy, Debug, PartialEq)]
struct One {
    flat: u32,
    is_match: bool,
}

#[derive(Default)]
pub struct Ruler {
    made: Option<Made>,
    marks: Vec<RulerMark>,
    strip: Option<Strip>,
    one: Option<(One, Range<usize>)>,
    /// How often something was worked out.
    #[cfg(test)]
    pub count: u32,
}

impl Ruler {
    #[cfg(test)]
    pub fn marks(&self) -> &[RulerMark] {
        &self.marks
    }

    /// Where the caret is drawn, or the match that is selected.
    #[cfg(test)]
    pub fn one(&self) -> Option<(bool, Range<usize>)> {
        self.one.as_ref().map(|(one, dots)| (one.is_match, dots.clone()))
    }
}

impl Pane {
    /// Runs before each picture, and most of the time finds nothing to do.
    pub(super) fn fit_ruler(&mut self) {
        let Some(shown) = &self.shown else {
            self.ruler = Ruler::default();
            return;
        };
        let (view, content) = (self.scroll.view().size, self.scroll.content());
        // The scrollbar ends above the one for the other direction.
        let below = if content.0 > f64::from(view.width) { crate::ui::SCROLLBAR_ROOM } else { px(0.) };
        let height = f32::from(view.height - below).max(0.).floor();
        let search = self.finder.is_marking().then_some(&self.finder);
        let made = Made { rows: shown.rows.id(), search: search.map(Search::id), height, above: self.top() };
        let ruler = &mut self.ruler;
        let is_new = ruler.made != Some(made);
        if is_new {
            let strip = Strip { height, above: made.above, content: content.1 };
            ruler.marks = marks(&shown.rows, search, &strip);
            (ruler.made, ruler.strip) = (Some(made), Some(strip));
        }
        let chosen = search.and_then(|search| search.chosen(self.selection));
        let has_caret = matches!(shown.rows.sheet.kind, super::sheet::Kind::Diff | super::sheet::Kind::File);
        let head = self.selection.map(|selection| selection.head.flat);
        let one = (chosen.is_some() || has_caret)
            .then(|| One { flat: head.unwrap_or(0), is_match: chosen.is_some() });
        if is_new || ruler.one.as_ref().map(|(one, _)| *one) != one {
            ruler.one = one.zip(ruler.strip).map(|(one, strip)| {
                let row = shown.rows.row_of(one.flat);
                (one, strip.dots(shown.rows.top(row), shown.rows.top(row + 1)))
            });
            #[cfg(test)]
            (ruler.count += 1);
        }
    }

    /// Whether something was there to go to. Otherwise the press is for the
    /// scrollbar, and so it is on its thumb.
    fn press_ruler(&mut self, at: Pixels, cx: &mut Context<Self>) -> bool {
        let (Some(shown), Some(strip)) = (&self.shown, self.ruler.strip) else { return false };
        let at = f32::from(at - self.scroll.view().top());
        let (x, y) = self.scroll.at();
        let height = f64::from(self.scroll.view().size.height);
        let content = self.scroll.content().1;
        if content <= height {
            return false;
        }
        let track = f64::from(strip.height);
        let thumb = (height / content * track).max(f64::from(THUMB)).min(track);
        let start = y / (content - height) * (track - thumb);
        if (start..start + thumb).contains(&f64::from(at)) {
            return false;
        }
        let search = self.finder.is_marking().then_some(&self.finder);
        let Some((from, to)) = nearest(&shown.rows, search, &strip, at) else { return false };
        self.scroll.set(x, (from + to) / 2. + self.top() - height / 2.);
        cx.notify();
        true
    }

    pub(super) fn render_ruler(&self, cx: &mut Context<Self>) -> Div {
        let pane = cx.entity();
        div()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(WIDTH))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if this.press_ruler(event.position.y, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds: Bounds<Pixels>, (), window, cx| {
                        let ruler = &pane.read(cx).ruler;
                        let mut quads = Vec::with_capacity(ruler.marks.len() + 1);
                        let mut add = |(left, width): (f32, f32), top: f32, height: f32, colour: Hsla| {
                            let at = bounds.origin + point(px(left), px(top));
                            quads.push(fill(Bounds::new(at, size(px(width), px(height))), colour));
                        };
                        for mark in &ruler.marks {
                            add(mark.lane.place(), mark.top, mark.height, mark.lane.colour());
                        }
                        if let Some((one, dots)) = &ruler.one {
                            let (top, height) = (dots.start as f32, dots.len() as f32);
                            match one.is_match {
                                true => add(Lane::Matches.place(), top, height, rgba(CURRENT_MATCH).into()),
                                false => add((0., WIDTH), top, LOWEST as f32, rgb(CARET).into()),
                            }
                        }
                        quads.into_iter().for_each(|quad| window.paint_quad(quad));
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    use gud_diff::{Layout, Side, Text};

    use super::super::sheet::Sheet;
    use super::*;

    /// So many lines, of which some are others.
    fn lines(count: u32, changed: &[u32], word: &str) -> String {
        let of = |n: &u32| if changed.contains(n) { word } else { "same" };
        (0..count).map(|n| format!("{} {n}\n", of(&n))).collect()
    }

    fn compare(old: &str, new: &str, layout: Layout) -> Arranged {
        let (old, new) = (Text::new(old), Text::new(new));
        let diff = gud_diff::diff(&old, &new, &Default::default(), &AtomicBool::new(false)).unwrap();
        Arranged::new(Arc::new(Sheet::diff("a.ts", old, new, diff)), layout, [u32::MAX; 2])
    }

    fn all_shown(rows: &mut Arranged) {
        (0..rows.reveal.regions().len() as u32).for_each(|region| rows.reveal.show_all(region));
        rows.arrange();
    }

    fn strip(rows: &Arranged, height: f32) -> Strip {
        Strip { height, above: 0., content: rows.height() }
    }

    fn of(marks: &[RulerMark], lane: Lane) -> Vec<(f32, f32)> {
        marks.iter().filter(|mark| mark.lane == lane).map(|mark| (mark.top, mark.height)).collect()
    }

    fn found(flats: impl IntoIterator<Item = u32>, side: Option<Side>) -> Search {
        let place = |flat, byte| Place { flat, byte };
        Search::of(flats.into_iter().map(|flat| place(flat, 0)..place(flat, 2)).collect(), side)
    }

    #[test]
    fn each_change_has_its_place() {
        let (old, new) = (lines(1000, &[], ""), lines(1000, &[250, 750], "new"));
        let mut rows = compare(&old, &new, Layout::Inline);
        all_shown(&mut rows);
        // 1,003 rows in 1,003 pixels.
        let marks = marks(&rows, None, &strip(&rows, 1003.));
        assert_eq!(of(&marks, Lane::Removed), [(250., 2.), (751., 2.)]);
        assert_eq!(of(&marks, Lane::Added), [(251., 2.), (752., 2.)]);
        assert_eq!(of(&marks, Lane::Matches), []);
        // In more room than there are lines, a mark is as high as its line and beside it.
        let rows = compare("a\nb\n", "a\nc\n", Layout::Inline);
        let strip = Strip { height: 600., above: 6., content: 6. + rows.height() };
        assert_eq!(of(&super::marks(&rows, None, &strip), Lane::Removed), [(22., 16.)]);
    }

    #[test]
    fn neighbours_are_one_mark_and_the_last_line_has_one() {
        let changed: Vec<u32> = (100..140).chain([999]).collect();
        let mut rows = compare(&lines(1000, &[], ""), &lines(1000, &changed, "new"), Layout::Inline);
        all_shown(&mut rows);
        let marks = marks(&rows, None, &strip(&rows, 100.));
        assert_eq!(of(&marks, Lane::Removed).len(), 2, "{marks:?}");
        for lane in [Lane::Removed, Lane::Added] {
            let last = *of(&marks, lane).last().unwrap();
            assert_eq!(last.1, 2.);
            assert!(last.0 + last.1 >= 99., "{last:?}");
        }
    }

    #[test]
    fn hidden_lines_count_as_one_bar() {
        let rows = compare(&lines(1000, &[], ""), &lines(1000, &[500], "new"), Layout::Inline);
        let strip = strip(&rows, 200.);
        // A bar, three lines, two that changed, three lines, a bar.
        assert_eq!(rows.height(), 2. * 24. + 8. * 16.);
        assert_eq!(of(&marks(&rows, None, &strip), Lane::Removed), [(72., 16.)]);
        // What was found in them is at the bar, however much it is.
        let search = found((0..400).chain([499]).chain(600..700), None);
        assert_eq!(
            of(&marks(&rows, Some(&search), &strip), Lane::Matches),
            [(0., 24.), (56., 16.), (152., 24.)],
        );
    }

    #[test]
    fn a_hundred_thousand_matches_are_at_most_as_many_marks_as_pixels() {
        let rows = Arranged::new(
            Arc::new(Sheet::file("a.ts", Text::new(lines(200_000, &[], "")))),
            Layout::Inline,
            [u32::MAX; 2],
        );
        let every_second = found((0..100_000).map(|n| n * 2), None);
        for height in [1., 2., 333.4, 900.] {
            let marks = marks(&rows, Some(&every_second), &strip(&rows, height));
            assert!(marks.len() <= height as usize, "{} in {height}", marks.len());
            let end = marks.iter().map(|mark| mark.top + mark.height).fold(0., f32::max);
            assert!(end <= height, "{end} in {height}");
        }
        assert!(super::marks(&rows, Some(&every_second), &strip(&rows, 0.)).is_empty());
    }

    #[test]
    fn a_match_over_several_lines_is_in_each_of_them() {
        let rows = Arranged::new(
            Arc::new(Sheet::file("a.ts", Text::new(lines(100, &[], "")))),
            Layout::Inline,
            [80; 2],
        );
        let place = |flat, byte| Place { flat, byte };
        // The last one ends before the first character of line 30.
        let search = Search::of(vec![place(10, 1)..place(12, 1), place(28, 0)..place(30, 0)], None);
        let marks = marks(&rows, Some(&search), &strip(&rows, 101. * 16.));
        assert_eq!(of(&marks, Lane::Matches), [(160., 48.), (448., 32.)]);
    }

    #[test]
    fn two_sides_share_one() {
        // One changed, one only in the old file, one only in the new one.
        let old = "same 0\nold 1\nsame 2\nsame 3\nsame 4\ngone\nsame 5\nsame 6\nsame 7\n";
        let new = "same 0\nnew 1\nsame 2\nsame 3\nsame 4\nsame 5\nsame 6\nsame 7\ncame\n";
        let rows = compare(old, new, Layout::SideBySide);
        let strip = strip(&rows, rows.height() as f32);
        let marks = |search: Option<&Search>| super::marks(&rows, search, &strip);
        assert_eq!(of(&marks(None), Lane::Removed), [(16., 16.), (80., 16.)]);
        assert_eq!(of(&marks(None), Lane::Added), [(16., 16.), (144., 16.)]);
        // Each side was searched on its own, and stands where its lines are.
        let sheet = &rows.sheet;
        let gone = sheet.flat_of(Side::Old, 5).unwrap();
        let came = sheet.flat_of(Side::New, 8).unwrap();
        let of_old = found([sheet.flat_of(Side::Old, 1).unwrap(), gone], Some(Side::Old));
        let of_new = found([sheet.flat_of(Side::New, 1).unwrap(), came], Some(Side::New));
        assert_eq!(of(&marks(Some(&of_old)), Lane::Matches), [(16., 16.), (80., 16.)]);
        assert_eq!(of(&marks(Some(&of_new)), Lane::Matches), [(16., 16.), (144., 16.)]);
    }

    #[test]
    fn of_many_in_one_pixel_the_nearest_is_found() {
        let mut rows =
            compare(&lines(10_000, &[], ""), &lines(10_000, &[5000, 5030, 9000], "new"), Layout::Inline);
        all_shown(&mut rows);
        let strip = strip(&rows, 100.);
        let row = |at: f32| nearest(&rows, None, &strip, at).map(|(from, _)| rows.at(from));
        // Pixel 50 begins at row 5,002 and has something of both.
        assert_eq!((row(50.), row(90.), row(70.)), (Some(5001), Some(9003), None));
    }
}
