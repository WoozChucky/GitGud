//! Rows below each other, of which only those in view are drawn. They stand in
//! something that scrolls, which has other things too, so this is no list of
//! its own.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    div, point, prelude::*, px, relative, size, AnyElement, App, AvailableSpace, Bounds, Element, ElementId,
    FocusHandle, GlobalElementId, InspectorElementId, LayoutId, Pixels, Style, Window,
};

use super::in_sight;

/// What the rows are, and what is known of those that are not drawn.
pub trait Listed: 'static {
    const GAP: Pixels;

    fn count(&self) -> usize;

    /// By this a row is known when others come or go above it.
    fn key(&self, at: usize) -> u64;

    /// May be a guess for one that was not drawn yet.
    fn height(&self, at: usize, width: Pixels, window: &mut Window, cx: &mut App) -> Pixels;

    /// One was drawn, and is so high.
    fn learn(&self, at: usize, width: Pixels, height: Pixels, window: &mut Window, cx: &mut App);

    /// Makes better guesses, for a short time. Whether it will go on with the
    /// next picture.
    fn measure(&self, _: Pixels, _: &mut Window, _: &mut App) -> bool {
        false
    }

    /// Those that have to be there although nobody sees them.
    fn besides(&self, seen: &Range<usize>, window: &Window, cx: &App) -> BTreeSet<usize>;

    fn draw(&self, at: usize, window: &mut Window, cx: &mut App) -> AnyElement;
}

/// The place where the user reads, from one picture to the next.
#[derive(Default)]
pub struct Reading {
    /// The first row in view and how high all above it was. None is the end of
    /// them, when all are above.
    first: Cell<Option<(Option<u64>, Pixels)>>,
    is_measuring: Cell<bool>,
}

pub struct InView<L> {
    pub(super) id: &'static str,
    pub(super) listed: Rc<L>,
    pub(super) reading: Rc<Reading>,
}

impl<L: Listed> Element for InView<L> {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let (listed, reading) = (self.listed.clone(), self.reading.clone());
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                AvailableSpace::MinContent => px(0.),
                AvailableSpace::MaxContent => px(720.),
            });
            reading.is_measuring.set(listed.measure(width, window, cx));
            let mut height = px(0.);
            for at in 0..listed.count() {
                height += listed.height(at, width, window, cx) + L::GAP;
            }
            size(width, (height - L::GAP).max(px(0.)))
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let view = window.content_mask().bounds;
        let (listed, reading, width) = (&*self.listed, &*self.reading, bounds.size.width);
        let count = listed.count();
        let mut laid_out = px(0.);
        let mut tops = Vec::with_capacity(count);
        for at in 0..count {
            tops.push(laid_out);
            laid_out += listed.height(at, width, window, cx) + L::GAP;
        }
        // What is in view stays there when what is above it became higher or
        // lower.
        let place = |of: Option<u64>| match of {
            Some(key) => tops.get((0..count).find(|at| listed.key(*at) == key)?).copied(),
            None => Some(laid_out),
        };
        let mut moved = reading.first.take().and_then(|(of, was)| Some(place(of)? - was)).unwrap_or_default();
        let start = bounds.top() - moved;
        let end_of = |at: usize| start + tops.get(at + 1).copied().unwrap_or(laid_out) - L::GAP;
        let begin = (0..count).find(|at| end_of(*at) >= view.top()).unwrap_or(count);
        let end = tops.partition_point(|top| start + *top <= view.bottom()).max(begin);
        let besides = listed.besides(&(begin..end), window, cx);

        let room = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
        let mut drawn = Vec::with_capacity(end - begin + besides.len());
        let (mut top, mut first, mut above) = (start, None, px(0.));
        for at in 0..count {
            let mut height = listed.height(at, width, window, cx);
            let is_seen = top + height >= view.top() && top <= view.bottom();
            let is_first = is_seen && first.is_none();
            let mut stays = px(0.);
            if is_seen || besides.contains(&at) {
                let mut element = listed.draw(at, window, cx);
                let real = element.layout_as_root(room, window, cx).height;
                listed.learn(at, width, real, window, cx);
                // Also of one above the view, which is there for the keyboard.
                if (is_first || first.is_none()) && top < view.top() {
                    stays = listed.height(at, width, window, cx) - height;
                    moved += stays;
                }
                let place = point(bounds.left(), top - stays);
                // Only the first one in view can move what is in view.
                if is_first {
                    let (_, by) = in_sight::while_drawing(cx, |cx| element.prepaint_at(place, window, cx));
                    stays += by;
                } else {
                    in_sight::aside(cx, |cx| element.prepaint_at(place, window, cx));
                }
                height = listed.height(at, width, window, cx);
                drawn.push(element);
            }
            if is_first {
                first = Some((Some(listed.key(at)), above));
            }
            above += height + L::GAP;
            top += height - stays + L::GAP;
        }
        if bounds.top() < view.top() {
            reading.first.set(first.or((top <= view.top()).then_some((None, above))));
        }
        if moved.abs() > px(0.5) {
            in_sight::stay(Bounds::new(point(bounds.left(), view.top()), size(px(1.), px(1.))), moved, cx);
        }
        if (above - laid_out).abs() > px(0.5) || moved.abs() > px(0.5) || reading.is_measuring.get() {
            window.defer(cx, |window, _| window.refresh());
        }
        drawn
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        drawn: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for element in drawn {
            element.paint(window, cx);
        }
    }
}

struct Row {
    /// Around everything in it, to know whether the keyboard is there.
    focus: FocusHandle,
    height: Option<(Pixels, Pixels)>,
}

/// What a panel keeps of its rows between two pictures.
#[derive(Clone, Default)]
pub struct RowsState {
    reading: Rc<Reading>,
    known: Rc<RefCell<HashMap<u64, Row>>>,
}

type Draw = Box<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;

/// The rows of a panel in the sidebar, or of something like it.
pub struct Rows {
    id: &'static str,
    keys: Vec<u64>,
    open: Option<u64>,
    state: RowsState,
    usual: Pixels,
    draw: Draw,
}

impl Rows {
    /// Each row has a key of its own, whatever else is in the list. `usual` is
    /// about how high one is. `draw` gets the place of a row among the keys. A
    /// screen reader only knows of rows that are drawn, so each has to say which
    /// one of how many it is.
    pub fn new(
        id: &'static str,
        state: &RowsState,
        keys: Vec<u64>,
        usual: Pixels,
        draw: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
        cx: &mut App,
    ) -> Self {
        let mut known = state.known.borrow_mut();
        if known.len() > keys.len() {
            let there: HashSet<_> = keys.iter().collect();
            known.retain(|key, _| there.contains(key));
        }
        for key in &keys {
            known.entry(*key).or_insert_with(|| Row { focus: cx.focus_handle(), height: None });
        }
        drop(known);
        Self { id, keys, open: None, state: state.clone(), usual, draw: Box::new(draw) }
    }

    /// This one is there also when nobody sees it, with what is being written in
    /// it.
    pub fn open(mut self, key: Option<u64>) -> Self {
        self.open = key;
        self
    }
}

impl IntoElement for Rows {
    type Element = InView<Self>;

    fn into_element(self) -> InView<Self> {
        InView { id: self.id, reading: self.state.reading.clone(), listed: Rc::new(self) }
    }
}

impl Listed for Rows {
    const GAP: Pixels = px(0.);

    fn count(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> u64 {
        self.keys.get(at).copied().unwrap_or_default()
    }

    fn height(&self, at: usize, width: Pixels, _: &mut Window, _: &mut App) -> Pixels {
        let known = self.state.known.borrow();
        let height = known.get(&self.key(at)).and_then(|row| row.height);
        // In another width that of before is still the best guess for a row that
        // is open.
        height
            .filter(|(of, _)| *of == width || self.open == Some(self.key(at)))
            .map_or(self.usual, |(_, height)| height)
    }

    fn learn(&self, at: usize, width: Pixels, height: Pixels, _: &mut Window, _: &mut App) {
        if let Some(row) = self.state.known.borrow_mut().get_mut(&self.key(at)) {
            row.height = Some((width, height));
        }
    }

    /// The window would take the keyboard for gone, and Tab goes to the next row
    /// or, from outside, to the first or the last.
    fn besides(&self, seen: &Range<usize>, window: &Window, cx: &App) -> BTreeSet<usize> {
        let known = self.state.known.borrow();
        let last = self.keys.len().saturating_sub(1);
        let mut besides = BTreeSet::from([0, last, seen.start.saturating_sub(1), seen.end.min(last)]);
        for (at, key) in self.keys.iter().enumerate() {
            if self.open == Some(*key) {
                besides.insert(at);
            }
            if known.get(key).is_some_and(|row| row.focus.contains_focused(window, cx)) {
                besides.extend([at.saturating_sub(1), at, (at + 1).min(last)]);
            }
        }
        besides
    }

    fn draw(&self, at: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let row = (self.draw)(at, window, cx);
        let focus = self.state.known.borrow().get(&self.key(at)).map(|row| row.focus.clone());
        div().w_full().when_some(focus, |this, focus| this.track_focus(&focus)).child(row).into_any_element()
    }
}
