//! What to draw in the graph column, as plain shapes.
//!
//! The web interface draws lines from middle to middle and then erases a ring
//! around each commit (`features/graph/paint.ts`). Nothing can be erased here,
//! so lines end at that ring instead: the row behind them, hovered or selected,
//! never matters. Dashes are lines of their own, so they stay in place however
//! far the view is scrolled.
#![cfg_attr(
    not(test),
    warn(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic)
)]

use std::cmp::Reverse;
use std::f64::consts::TAU;
use std::ops::Range;

use crate::geometry::{lane_x, row_middle, visible_rows, Scale, AVATAR_RING, ROW_HEIGHT};
use crate::model::GraphModel;

/// Lanes repeat this many colours.
pub const COLORS: u32 = 7;
/// Width of lines, and of the ring around HEAD.
pub const LINE_WIDTH: f32 = 1.5;
/// Free space between a commit and the lines around it.
const GAP: f64 = 1.5;
const DASH: f64 = 3.0;
/// How far lines go on outside the view.
const MARGIN: f64 = 2.0;

/// The part of the graph that is visible.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub width: f64,
    pub height: f64,
    /// Rows scrolled out at the top, and lanes panned out on the left.
    pub scroll: f64,
    pub pan: f64,
    pub scale: Scale,
    /// The row for uncommitted changes is there.
    pub changes: bool,
    /// Whether there is a picture of an author, by [`Commit::author_id`]. None
    /// when pictures are off. It is only asked for visible commits, and only
    /// when there is room for pictures.
    ///
    /// [`Commit::author_id`]: crate::model::Commit::author_id
    pub pictures: Option<&'a dyn Fn(u32) -> bool>,
}

impl View<'_> {
    /// The commits to draw, for [`band`].
    pub fn rows(&self, len: u32) -> Range<u32> {
        visible_rows(self.scroll, self.height, self.changes, len)
    }

    fn x(&self, lane: u32) -> f64 {
        lane_x(lane, self.scale.pitch) - self.pan
    }
}

/// From the top left corner of the column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Move(Point),
    Line(Point),
    /// A cubic Bézier curve with its two control points.
    Curve(Point, Point, Point),
}

/// To be stroked [`LINE_WIDTH`] wide with butt caps, as one path.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// Below [`COLORS`].
    pub color: u8,
    /// Into [`GraphPaint::steps`].
    pub steps: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub radius: f32,
    pub width: f32,
}

/// A commit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dot {
    pub row: u32,
    pub author_id: u32,
    pub center: Point,
    /// Below [`COLORS`].
    pub color: u8,
    /// Of the filled circle or the picture.
    pub radius: f32,
    /// The circle is the picture of the author.
    pub picture: bool,
    pub ring: Option<Ring>,
}

/// Everything in the column, in the order it is drawn: strokes, then dots.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GraphPaint {
    pub steps: Vec<Step>,
    pub strokes: Vec<Stroke>,
    pub dots: Vec<Dot>,
}

fn point(x: f64, y: f64) -> Point {
    Point { x: x as f32, y: y as f32 }
}

fn color(lane: u32) -> u8 {
    (lane % COLORS) as u8
}

/// A visible commit, with the radius that lines keep clear of.
#[derive(Clone, Copy)]
struct Spot {
    lane: u32,
    x: f64,
    y: f64,
    gap: f64,
}

/// Steps of one stroke. Pieces that continue the last one stay connected.
struct Pen<'a> {
    steps: &'a mut Vec<Step>,
    at: Option<Point>,
}

impl Pen<'_> {
    fn go(&mut self, from: Point, step: Step, to: Point) {
        if self.at != Some(from) {
            self.steps.push(Step::Move(from));
        }
        self.steps.push(step);
        self.at = Some(to);
    }

    fn line(&mut self, x: f64, top: f64, bottom: f64) {
        if bottom > top {
            let to = point(x, bottom);
            self.go(point(x, top), Step::Line(to), to);
        }
    }
}

/// The bend from one lane to another within a row: leaves and arrives straight
/// down.
#[derive(Clone, Copy)]
struct Bend {
    x: f64,
    y: f64,
    dx: f64,
}

impl Bend {
    /// Both grow steadily with `t`, which goes from 0 to 1.
    fn at(&self, t: f64) -> (f64, f64) {
        let x = self.x + self.dx * t * t * (3.0 - 2.0 * t);
        (x, self.y + ROW_HEIGHT * t * (1.5 - t * (1.5 - t)))
    }

    /// Where a condition that holds at `inside` and not at `outside` changes.
    fn edge(&self, mut inside: f64, mut outside: f64, holds: impl Fn((f64, f64)) -> bool) -> f64 {
        for _ in 0..24 {
            let middle = (inside + outside) / 2.0;
            if holds(self.at(middle)) {
                inside = middle;
            } else {
                outside = middle;
            }
        }
        outside
    }

    /// Adds the parts that are inside the gap around a commit.
    fn cover(&self, spot: &Spot, covered: &mut Vec<(f64, f64)>) {
        const PARTS: u32 = 12;
        let near = |(x, _): (f64, f64)| (x - spot.x).abs() < spot.gap;
        let inside = |(x, y): (f64, f64)| (x - spot.x).hypot(y - spot.y) < spot.gap;
        // The curve passes each x once, so it is above the gap for one stretch.
        let middle = ((spot.x - self.x) / self.dx).clamp(0.0, 1.0);
        let middle = self.edge(0.0, 1.0, |(x, _)| (x - self.x) / self.dx < middle);
        if !near(self.at(middle)) {
            return;
        }
        let from = if near(self.at(0.0)) { 0.0 } else { self.edge(middle, 0.0, near) };
        let to = if near(self.at(1.0)) { 1.0 } else { self.edge(middle, 1.0, near) };
        let mut start = inside(self.at(from)).then_some(from);
        let mut last = from;
        for part in 1..=PARTS {
            let t = from + (to - from) * f64::from(part) / f64::from(PARTS);
            match (start, inside(self.at(t))) {
                (None, true) => start = Some(self.edge(t, last, inside)),
                (Some(begin), false) => {
                    covered.push((begin, self.edge(last, t, inside)));
                    start = None;
                }
                _ => {}
            }
            last = t;
        }
        covered.extend(start.map(|begin| (begin, to)));
    }

    /// Draws what the gaps leave.
    fn draw(&self, pen: &mut Pen, spots: [Option<&Spot>; 2]) {
        let mut covered = Vec::new();
        for spot in spots.into_iter().flatten() {
            self.cover(spot, &mut covered);
        }
        covered.sort_by(|a, b| a.0.total_cmp(&b.0));
        covered.push((1.0, 1.0));
        let mut from = 0.0;
        for (start, end) in covered {
            if start - from > 1e-6 {
                self.draw_part(pen, from, start);
            }
            from = f64::max(from, end);
        }
    }

    fn draw_part(&self, pen: &mut Pen, from: f64, to: f64) {
        // The control points of a part follow from the slopes at its ends.
        let slope = |t: f64| (6.0 * self.dx * t * (1.0 - t), ROW_HEIGHT * (1.5 - 3.0 * t * (1.0 - t)));
        let third = (to - from) / 3.0;
        let ((x1, y1), (x2, y2)) = (self.at(from), self.at(to));
        let ((ax, ay), (bx, by)) = (slope(from), slope(to));
        let end = point(x2, y2);
        let curve = Step::Curve(
            point(x1 + ax * third, y1 + ay * third),
            point(x2 - bx * third, y2 - by * third),
            end,
        );
        pen.go(point(x1, y1), curve, end);
    }
}

/// What to draw for these commits, which are those of [`View::rows`].
///
/// The time it takes depends on the view and on how many lines pass it, not on
/// the length of the history.
pub fn band(model: &GraphModel, rows: Range<u32>, view: &View) -> GraphPaint {
    let mut paint = GraphPaint::default();
    let y = |row: u32| row_middle(row, view.changes, view.scroll);
    let mut spots = Vec::with_capacity(rows.len());
    for row in rows.clone() {
        let Some(commit) = model.commit(row) else { break };
        let (x, y) = (view.x(commit.lane), y(row));
        let picture = view.pictures.is_some_and(|has| has(commit.author_id));
        let dot = view.scale.dot;
        let (radius, ring, gap) = if picture {
            let radius = view.scale.avatar;
            (radius, Some((radius + AVATAR_RING / 2.0, AVATAR_RING)), radius + AVATAR_RING + GAP)
        } else if model.head_row == Some(row) {
            (dot + 1.0, Some((dot + 3.5, f64::from(LINE_WIDTH))), dot + 4.5)
        } else {
            (dot, None, dot + GAP)
        };
        spots.push(Spot { lane: commit.lane, x, y, gap });
        if x + gap > 0.0 && x - gap < view.width {
            paint.dots.push(Dot {
                row,
                author_id: commit.author_id,
                center: point(x, y),
                color: color(commit.lane),
                radius: radius as f32,
                picture,
                ring: ring.map(|(radius, width)| Ring { radius: radius as f32, width: width as f32 }),
            });
        }
    }
    let spot = |row: u32| spots.get(row.checked_sub(rows.start)? as usize);

    // The main line is drawn last, on top of the branches that cross into it.
    let across = |x: f64| x > -1.0 && x < view.width + 1.0;
    let mut lines: Vec<_> = model
        .lines(rows.clone())
        .filter(|line| {
            across(view.x(line.lane))
                || spot(line.child).is_some()
                || spot(line.parent.min(model.len())).is_some()
        })
        .collect();
    lines.sort_by_key(|line| Reverse(line.lane));

    let (top, bottom) = (-MARGIN, view.height + MARGIN);
    let bend = |pen: &mut Pen, from: f64, to: f64, row: u32| {
        let start = y(row);
        let beside = from.max(to) < -1.0 || from.min(to) > view.width + 1.0;
        if !beside && start < bottom && start + ROW_HEIGHT > top {
            Bend { x: from, y: start, dx: to - from }.draw(pen, [spot(row), spot(row + 1)]);
        }
    };
    for line in lines {
        let start = paint.steps.len();
        let mut pen = Pen { steps: &mut paint.steps, at: None };
        let x = view.x(line.lane);
        // A parent that is not loaded counts as the row after the last.
        let parent = line.parent.min(model.len());
        let child_lane = spot(line.child).map_or(line.lane, |spot| spot.lane);
        let parent_lane = spot(parent).map_or(line.lane, |spot| spot.lane);
        let gap = |row: u32| spot(row).map_or(0.0, |spot| spot.gap);
        if parent - line.child == 1 && child_lane != parent_lane {
            bend(&mut pen, view.x(child_lane), view.x(parent_lane), line.child);
        } else {
            // Lane changes bend within one row, right next to the commit they
            // belong to. In between the line runs straight down its lane.
            let near = parent - line.child == 1;
            let x = if near { view.x(child_lane) } else { x };
            let mut from = y(line.child);
            if near || child_lane == line.lane {
                from += gap(line.child);
            } else {
                bend(&mut pen, view.x(child_lane), x, line.child);
                from += ROW_HEIGHT;
            }
            let ends_in_lane = near || parent_lane == line.lane;
            let to = if ends_in_lane { y(parent) - gap(parent) } else { y(parent) - ROW_HEIGHT };
            if across(x) {
                pen.line(x, from.max(top), to.min(bottom));
            }
            if !ends_in_lane {
                bend(&mut pen, x, view.x(parent_lane), parent - 1);
            }
        }
        if paint.steps.len() > start {
            paint.strokes.push(Stroke { color: color(line.hue), steps: start..paint.steps.len() });
        }
    }
    if view.changes {
        changes(model, view, &spots, &mut paint);
    }
    paint
}

/// The dashed circle for uncommitted changes, and the dashes down to HEAD.
fn changes(model: &GraphModel, view: &View, spots: &[Spot], paint: &mut GraphPaint) {
    let start = paint.steps.len();
    let mut pen = Pen { steps: &mut paint.steps, at: None };
    let lane = model.head_row.and_then(|row| model.lane(row)).unwrap_or(0);
    let x = view.x(lane);
    let middle = ROW_HEIGHT / 2.0 - view.scroll;
    let radius = (view.scale.dot + 1.0).min(5.0);
    if x < -radius - 1.0 || x > view.width + radius + 1.0 {
        return;
    }
    if let Some(head) = model.head_row {
        let end = row_middle(head, true, view.scroll).min(view.height + MARGIN);
        let from = middle + 5.0;
        let hidden = ((-MARGIN - from) / (2.0 * DASH)).floor().max(0.0);
        let mut top = from + hidden * 2.0 * DASH;
        let mut gaps = spots.iter().filter(|spot| spot.lane == lane).peekable();
        while top < end {
            let bottom = (top + DASH).min(end);
            // At most one gap is near a dash: rows are further apart.
            while gaps.next_if(|spot| spot.y + spot.gap <= top).is_some() {}
            match gaps.peek() {
                Some(spot) if spot.y - spot.gap < bottom => {
                    pen.line(x, top, spot.y - spot.gap);
                    pen.line(x, spot.y + spot.gap, bottom);
                }
                _ => pen.line(x, top, bottom),
            }
            top += 2.0 * DASH;
        }
    }
    if middle + radius > -1.0 && middle - radius < view.height + 1.0 {
        let around = TAU * radius;
        let mut from = 0.0;
        while from < around {
            let (a, b) = (from / radius, (from + DASH).min(around) / radius);
            // An arc this short is a Bézier curve as far as anyone can see.
            let reach = 4.0 / 3.0 * ((b - a) / 4.0).tan() * radius;
            let on = |angle: f64| (x + radius * angle.cos(), middle + radius * angle.sin());
            let ((x1, y1), (x2, y2)) = (on(a), on(b));
            let to = point(x2, y2);
            let first = point(x1 - reach * a.sin(), y1 + reach * a.cos());
            let second = point(x2 + reach * b.sin(), y2 - reach * b.cos());
            pen.go(point(x1, y1), Step::Curve(first, second, to), to);
            from += 2.0 * DASH;
        }
    }
    if paint.steps.len() > start {
        paint.strokes.push(Stroke { color: color(lane), steps: start..paint.steps.len() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::{ModelBuilder, NewCommit};
    use crate::geometry::fit_lanes;
    use crate::model::{Line, Oid};
    use crate::samples::{oid, random_history, Rng};

    /// Commits by their parents; `head` also starts the main line.
    fn model(parents: &[Vec<u32>], head: Option<u32>) -> GraphModel {
        let mut builder = ModelBuilder::new(head.map(oid), None, head.map(oid).into_iter().collect(), []);
        for (row, parents) in (0..).zip(parents) {
            let parents: Vec<Oid> = parents.iter().map(|&row| oid(row)).collect();
            let author = if row % 2 == 0 { "Ann" } else { "Bo" };
            builder.push(&NewCommit {
                oid: oid(row),
                parents: &parents,
                author_name: author,
                author_email: author,
                time: 0,
                subject: "",
            });
        }
        builder.finish(true)
    }

    fn view(model: &GraphModel, width: f64, height: f64) -> View<'static> {
        View {
            width,
            height,
            scroll: 0.0,
            pan: 0.0,
            scale: fit_lanes(model.lanes_for(0), width),
            changes: false,
            pictures: None,
        }
    }

    fn paint(model: &GraphModel, view: &View) -> GraphPaint {
        band(model, view.rows(model.len()), view)
    }

    type Points = Vec<(f64, f64)>;

    /// Points along a curve, close to each other.
    fn curve(p: [(f64, f64); 4]) -> impl Iterator<Item = (f64, f64)> {
        (0..=200).map(move |n| {
            let t = f64::from(n) / 200.0;
            let weights =
                [(1.0 - t).powi(3), 3.0 * t * (1.0 - t).powi(2), 3.0 * t * t * (1.0 - t), t.powi(3)];
            let mix = |of: fn(&(f64, f64)) -> f64| p.iter().zip(weights).map(|(p, w)| of(p) * w).sum::<f64>();
            (mix(|p| p.0), mix(|p| p.1))
        })
    }

    fn straight(from: (f64, f64), to: (f64, f64)) -> impl Iterator<Item = (f64, f64)> {
        let parts = (from.1 - to.1).abs().max((from.0 - to.0).abs()).ceil().max(1.0) as u32;
        (0..=parts).map(move |n| {
            let t = f64::from(n) / f64::from(parts);
            (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
        })
    }

    /// A point that is not a number stands before each piece.
    fn drawn(paint: &GraphPaint, stroke: &Stroke) -> Points {
        let wide = |p: Point| (f64::from(p.x), f64::from(p.y));
        let (mut points, mut at) = (Vec::new(), (f64::NAN, f64::NAN));
        for step in &paint.steps[stroke.steps.clone()] {
            at = match *step {
                Step::Move(to) => {
                    points.push((f64::NAN, f64::NAN));
                    wide(to)
                }
                Step::Line(to) => {
                    points.extend(straight(at, wide(to)));
                    wide(to)
                }
                Step::Curve(a, b, to) => {
                    points.extend(curve([at, wide(a), wide(b), wide(to)]));
                    wide(to)
                }
            };
        }
        points
    }

    /// The line as `paint.ts` draws it, from middle to middle.
    fn web_line(model: &GraphModel, view: &View, line: &Line) -> Points {
        let y = |row: u32| (f64::from(row) + f64::from(u8::from(view.changes)) + 0.5) * 28.0 - view.scroll;
        let x = |lane: u32| 8.0 + (f64::from(lane) + 0.5) * view.scale.pitch - view.pan;
        let curved = |x1: f64, y1: f64, x2: f64, y2: f64| {
            let middle = (y1 + y2) / 2.0;
            curve([(x1, y1), (x1, middle), (x2, middle), (x2, y2)])
        };
        let parent = line.parent.min(model.len());
        let (cx, cy) = (x(model.lane(line.child).unwrap()), y(line.child));
        let (px, py) = (x(model.lane(parent).unwrap_or(line.lane)), y(parent));
        let lane = x(line.lane);
        let mut points = Vec::new();
        if parent - line.child == 1 {
            points.extend(curved(cx, cy, px, py));
            return points;
        }
        let mut at = (cx, cy);
        if cx != lane {
            points.extend(curved(cx, cy, lane, cy + 28.0));
            at = (lane, cy + 28.0);
        }
        let bend = if px == lane { py } else { py - 28.0 };
        points.extend(straight(at, (lane, bend)));
        if px != lane {
            points.extend(curved(lane, bend, px, py));
        }
        points
    }

    /// What `paint.ts` erases around the commits.
    fn web_gaps(model: &GraphModel, view: &View) -> Vec<(f64, f64, f64)> {
        let gap = |row: u32| {
            let commit = model.commit(row).unwrap();
            let picture = view.pictures.is_some_and(|has| has(commit.author_id));
            let is_head = model.head_row == Some(row);
            let radius = match (picture, is_head) {
                (true, _) => view.scale.avatar + 2.0,
                (false, true) => view.scale.dot + 1.0,
                (false, false) => view.scale.dot,
            };
            let y = (f64::from(row) + f64::from(u8::from(view.changes)) + 0.5) * 28.0 - view.scroll;
            let x = 8.0 + (f64::from(commit.lane) + 0.5) * view.scale.pitch - view.pan;
            (x, y, radius + if is_head && !picture { 3.5 } else { 1.5 })
        };
        (0..model.len()).map(gap).collect()
    }

    /// How deep a point is in the nearest gap; negative outside.
    fn depth(gaps: &[(f64, f64, f64)], (x, y): (f64, f64)) -> f64 {
        gaps.iter().map(|gap| gap.2 - (x - gap.0).hypot(y - gap.1)).fold(f64::MIN, f64::max)
    }

    /// To the path that connects the points.
    fn distance(points: &Points, (x, y): (f64, f64)) -> f64 {
        let part = |pair: &[(f64, f64)]| {
            let ((x1, y1), (x2, y2)) = (pair[0], pair[1]);
            let (dx, dy) = (x2 - x1, y2 - y1);
            let along = ((x - x1) * dx + (y - y1) * dy) / (dx * dx + dy * dy).max(1e-9);
            let t = along.clamp(0.0, 1.0);
            (x - x1 - t * dx).hypot(y - y1 - t * dy)
        };
        // Parts from or to a gap are not numbers, which `min` ignores.
        points.windows(2).map(part).fold(f64::MAX, f64::min)
    }

    #[test]
    fn lines_are_those_of_the_web_interface_without_what_it_erases() {
        let mut rng = Rng(0x7061696e);
        let has_picture = |author: u32| author == 0;
        let mut strokes = 0;
        for round in 0..120 {
            let len = 4 + rng.below(40);
            let commits = random_history(&mut rng, len);
            let parents: Vec<_> = commits.into_iter().map(|commit| commit.parents).collect();
            let model = model(&parents, Some(rng.below(6.min(len)) as u32));
            let mut view = view(&model, 60.0 + rng.below(300) as f64, 40.0 + rng.below(400) as f64);
            view.changes = round % 3 == 0;
            // The web interface has no pictures of the least size.
            let has_web_pictures = view.scale.avatar > crate::geometry::AVATAR_MIN;
            view.pictures = (round % 4 != 0 && has_web_pictures).then_some(&has_picture);
            view.scroll = rng.below(len * 28) as f64 / 1.25;
            view.pan = (rng.below(3) * 20) as f64;
            let paint = paint(&model, &view);
            let mut found = paint.strokes.iter().peekable();

            let gaps = web_gaps(&model, &view);
            let mut lines: Vec<Line> = model.lines(0..model.len()).collect();
            lines.sort_by_key(|line| Reverse(line.lane));
            for line in lines {
                let web = web_line(&model, &view, &line);
                let shown = |p: &&(f64, f64)| {
                    p.0 > 0.0
                        && p.0 < view.width
                        && p.1 > 0.0
                        && p.1 < view.height
                        && depth(&gaps, **p) < -0.05
                };
                let visible: Vec<_> = web.iter().filter(shown).copied().collect();
                // The next stroke is this line, or the line cannot be seen.
                let own = |stroke: &&Stroke| {
                    let points = drawn(&paint, stroke);
                    u32::from(stroke.color) == line.hue % 7
                        && visible.iter().all(|&p| distance(&points, p) < 0.01)
                        // A line that only grazes a gap may not notice.
                        && points.iter().filter(|p| !p.0.is_nan()).all(|&p| {
                            distance(&web, p) < 0.01 && depth(&gaps, p) < 0.1
                        })
                };
                match found.next_if(own) {
                    Some(_) => strokes += 1,
                    None => assert!(visible.is_empty(), "round {round}: {line:?} is missing"),
                }
            }
            // Only the dashes are left, which have a test of their own.
            assert!(found.count() <= usize::from(view.changes), "round {round}: something else is drawn");
        }
        assert!(strokes > 1000, "{strokes}");
    }

    #[test]
    fn a_straight_history_is_dots_with_lines_between_them() {
        let model = model(&[vec![1], vec![2], vec![]], Some(0));
        let paint = paint(&model, &view(&model, 100.0, 200.0));
        let at = |y: f32| Point { x: 21.0, y };
        assert_eq!(
            paint.steps,
            [
                Step::Move(at(14.0 + 8.5)),
                Step::Line(at(42.0 - 5.5)),
                Step::Move(at(42.0 + 5.5)),
                Step::Line(at(70.0 - 5.5))
            ]
        );
        let plain =
            Dot { row: 0, author_id: 0, center: at(14.0), color: 0, radius: 4.0, picture: false, ring: None };
        let head_ring = Some(Ring { radius: 7.5, width: 1.5 });
        assert_eq!(
            paint.dots,
            [
                Dot { radius: 5.0, ring: head_ring, ..plain },
                Dot { row: 1, author_id: 1, center: at(42.0), ..plain },
                Dot { row: 2, center: at(70.0), ..plain }
            ]
        );
    }

    #[test]
    fn pictures_need_permission_and_get_smaller() {
        let model = model(&[vec![1], vec![2], vec![]], Some(0));
        let asked = std::cell::RefCell::new(Vec::new());
        let has = |author: u32| {
            asked.borrow_mut().push(author);
            author == 0
        };
        let mut view = view(&model, 100.0, 20.0);
        view.pictures = Some(&has);
        let dots = paint(&model, &view).dots;
        // HEAD with a picture looks like any other.
        assert!(dots[0].picture && !dots[1].picture);
        assert_eq!((dots[0].radius, dots[0].ring), (10.0, Some(Ring { radius: 11.0, width: 2.0 })));
        assert_eq!(*asked.borrow(), [0, 1, 0]);
        asked.borrow_mut().clear();
        view.scale = fit_lanes(18, 300.0);
        let small = &paint(&model, &view).dots[0];
        assert!(small.picture);
        assert_eq!((small.radius, small.ring), (6.0, Some(Ring { radius: 7.0, width: 2.0 })));
        asked.borrow_mut().clear();
        view.pictures = None;
        assert!(!paint(&model, &view).dots[0].picture);
        assert!(asked.borrow().is_empty());
    }

    #[test]
    fn the_main_line_is_drawn_last_and_colours_repeat() {
        let mut parents = vec![(1..=9).collect::<Vec<u32>>()];
        parents.extend((1..=9).map(|_| vec![10]));
        parents.push(vec![]);
        let model = model(&parents, Some(0));
        let colors: Vec<_> =
            paint(&model, &view(&model, 300.0, 28.0)).strokes.iter().map(|stroke| stroke.color).collect();
        assert_eq!(colors, [1, 0, 6, 5, 4, 3, 2, 1, 0]);
    }

    /// The dashes of the row for uncommitted changes, from top to bottom.
    fn dashes(paint: &GraphPaint) -> Vec<(f32, f32)> {
        let last = &paint.steps[paint.strokes.last().unwrap().steps.clone()];
        let pairs = last.windows(2).filter_map(|pair| match pair {
            [Step::Move(from), Step::Line(to)] => Some((from.y, to.y)),
            _ => None,
        });
        pairs.collect()
    }

    #[test]
    fn dashes_lead_from_the_changes_to_head_and_stay_in_place() {
        // HEAD is the third commit; a remote branch is two ahead.
        let mut parents: Vec<_> = (1..60).map(|row| vec![row]).collect();
        parents.push(vec![]);
        let mut builder = ModelBuilder::new(Some(oid(2)), Some("main"), vec![oid(0)], []);
        for (row, parents) in (0..).zip(&parents) {
            let parents: Vec<Oid> = parents.iter().map(|&row| oid(row)).collect();
            let oid = oid(row);
            let commit =
                NewCommit { oid, parents: &parents, author_name: "", author_email: "", time: 0, subject: "" };
            builder.push(&commit);
        }
        let model = builder.finish(true);
        let mut view = view(&model, 100.0, 300.0);
        view.changes = true;
        let top = paint(&model, &view);
        let expected = [
            // From the ring, whose middle is at 14, to the gap around the first commit at 42.
            (19.0, 22.0),
            (25.0, 28.0),
            (31.0, 34.0),
            // 37 to 40 is in the gap, which ends at 47.5, as does most of 43 to 46.
            (49.0, 52.0),
            (55.0, 58.0),
            (61.0, 64.0),
            // The gap from 64.5 to 75.5; HEAD's starts at 98 - 8.5.
            (75.5, 76.0),
            (79.0, 82.0),
            (85.0, 88.0),
        ];
        assert_eq!(dashes(&top), expected);
        // The ring, 31.4 around, has five whole dashes and a short one.
        let curves = |paint: &GraphPaint| {
            let last = &paint.steps[paint.strokes.last().unwrap().steps.clone()];
            last.iter().filter(|step| matches!(step, Step::Curve(..))).count()
        };
        assert_eq!(curves(&top), 6);

        view.scroll = 50.0;
        let scrolled = paint(&model, &view);
        let moved: Vec<_> = expected[3..].iter().map(|(a, b)| (a - 50.0, b - 50.0)).collect();
        assert!(dashes(&scrolled).ends_with(&moved), "{:?}", dashes(&scrolled));
        assert_eq!(curves(&scrolled), 0);
        view.scroll = 500.0;
        let below = paint(&model, &view);
        (view.scroll, view.changes) = (500.0 - ROW_HEIGHT, false);
        assert_eq!(below, paint(&model, &view), "only the row is added");
    }

    #[test]
    fn changes_without_any_commit_are_a_ring() {
        let model = GraphModel::default();
        let mut view = view(&model, 100.0, 300.0);
        view.changes = true;
        let paint = paint(&model, &view);
        assert_eq!((paint.strokes.len(), paint.dots.len(), paint.steps.len()), (1, 0, 12));
        view.changes = false;
        assert_eq!(super::band(&model, view.rows(0), &view), GraphPaint::default());
    }

    /// Lanes at their narrowest have smaller dots, and so a smaller ring.
    #[test]
    fn the_ring_for_changes_is_a_pixel_larger_than_a_dot() {
        let model = GraphModel::default();
        for (lanes, radius) in [(1, 5.0), (30, 284.0 / 60.0), (100, 4.5)] {
            let mut view = view(&model, 300.0, 300.0);
            (view.changes, view.scale) = (true, fit_lanes(lanes, 300.0));
            let center = (view.x(0), 14.0);
            let paint = paint(&model, &view);
            let points = drawn(&paint, &paint.strokes[0]);
            for (x, y) in points.into_iter().filter(|p| !p.0.is_nan()) {
                let is = (x - center.0).hypot(y - center.1);
                assert!((is - radius).abs() < 0.01, "{lanes} lanes: {is}, not {radius}");
            }
        }
    }

    #[test]
    fn a_million_rows_down_the_picture_is_the_same() {
        // One long line passes all commits; HEAD is the last.
        const ROWS: u32 = 1_000_000;
        let mut builder = ModelBuilder::new(None, None, vec![oid(0)], []);
        for row in 0..ROWS {
            let near = [oid(row + 1), oid(ROWS)];
            let parents = if row == 0 { &near[..] } else { &near[..1] };
            let oid = oid(row);
            builder.push(&NewCommit {
                oid,
                parents,
                author_name: "",
                author_email: "",
                time: 0,
                subject: "",
            });
        }
        let model = builder.finish(false);
        let mut view = view(&model, 100.0, 280.0);
        view.scroll = 100.0 * 28.0 + 0.25;
        let near = paint(&model, &view);
        view.scroll = 999_900.0 * 28.0 + 0.25;
        let far = paint(&model, &view);
        assert_eq!((near.steps, near.strokes), (far.steps, far.strokes));
        assert_eq!(near.dots.len(), far.dots.len());
        assert_eq!(far.dots[1].center.y, 13.75);
    }

    #[test]
    fn unfinished_histories_run_off_the_bottom() {
        let model = model(&[vec![1, 5], vec![7]], Some(0));
        let view = view(&model, 100.0, 300.0);
        let paint = paint(&model, &view);
        let ends: Vec<_> =
            paint.strokes.iter().map(|stroke| *drawn(&paint, stroke).last().unwrap()).collect();
        // To the row after the last, each in its own lane.
        assert_eq!(ends, [(47.0, 70.0), (21.0, 36.5), (21.0, 70.0)]);
    }
}
