//! Lines of different heights below each other, of which only those in view are
//! made: ten thousand cost as much as forty. The heading of the section at the
//! top stays there until the next one pushes it out.
//!
//! GPUI has a list for lines of one height, and one that has to draw a line
//! before it knows its height, which leaves the scrollbar guessing. Here all
//! heights are known, besides those of a few lines with a text that wraps.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    point, prelude::*, px, size, AnyElement, App, AvailableSpace, Bounds, ContentMask, Element, ElementId,
    GlobalElementId, Hitbox, InspectorElementId, Interactivity, LayoutId, Pixels, ScrollHandle,
    StyleRefinement, Window,
};

use crate::ui::SCROLLBAR;

/// Below the last line.
const FOOT: f64 = 12.;

/// How high a line is, and what it does to the headings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
    /// Stays at the top while its section is there.
    Head(f32),
    Row(f32),
    /// As high as what is in it.
    Text,
    /// The last one of its section.
    End(f32),
}

/// Where a line is to be after the lines have changed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Goal {
    /// So far below the upper edge.
    At(usize, f64),
    /// Anywhere in view, moving as little as possible.
    InView(usize),
}

#[derive(Default)]
struct Lines {
    lines: Vec<Line>,
    /// Where each line begins, and where the last one ends.
    tops: Vec<f64>,
    /// Each heading and the end of its section.
    sections: Vec<(usize, usize)>,
    texts: Vec<usize>,
    /// The size for which all that is right.
    measured: Option<gpui::Size<Pixels>>,
    width: Pixels,
}

impl Lines {
    fn new(lines: Vec<Line>) -> Self {
        let mut this = Self { lines, ..Self::default() };
        for (index, line) in this.lines.iter().enumerate() {
            match line {
                Line::Head(_) => this.sections.push((index, index)),
                Line::End(_) => {
                    if let Some((_, end)) = this.sections.last_mut() {
                        *end = index;
                    }
                }
                Line::Text => this.texts.push(index),
                Line::Row(_) => {}
            }
        }
        this.place(&[]);
        this
    }

    /// `texts` are the heights of those that say none themselves.
    fn place(&mut self, texts: &[f64]) {
        let (mut top, mut texts) = (0., texts.iter());
        self.tops.clear();
        self.tops.push(top);
        for line in &self.lines {
            top += match line {
                Line::Head(height) | Line::Row(height) | Line::End(height) => f64::from(*height),
                Line::Text => texts.next().copied().unwrap_or_default(),
            };
            self.tops.push(top);
        }
    }

    fn top(&self, line: usize) -> f64 {
        self.tops.get(line).or(self.tops.last()).copied().unwrap_or_default()
    }

    fn height(&self, line: usize) -> f64 {
        self.top(line + 1) - self.top(line)
    }

    fn end(&self) -> f64 {
        self.tops.last().copied().unwrap_or_default() + FOOT
    }

    /// The line at this place.
    fn at(&self, y: f64) -> usize {
        self.tops.partition_point(|top| *top <= y).saturating_sub(1)
    }

    /// The heading that stays, and how far below the upper edge it is: above it
    /// while the next one pushes. It does not cover the line below its section.
    fn pinned(&self, scrolled: f64) -> Option<(usize, f64)> {
        let next = self.sections.partition_point(|(head, _)| self.top(*head) < scrolled);
        let (head, end) = *self.sections.get(next.checked_sub(1)?)?;
        let y = (self.top(end + 1) - 1. - scrolled - self.height(head)).min(0.);
        (y > -self.height(head)).then_some((head, y))
    }

    fn scrolled_to(&self, goal: Goal, scrolled: f64, height: f64) -> f64 {
        let wanted = match goal {
            Goal::At(line, y) => self.top(line) - y,
            Goal::InView(line) => {
                // Not behind the heading.
                let above = self.sections.iter().rev().find(|(head, _)| *head < line);
                let above = above.filter(|(_, end)| line <= *end).map_or(0., |(head, _)| self.height(*head));
                scrolled.max(self.top(line + 1) - height).min(self.top(line) - above)
            }
        };
        // Before the texts are measured nobody knows where the end is.
        let last = self.measured.map_or(f64::INFINITY, |_| self.end() - height);
        wanted.min(last).max(0.)
    }
}

/// What a [`Column`] keeps from one drawing to the next.
#[derive(Clone, Default)]
pub struct ColumnState {
    scroll: ScrollHandle,
    lines: Rc<RefCell<Lines>>,
    goal: Rc<Cell<Option<Goal>>>,
}

impl ColumnState {
    /// For the scrollbar.
    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// How far it is scrolled, or will be the next time it is drawn. The lines
    /// can change again before that.
    fn scrolled(&self) -> f64 {
        let scrolled = -self.scroll.offset().y.to_f64();
        match self.goal.get() {
            Some(goal) => self.lines.borrow().scrolled_to(goal, scrolled, self.view()),
            None => scrolled,
        }
    }

    fn scroll_to(&self, scrolled: f64) {
        self.scroll.set_offset(point(px(0.), Pixels::from(-scrolled)));
        self.goal.set(None);
    }

    fn view(&self) -> f64 {
        self.scroll.bounds().size.height.to_f64()
    }

    /// Other lines. What is scrolled to stays as far from the top as it is.
    pub fn set_lines(&self, lines: Vec<Line>) {
        self.scroll_to(self.scrolled());
        *self.lines.borrow_mut() = Lines::new(lines);
    }

    /// The next time it is drawn, `line` is `y` below the upper edge.
    pub fn put(&self, line: usize, y: f64) {
        self.goal.set(Some(Goal::At(line, y)));
    }

    pub fn reveal(&self, line: usize) {
        self.goal.set(Some(Goal::InView(line)));
    }

    /// How far below the upper edge a line belongs: above it for a heading that
    /// stays.
    pub fn place(&self, line: usize) -> f64 {
        self.lines.borrow().top(line) - self.scrolled()
    }

    /// How far below the upper edge a line is drawn.
    pub fn y(&self, line: usize) -> f64 {
        match self.lines.borrow().pinned(self.scrolled()) {
            Some((head, y)) if head == line => y,
            _ => self.place(line),
        }
    }

    /// The lines in view, from the first to behind the last.
    pub fn in_view(&self) -> std::ops::Range<usize> {
        let (lines, scrolled) = (self.lines.borrow(), self.scrolled());
        lines.at(scrolled)..(lines.at(scrolled + self.view()) + 1).min(lines.lines.len())
    }

    /// Where a line is in the window.
    pub fn bounds(&self, line: usize) -> Bounds<Pixels> {
        let (view, y) = (self.scroll.bounds(), self.y(line));
        let lines = self.lines.borrow();
        Bounds::new(
            view.origin + point(px(0.), Pixels::from(y)),
            size(lines.width, Pixels::from(lines.height(line))),
        )
    }
}

/// A line that has to be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub line: usize,
    /// The mouse is in it.
    pub hovered: bool,
    /// It covers others.
    pub pinned: bool,
}

type RenderLine = Box<dyn Fn(Place, &mut Window, &mut App) -> AnyElement>;

pub struct Column {
    state: ColumnState,
    render: RenderLine,
    interactivity: Interactivity,
}

/// `render` makes a line, which gets the whole width and its height.
#[track_caller]
pub fn column(
    id: impl Into<ElementId>,
    state: &ColumnState,
    render: impl Fn(Place, &mut Window, &mut App) -> AnyElement + 'static,
) -> Column {
    let mut interactivity = Interactivity::new();
    interactivity.element_id = Some(id.into());
    let column = Column { state: state.clone(), render: Box::new(render), interactivity };
    column.size_full().overflow_y_scroll().track_scroll(&state.scroll)
}

impl Styled for Column {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.interactivity.base_style
    }
}

impl InteractiveElement for Column {
    fn interactivity(&mut self) -> &mut Interactivity {
        &mut self.interactivity
    }
}

impl StatefulInteractiveElement for Column {}

impl Column {
    /// Finds out how high the texts are, if anything they depend on changed.
    fn measure(&self, room: gpui::Size<Pixels>, window: &mut Window, cx: &mut App) {
        let texts = {
            let lines = self.state.lines.borrow();
            if lines.measured == Some(room) {
                return;
            }
            lines.texts.clone()
        };
        // The scrollbar needs a place of its own, but only when there is one.
        for width in [room.width, room.width - SCROLLBAR] {
            let heights: Vec<f64> = texts
                .iter()
                .map(|line| {
                    let place = Place { line: *line, hovered: false, pinned: false };
                    let space = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
                    (self.render)(place, window, cx).layout_as_root(space, window, cx).height.to_f64()
                })
                .collect();
            let mut lines = self.state.lines.borrow_mut();
            lines.place(&heights);
            lines.width = width;
            lines.measured = Some(room);
            if lines.end() <= room.height.to_f64() {
                break;
            }
        }
    }
}

impl Element for Column {
    type RequestLayoutState = ();
    type PrepaintState = (Option<Hitbox>, Vec<AnyElement>);

    fn id(&self) -> Option<ElementId> {
        self.interactivity.element_id.clone()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.interactivity.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let layout = self.interactivity.request_layout(id, inspector, window, cx, |style, window, cx| {
            window.request_layout(style, None, cx)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.measure(bounds.size, window, cx);
        let view = bounds.size.height.to_f64();
        let end = {
            let lines = self.state.lines.borrow();
            if let Some(goal) = self.state.goal.get() {
                let scrolled = -self.state.scroll.offset().y.to_f64();
                self.state.scroll_to(lines.scrolled_to(goal, scrolled, view));
            }
            lines.end()
        };
        let (state, render) = (&self.state, &self.render);
        let content = size(bounds.size.width, Pixels::from(end));
        self.interactivity.prepaint(
            id,
            inspector,
            bounds,
            content,
            window,
            cx,
            |_, offset, hitbox, window, cx| {
                let scrolled = -offset.y.to_f64();
                // Making a line can ask for the state.
                let (width, wanted) = {
                    let lines = state.lines.borrow();
                    let pinned = lines.pinned(scrolled);
                    let range = lines.at(scrolled)..(lines.at(scrolled + view) + 1).min(lines.lines.len());
                    let is_pinned = |line: usize| pinned.is_some_and(|(head, _)| head == line);
                    let inline = range.filter(|line| !is_pinned(*line));
                    let inline =
                        inline.map(|line| (line, lines.top(line) - scrolled, lines.height(line), false));
                    let pinned = pinned.map(|(head, y)| (head, y, lines.height(head), true));
                    (lines.width, inline.chain(pinned).collect::<Vec<_>>())
                };
                let mouse = Some(window.mouse_position()).filter(|mouse| bounds.contains(mouse));
                let covered =
                    wanted.last().filter(|(.., pinned)| *pinned).map_or(0., |(_, y, height, _)| y + height);
                let mut elements = Vec::with_capacity(wanted.len());
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for (line, y, height, pinned) in wanted {
                        let origin = bounds.origin + point(px(0.), Pixels::from(y));
                        let room = size(width, Pixels::from(height));
                        let hovered = mouse.is_some_and(|mouse| {
                            Bounds::new(origin, room).contains(&mouse)
                                && (pinned || (mouse.y - bounds.top()).to_f64() >= covered)
                        });
                        let mut element = render(Place { line, hovered, pinned }, window, cx);
                        element.layout_as_root(room.map(AvailableSpace::Definite), window, cx);
                        element.prepaint_at(origin, window, cx);
                        elements.push(element);
                    }
                });
                (hitbox, elements)
            },
        )
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (hitbox, elements): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.interactivity.paint(id, inspector, bounds, hitbox.as_ref(), window, cx, |_, window, cx| {
            // The heading that stays comes last, above the others.
            for element in elements {
                element.paint(window, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two sections with three rows each, and something below them.
    fn lines() -> Lines {
        let section = [Line::Head(30.), Line::Row(26.), Line::Row(26.), Line::Row(26.), Line::End(7.)];
        let mut lines = Lines::new([&section[..], &section[..], &[Line::Text]].concat());
        lines.place(&[40.]);
        lines.measured = Some(size(px(200.), px(100.)));
        lines
    }

    #[test]
    fn a_heading_stays_until_the_next_one_pushes_it_out() {
        let lines = lines();
        assert_eq!(lines.end(), 115. * 2. + 40. + FOOT);
        assert_eq!(lines.pinned(0.), None, "it is where it belongs");
        assert_eq!(lines.pinned(1.), Some((0, 0.)));
        assert_eq!(lines.pinned(84.), Some((0, 0.)));
        assert_eq!(lines.pinned(100.), Some((0, -16.)));
        assert_eq!(lines.pinned(115.), None);
        assert_eq!(lines.pinned(116.), Some((5, 0.)));
        assert_eq!(lines.pinned(235.), None, "what comes after the last section is in none");
    }

    #[test]
    fn a_place_belongs_to_one_line() {
        let lines = lines();
        for (y, line) in [(0., 0), (29.9, 0), (30., 1), (114., 4), (115., 5), (231., 10), (9999., 11)] {
            assert_eq!(lines.at(y), line, "{y}");
        }
    }

    #[test]
    fn a_line_comes_into_view_from_behind_the_heading() {
        let lines = lines();
        let to = |line, scrolled| lines.scrolled_to(Goal::InView(line), scrolled, 100.);
        assert_eq!(to(2, 0.), 0., "already there");
        assert_eq!(to(3, 0.), 8.);
        assert_eq!(to(2, 80.), 26., "just below the heading");
        assert_eq!(to(5, 150.), 115., "a heading is at the top itself");
        assert_eq!(to(10, 0.), 170., "nothing stays above what is in no section");
        assert_eq!(to(0, 90.), 0.);
    }

    #[test]
    fn a_line_stays_where_it_was() {
        let lines = lines();
        let to = |line, y| lines.scrolled_to(Goal::At(line, y), 0., 100.);
        assert_eq!(to(5, 0.), 115.);
        assert_eq!(to(6, 40.), 105.);
        assert_eq!(to(1, 90.), 0., "not above the first");
        assert_eq!(to(10, 0.), 182., "and not below the last");
    }

    #[test]
    fn lines_change_twice_before_they_are_drawn() {
        let rows = |count| vec![Line::Row(26.); count];
        let column = ColumnState::default();
        column.set_lines(rows(100));
        column.scroll_to(500.);
        assert_eq!((column.in_view().start, column.place(19)), (19, -6.));
        // Ten more above.
        column.set_lines(rows(110));
        column.put(29, -6.);
        assert_eq!((column.in_view().start, column.place(29)), (29, -6.), "as it will be");
        column.set_lines(rows(110));
        assert_eq!(column.place(29), -6., "also when nobody says where to");
    }

    #[test]
    fn a_line_far_down_is_at_its_place() {
        let mut rows = vec![Line::Head(30.)];
        rows.extend(std::iter::repeat_n(Line::Row(26.), 1_000_000));
        let lines = Lines::new(rows);
        assert_eq!(lines.top(1_000_000), 30. + 26. * 999_999.);
        assert_eq!(lines.at(lines.top(777_777)), 777_777);
    }
}
