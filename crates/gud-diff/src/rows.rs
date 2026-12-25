//! What stands below each other in a diff view, and where. Hidden lines and
//! what stands side by side follow Monaco's `diffEditorViewModel.ts` and
//! `diffEditorViewZones.ts`. See LICENSE-monaco.txt.
use crate::{Change, Diff};
use std::ops::Range;

pub const LINE_HEIGHT: f32 = 16.0;
/// Height of the bar in place of hidden lines.
pub const BAR_HEIGHT: f32 = 24.0;

/// Lines around a change that stay visible, and fewest lines worth hiding.
const CONTEXT: u32 = 3;
const FEWEST: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Inline,
    SideBySide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

/// Where lines appear first when a hidden one is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// At the end of the hidden lines that is nearer to it.
    Nearer,
    Bottom,
}

/// Lines count from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Context {
        old: u32,
        new: u32,
    },
    Removed {
        old: u32,
    },
    Added {
        new: u32,
    },
    /// Changed lines side by side. The side without a line has a gap.
    Pair {
        old: Option<u32>,
        new: Option<u32>,
    },
    /// The bar in place of the hidden lines of a region.
    Hidden {
        region: u32,
    },
}

/// Unchanged lines that can be hidden. The context around changes is not part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub old: u32,
    pub new: u32,
    pub len: u32,
    /// Lines at its start and end that are shown.
    above: u32,
    below: u32,
}

impl Region {
    /// How many lines are shown again above and below the bar.
    pub fn shown(&self) -> (u32, u32) {
        (self.above, self.below)
    }

    pub fn hidden_old(&self) -> Range<u32> {
        self.old + self.above..self.old + self.len - self.below
    }

    pub fn hidden_new(&self) -> Range<u32> {
        self.new + self.above..self.new + self.len - self.below
    }
}

/// Which unchanged lines are shown. It does not depend on the layout, so that
/// changing the layout keeps it. It belongs to one diff: with another, the
/// regions that do not lie in unchanged lines there are shown as a whole.
#[derive(Clone, Debug)]
pub struct Reveal {
    regions: Vec<Region>,
}

impl Reveal {
    /// Everything that Monaco hides at first, with nothing shown again.
    pub fn new(diff: &Diff) -> Reveal {
        let mut regions = Vec::new();
        // Without changes there is nothing to look for, so the whole file is shown.
        let ends = if diff.changes.is_empty() { None } else { Some((diff.old_len, diff.new_len)) };
        let starts = diff.changes.iter().map(|change| (change.old.start, change.new.start)).chain(ends);
        let mut from = (0, 0);
        for (n, (old_end, new_end)) in starts.enumerate() {
            let len = old_end.saturating_sub(from.0).min(new_end.saturating_sub(from.1));
            // At the start and the end of the file there is context on one side only.
            let first = from == (0, 0);
            let last = n == diff.changes.len();
            let before = if first { 0 } else { CONTEXT };
            let after = if last { 0 } else { CONTEXT };
            let context = if first || last { CONTEXT } else { 2 * CONTEXT };
            if len >= context + FEWEST {
                regions.push(Region {
                    old: from.0 + before,
                    new: from.1 + before,
                    len: len - before - after,
                    above: 0,
                    below: 0,
                });
            }
            from = diff.changes.get(n).map_or(from, |change| (change.old.end, change.new.end));
        }
        Reveal { regions }
    }

    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// Shows this many lines at the start of a region, as far as there are. For dragging the bar.
    pub fn set_above(&mut self, region: u32, lines: u32) {
        if let Some(region) = self.regions.get_mut(region as usize) {
            region.above = lines.min(region.len - region.below);
        }
    }

    pub fn set_below(&mut self, region: u32, lines: u32) {
        if let Some(region) = self.regions.get_mut(region as usize) {
            region.below = lines.min(region.len - region.above);
        }
    }

    /// Shows more lines at the start of a region. A click on the bar asks for 20.
    pub fn show_above(&mut self, region: u32, more: u32) {
        let shown = self.regions.get(region as usize).map_or(0, |region| region.above);
        self.set_above(region, shown.saturating_add(more));
    }

    pub fn show_below(&mut self, region: u32, more: u32) {
        let shown = self.regions.get(region as usize).map_or(0, |region| region.below);
        self.set_below(region, shown.saturating_add(more));
    }

    pub fn show_all(&mut self, region: u32) {
        self.show_below(region, u32::MAX);
    }

    /// Hides everything of a region again.
    pub fn fold(&mut self, region: u32) {
        if let Some(region) = self.regions.get_mut(region as usize) {
            (region.above, region.below) = (0, 0);
        }
    }

    /// Shows a hidden line and those between it and an edge of the bar. False when it was not hidden.
    pub fn show_line(&mut self, side: Side, line: u32, from: Edge) -> bool {
        let hidden = |region: &Region| match side {
            Side::Old => region.hidden_old(),
            Side::New => region.hidden_new(),
        };
        let after = self.regions.partition_point(|region| hidden(region).end <= line);
        let Some(region) = self.regions.get_mut(after).filter(|region| hidden(region).contains(&line)) else {
            return false;
        };
        let above = line + 1 - hidden(region).start;
        let below = hidden(region).end - line;
        if from == Edge::Nearer && above < below {
            region.above += above;
        } else {
            region.below += below;
        }
        true
    }
}

/// All rows of a view with their heights.
pub struct Rows {
    rows: Vec<Row>,
    heights: Heights,
}

impl Rows {
    /// Lines get `LINE_HEIGHT` and bars `BAR_HEIGHT` until `set_heights` says otherwise.
    pub fn new(diff: &Diff, layout: Layout, reveal: &Reveal) -> Rows {
        let mut rows = Vec::new();
        let mut regions = reveal.regions.iter().enumerate().peekable();
        let (mut old, mut new) = (0, 0);
        for change in &diff.changes {
            unchanged(&mut rows, &mut regions, old..change.old.start, new..change.new.start);
            changed(&mut rows, change, layout, diff.is_new);
            (old, new) = (change.old.end, change.new.end);
        }
        unchanged(&mut rows, &mut regions, old..diff.old_len, new..diff.new_len);
        Rows::with_heights(rows)
    }

    /// Only these lines of a text that is compared with nothing.
    pub fn of_lines(lines: impl Iterator<Item = u32>) -> Rows {
        Rows::with_heights(lines.map(|line| Row::Context { old: line, new: line }).collect())
    }

    fn with_heights(rows: Vec<Row>) -> Rows {
        let height = |row: &Row| if matches!(row, Row::Hidden { .. }) { BAR_HEIGHT } else { LINE_HEIGHT };
        let heights = Heights::new(rows.iter().map(height).collect());
        Rows { rows, heights }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn get(&self, row: usize) -> Option<Row> {
        self.rows.get(row).copied()
    }

    /// All rows with their heights, for whoever needs them all.
    pub fn iter(&self) -> impl Iterator<Item = (Row, f32)> + '_ {
        self.rows.iter().copied().zip(self.heights.all.iter().copied())
    }

    /// The row that shows a line; `None` when it is hidden.
    pub fn row_of(&self, side: Side, line: u32) -> Option<usize> {
        self.rows.iter().position(|row| {
            let (old, new) = match *row {
                Row::Context { old, new } => (Some(old), Some(new)),
                Row::Removed { old } => (Some(old), None),
                Row::Added { new } => (None, Some(new)),
                Row::Pair { old, new } => (old, new),
                Row::Hidden { .. } => (None, None),
            };
            Some(line) == if side == Side::Old { old } else { new }
        })
    }

    /// The row at a distance from the top; the first or last one when it is outside.
    pub fn at(&self, y: f64) -> usize {
        self.heights.at(y)
    }

    /// Where a row starts. For the number of rows it is where the last one ends.
    pub fn top(&self, row: usize) -> f64 {
        self.heights.top(row)
    }

    /// The height of everything.
    pub fn height(&self) -> f64 {
        self.top(self.len())
    }

    /// Sets the heights of the rows from `from` on, for lines that wrap.
    pub fn set_heights(&mut self, from: usize, heights: &[f32]) {
        self.heights.set(from, heights);
    }
}

fn unchanged<'a>(
    rows: &mut Vec<Row>,
    regions: &mut std::iter::Peekable<impl Iterator<Item = (usize, &'a Region)>>,
    old: Range<u32>,
    new: Range<u32>,
) {
    let common = old.len().min(new.len()) as u32;
    let mut at = 0;
    while let Some((n, region)) = regions.next_if(|(_, region)| region.old < old.start + common) {
        // One of another diff may have changed lines within, or not belong here at all.
        let place = (region.old.checked_sub(old.start), region.new.checked_sub(new.start));
        let Some(start) = place.0.filter(|&start| place.1 == Some(start) && start >= at) else { continue };
        if start.checked_add(region.len).is_none_or(|end| end > common) {
            continue;
        }
        let hidden = start + region.above..start + region.len - region.below;
        rows.extend((at..hidden.start).map(|n| Row::Context { old: old.start + n, new: new.start + n }));
        if !hidden.is_empty() {
            rows.push(Row::Hidden { region: n as u32 });
        }
        at = hidden.end;
    }
    rows.extend((at..common).map(|n| Row::Context { old: old.start + n, new: new.start + n }));
    // In rare cases Monaco forgets a changed blank line at the end of a change,
    // and one side has more lines left. They are shown as what they are.
    rows.extend((old.start + common..old.end).map(|old| Row::Removed { old }));
    rows.extend((new.start + common..new.end).map(|new| Row::Added { new }));
}

fn changed(rows: &mut Vec<Row>, change: &Change, layout: Layout, is_new: bool) {
    let old = if is_new { change.old.start..change.old.start } else { change.old.clone() };
    if layout == Layout::Inline {
        rows.extend(old.map(|old| Row::Removed { old }));
        rows.extend(change.new.clone().map(|new| Row::Added { new }));
        return;
    }
    let mut from = (old.start, change.new.start);
    for &to in change.aligned.iter().chain([&(old.end, change.new.end)]) {
        let (old, new) = (from.0..to.0, from.1..to.1);
        let line = |range: &Range<u32>, n: usize| range.clone().nth(n);
        rows.extend(
            (0..old.len().max(new.len())).map(|n| Row::Pair { old: line(&old, n), new: line(&new, n) }),
        );
        from = to;
    }
}

/// Heights with sums over them, so that both directions take logarithmic time.
/// Sums are whole numbers of `UNIT`: with fractions, adding in another order
/// would find another row.
struct Heights {
    all: Vec<f32>,
    /// Fenwick tree over the sums of `BLOCK` rows each.
    sums: Vec<u64>,
}

/// Exact for all heights from 8 pixels on.
const UNIT: f64 = 1.0 / (1 << 20) as f64;
const BLOCK: usize = 64;
/// One row can be a line of many megabytes that wraps, but not higher than this.
const HIGHEST: f32 = (1u32 << 30) as f32;

fn whole(height: f32) -> u64 {
    (f64::from(height) / UNIT) as u64
}

/// The next node of the tree that has this one in its sum. Nodes count from 1.
fn parent(node: usize) -> usize {
    (node | (node - 1)) + 1
}

impl Heights {
    fn new(all: Vec<f32>) -> Heights {
        let mut sums: Vec<u64> =
            all.chunks(BLOCK).map(|block| block.iter().copied().map(whole).sum()).collect();
        for n in 1..=sums.len() {
            let parent = parent(n);
            let sum = sums.get(n - 1).copied().unwrap_or(0);
            if let Some(parent) = sums.get_mut(parent - 1) {
                *parent = parent.saturating_add(sum);
            }
        }
        Heights { all, sums }
    }

    fn set(&mut self, from: usize, heights: &[f32]) {
        let mut heights = heights.iter();
        let mut at = from;
        while at < self.all.len() && !heights.as_slice().is_empty() {
            let end = ((at / BLOCK + 1) * BLOCK).min(self.all.len());
            let (mut before, mut after) = (0u64, 0u64);
            for (height, &to) in
                self.all.get_mut(at..end).unwrap_or(&mut []).iter_mut().zip(heights.by_ref().take(end - at))
            {
                before += whole(*height);
                // NaN counts as nothing too.
                *height = if to > 0.0 { to.min(HIGHEST) } else { 0.0 };
                after += whole(*height);
            }
            let mut node = at / BLOCK + 1;
            while let Some(sum) = self.sums.get_mut(node - 1) {
                *sum = sum.saturating_sub(before).saturating_add(after);
                node = parent(node);
            }
            at = end;
        }
    }

    fn block(&self, block: usize) -> &[f32] {
        self.all.get(block * BLOCK..).map_or(&[], |rest| rest.get(..BLOCK).unwrap_or(rest))
    }

    fn top(&self, row: usize) -> f64 {
        let row = row.min(self.all.len());
        let mut node = row / BLOCK;
        let mut sum: u64 = self.block(node).iter().take(row % BLOCK).copied().map(whole).sum();
        while node > 0 {
            sum = sum.saturating_add(self.sums.get(node - 1).copied().unwrap_or(0));
            node &= node - 1;
        }
        sum as f64 * UNIT
    }

    fn at(&self, y: f64) -> usize {
        let mut rest = (y / UNIT) as u64;
        let mut block = 0;
        let mut step = (self.sums.len() + 1).next_power_of_two();
        while step > 0 {
            if let Some(&sum) = self.sums.get(block + step - 1).filter(|&&sum| sum <= rest) {
                rest -= sum;
                block += step;
            }
            step /= 2;
        }
        let within = self.block(block).iter().take_while(|&&height| {
            let fits = whole(height) <= rest;
            rest = rest.saturating_sub(whole(height));
            fits
        });
        (block * BLOCK + within.count()).min(self.all.len().saturating_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diff, Options, Text};
    use std::time::{Duration, Instant};

    fn compare(old: &str, new: &str) -> Diff {
        diff(&Text::new(old), &Text::new(new), &Options::default(), &Default::default()).unwrap()
    }

    /// 100 lines, of which some are replaced.
    fn sample(changed: &[usize]) -> Diff {
        let lines =
            |new: bool| {
                (0..100)
                    .map(|n| {
                        if new && changed.contains(&n) {
                            format!("new {n}\n")
                        } else {
                            format!("line {n}\n")
                        }
                    })
                    .collect::<String>()
            };
        compare(&lines(false), &lines(true))
    }

    fn rows(diff: &Diff, layout: Layout, reveal: &Reveal) -> Vec<Row> {
        Rows::new(diff, layout, reveal).rows
    }

    #[test]
    fn a_row_is_small() {
        assert!(size_of::<Row>() <= 16);
    }

    #[test]
    fn hides_from_6_lines_at_the_ends_and_from_9_between() {
        let regions = |changed: &[usize]| {
            Reveal::new(&sample(changed))
                .regions
                .iter()
                .map(|region| (region.old, region.len))
                .collect::<Vec<_>>()
        };
        assert_eq!(regions(&[5, 95]), [(9, 83)]);
        assert_eq!(regions(&[6, 94]), [(0, 3), (10, 81), (98, 3)]);
        assert_eq!(regions(&[0, 9, 19, 99]), [(13, 3), (23, 73)]);
        assert_eq!(regions(&[]), []);
        assert_eq!(Rows::new(&sample(&[]), Layout::Inline, &Reveal::new(&sample(&[]))).len(), 101);
    }

    #[test]
    fn inline_shows_removed_above_added_and_side_by_side_pairs_them() {
        let diff = compare("a\nb\nc\nd\n", "a\nx\ny\nz\nd\n");
        let reveal = Reveal::new(&diff);
        let (context, last) = (
            Row::Context { old: 0, new: 0 },
            [Row::Context { old: 3, new: 4 }, Row::Context { old: 4, new: 5 }],
        );
        let inline = [
            Row::Removed { old: 1 },
            Row::Removed { old: 2 },
            Row::Added { new: 1 },
            Row::Added { new: 2 },
            Row::Added { new: 3 },
        ];
        assert_eq!(rows(&diff, Layout::Inline, &reveal), [&[context], &inline[..], &last].concat());
        let pair = |old, new| Row::Pair { old, new };
        let pairs = [pair(Some(1), Some(1)), pair(Some(2), Some(2)), pair(None, Some(3))];
        assert_eq!(rows(&diff, Layout::SideBySide, &reveal), [&[context], &pairs[..], &last].concat());
    }

    #[test]
    fn a_new_file_has_no_removed_line() {
        let diff = compare("", "a\nb");
        assert_eq!(
            rows(&diff, Layout::Inline, &Reveal::new(&diff)),
            [Row::Added { new: 0 }, Row::Added { new: 1 }]
        );
        let pairs = [0, 1].map(|new| Row::Pair { old: None, new: Some(new) });
        assert_eq!(rows(&diff, Layout::SideBySide, &Reveal::new(&diff)), pairs);
        // This one had a line, and lost it.
        let diff = compare("\n", "a\nb");
        assert!(rows(&diff, Layout::Inline, &Reveal::new(&diff)).contains(&Row::Removed { old: 0 }));
    }

    #[test]
    fn every_line_is_shown_even_where_monaco_loses_one() {
        // Monaco reports line 3 as changed on both sides, although the new text has a fourth.
        let diff = compare("\n\n", "\n\n \n");
        assert_eq!((diff.changes[0].old.clone(), diff.changes[0].new.clone()), (2..3, 2..3));
        for layout in [Layout::Inline, Layout::SideBySide] {
            assert_eq!(rows(&diff, layout, &Reveal::new(&diff)).last(), Some(&Row::Added { new: 3 }));
        }
    }

    #[test]
    fn bars_open_from_both_ends() {
        let diff = sample(&[10, 90]);
        let mut reveal = Reveal::new(&diff);
        assert_eq!(reveal.regions[1].hidden_new(), 14..87);
        reveal.show_above(1, 20);
        assert_eq!(reveal.regions[1].hidden_new(), 34..87);
        reveal.show_below(1, 20);
        assert_eq!(reveal.regions[1].hidden_new(), 34..67);
        // Dragging back, and further than there are lines.
        reveal.set_above(1, 5);
        assert_eq!(reveal.regions[1].hidden_old(), 19..67);
        reveal.set_below(1, 1000);
        assert_eq!(reveal.regions[1].shown(), (5, 68));
        assert!(!rows(&diff, Layout::Inline, &reveal).contains(&Row::Hidden { region: 1 }));
        reveal.fold(1);
        assert_eq!(reveal.regions[1].hidden_new(), 14..87);
        reveal.show_all(1);
        assert!(reveal.regions[1].hidden_new().is_empty());
        // Regions that do not exist are left alone.
        reveal.show_all(9);
        reveal.fold(9);
        reveal.show_above(9, 1);
        reveal.show_below(9, 1);
    }

    /// As when a view keeps it while the file is loaded again.
    #[test]
    fn what_was_shown_in_another_diff_does_no_harm() {
        let line = |n: u32| format!("line {n}\n");
        let lines = |range: Range<u32>| range.map(line).collect::<String>();
        let diffs = [
            sample(&[50]),
            sample(&[]),
            sample(&[10, 90]),
            sample(&(0..40).collect::<Vec<_>>()),
            sample(&(0..100).collect::<Vec<_>>()),
            compare(&lines(0..100), &lines(30..100)),
            compare(&lines(30..100), &lines(0..100)),
            compare("", &lines(0..100)),
            compare(&lines(0..100), ""),
            compare(&lines(0..9), &lines(0..8)),
        ];
        for (n, other) in diffs.iter().enumerate() {
            let mut some = Reveal::new(other);
            for region in 0..some.regions.len() as u32 {
                some.show_above(region, 5);
                some.show_below(region, 2);
            }
            for reveal in [Reveal::new(other), some] {
                for (m, diff) in diffs.iter().enumerate() {
                    for layout in [Layout::Inline, Layout::SideBySide] {
                        let mut above = (0, 0);
                        for row in rows(diff, layout, &reveal) {
                            let (old, new) = match row {
                                Row::Context { old, new } => (Some(old), Some(new)),
                                Row::Removed { old } => (Some(old), None),
                                Row::Added { new } => (None, Some(new)),
                                Row::Pair { old, new } => (old, new),
                                Row::Hidden { region } => {
                                    let region = &reveal.regions[region as usize];
                                    let hidden = (region.hidden_old(), region.hidden_new());
                                    assert_eq!((hidden.0.start, hidden.1.start), above, "{n} in {m}");
                                    above = (hidden.0.end, hidden.1.end);
                                    continue;
                                }
                            };
                            assert!(old.is_none_or(|old| old == above.0), "{n} in {m}: {row:?}");
                            assert!(new.is_none_or(|new| new == above.1), "{n} in {m}: {row:?}");
                            above = (above.0 + old.iter().len() as u32, above.1 + new.iter().len() as u32);
                        }
                        // The empty line of a new file is no row.
                        let old_len = if diff.is_new { 0 } else { diff.old_len };
                        assert_eq!(above, (old_len, diff.new_len), "{n} in {m}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_hidden_line_is_shown_from_the_nearer_end() {
        let diff = sample(&[10, 90]);
        let shown = |side, line, from| {
            let mut reveal = Reveal::new(&diff);
            (reveal.show_line(side, line, from), reveal.regions[1].shown())
        };
        for side in [Side::Old, Side::New] {
            assert_eq!(shown(side, 14, Edge::Nearer), (true, (1, 0)));
            assert_eq!(shown(side, 20, Edge::Nearer), (true, (7, 0)));
            assert_eq!(shown(side, 86, Edge::Nearer), (true, (0, 1)));
            assert_eq!(shown(side, 80, Edge::Nearer), (true, (0, 7)));
            assert_eq!(shown(side, 20, Edge::Bottom), (true, (0, 67)));
            assert_eq!(shown(side, 13, Edge::Nearer), (false, (0, 0)));
            assert_eq!(shown(side, 87, Edge::Nearer), (false, (0, 0)));
            assert_eq!(shown(side, u32::MAX, Edge::Nearer), (false, (0, 0)));
        }
    }

    #[test]
    fn changing_the_layout_keeps_what_is_shown() {
        let diff = sample(&[10, 90]);
        let mut reveal = Reveal::new(&diff);
        reveal.show_above(1, 20);
        reveal.show_all(0);
        let context = |layout| {
            rows(&diff, layout, &reveal)
                .into_iter()
                .filter(|row| matches!(row, Row::Context { .. } | Row::Hidden { .. }))
                .collect::<Vec<_>>()
        };
        let inline = context(Layout::Inline);
        assert_eq!(inline, context(Layout::SideBySide));
        assert!(
            inline.contains(&Row::Context { old: 33, new: 33 })
                && !inline.contains(&Row::Context { old: 34, new: 34 })
        );
        assert_eq!(inline.iter().filter(|row| matches!(row, Row::Hidden { .. })).count(), 2);
    }

    #[test]
    fn finds_the_row_of_a_line() {
        let diff = compare("a\nb\nc", "a\nx\ny\nc");
        let rows = Rows::new(&diff, Layout::Inline, &Reveal::new(&diff));
        assert_eq!([0, 1, 2, 3].map(|line| rows.row_of(Side::Old, line)), [Some(0), Some(1), Some(4), None]);
        assert_eq!(
            [0, 1, 2, 3].map(|line| rows.row_of(Side::New, line)),
            [Some(0), Some(2), Some(3), Some(4)]
        );
    }

    #[test]
    fn rows_know_where_they_are() {
        let diff = sample(&[50]);
        let mut rows = Rows::new(&diff, Layout::Inline, &Reveal::new(&diff));
        // Bar, 3 lines, removed, added, 3 lines, bar.
        assert_eq!((rows.len(), rows.top(1), rows.height()), (10, 24.0, 2.0 * 24.0 + 8.0 * 16.0));
        assert_eq!(
            [-1.0, 0.0, 23.9, 24.0, 1e9, f64::NAN, f64::INFINITY].map(|y| rows.at(y)),
            [0, 0, 0, 1, 9, 0, 9]
        );
        rows.set_heights(1, &[32.0, f32::NAN, -5.0]);
        assert_eq!(
            [1, 2, 3, 4, 99].map(|row| rows.top(row)),
            [24.0, 56.0, 56.0, 56.0, 24.0 * 2.0 + 32.0 + 16.0 * 5.0]
        );
        // Rows without height cannot be found.
        assert_eq!(rows.at(56.0), 4);
        rows.set_heights(9, &[1.0, 2.0, 3.0]);
        rows.set_heights(100, &[1.0]);
        assert_eq!(rows.height(), 24.0 + 32.0 + 16.0 * 5.0 + 1.0);
        let none = Heights::new(vec![]);
        assert_eq!((none.at(5.0), none.top(5)), (0, 0.0));
    }

    #[test]
    fn uneven_heights_of_200_000_rows_are_exact_and_fast() {
        let mut heights = Heights::new(vec![LINE_HEIGHT; 200_000]);
        let uneven: Vec<f32> = (0..200_000u32).map(|n| 0.1 + (n * 7919 % 1009) as f32 * 0.37).collect();
        heights.set(0, &uneven);
        // Again in pieces, as scrolling does it.
        for (n, piece) in uneven.chunks(77).enumerate().step_by(3) {
            heights.set(n * 77, piece);
        }
        let mut slowest = Duration::ZERO;
        for row in 0..200_000 {
            let start = Instant::now();
            let top = heights.top(row);
            let found = heights.at(top);
            let took = start.elapsed();
            assert_eq!(found, row);
            // Both are deterministic. If the computer pauses this thread, only that row is slow.
            slowest = slowest.max(if took > Duration::from_millis(1) {
                let again = Instant::now();
                heights.at(heights.top(row));
                again.elapsed()
            } else {
                took
            });
        }
        assert!(slowest < Duration::from_millis(1), "{slowest:?}");
        let sum: u64 = uneven.iter().copied().map(whole).sum();
        assert_eq!(heights.top(200_000), sum as f64 * UNIT);
    }
}
