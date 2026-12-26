//! What gets the keyboard is brought into view, as in a browser. GPUI only
//! draws the ring where it is, even when that is not to be seen.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    canvas, point, prelude::*, px, App, Bounds, DispatchPhase, Global, Pixels, ScrollEvent, ScrollHandle,
    Window,
};

#[derive(Default)]
struct Sight {
    /// A key was pressed after the last picture.
    is_pressed: bool,
    /// This is the picture after a key.
    is_after_key: bool,
    /// Where the ring is in this picture.
    ring: Option<Bounds<Pixels>>,
    /// How much stays above it while it is scrolled, besides what stays above
    /// everything.
    above: Pixels,
    /// Where something is that belongs at the top.
    top: Option<Bounds<Pixels>>,
    /// Where something is that has to stay, and how far it has moved.
    moved: Option<(Bounds<Pixels>, Pixels)>,
}

impl Global for Sight {}

pub(super) fn key_pressed(cx: &mut App) {
    cx.default_global::<Sight>().is_pressed = true;
}

/// Belongs into every picture before everything else.
pub(super) fn begin() -> impl IntoElement {
    let begin = |_, _: &mut Window, cx: &mut App| {
        let sight = cx.default_global::<Sight>();
        sight.is_after_key = std::mem::take(&mut sight.is_pressed);
        (sight.ring, sight.above, sight.top, sight.moved) = (None, px(0.), None, None);
    };
    let listen = |_, (), window: &mut Window, _: &mut App| {
        window.on_mouse_event(|_: &ScrollEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                // Whoever turns the wheel wants to see something else.
                cx.default_global::<Sight>().is_pressed = false;
            }
        });
    };
    canvas(begin, listen).absolute().size_0()
}

/// Belongs into every ring.
pub(super) fn mark() -> impl IntoElement {
    let mark = |bounds, _: &mut Window, cx: &mut App| {
        let sight = cx.default_global::<Sight>();
        if sight.is_after_key {
            sight.ring = Some(bounds);
        }
    };
    canvas(mark, |_, _, _, _| ()).absolute().inset_0()
}

/// The same for what is laid out by itself and may not even be drawn yet.
pub(super) fn want(place: Bounds<Pixels>, cx: &mut App) {
    cx.default_global::<Sight>().ring = Some(place);
}

/// While this place is scrolled, something so high stays above it.
pub(super) fn covers(place: Bounds<Pixels>, height: Pixels, cx: &mut App) {
    let sight = cx.default_global::<Sight>();
    if sight.ring.is_some_and(|ring| place.contains(&ring.center())) {
        sight.above += height;
    }
}

/// Belongs into what somebody may be led to: when they were, it comes to the
/// top of what scrolls, below what stays there.
pub fn to_top(is_led: &Rc<Cell<bool>>) -> impl IntoElement {
    let is_led = is_led.clone();
    let mark = move |place, _: &mut Window, cx: &mut App| {
        if is_led.take() {
            cx.default_global::<Sight>().top = Some(place);
        }
    };
    canvas(mark, |_, _, _, _| ()).absolute().inset_0()
}

/// Where the lines of a list were in the last picture, by which one of them can
/// stay there when others come or go above it.
#[derive(Default)]
pub struct Stay {
    /// Below the edge of what scrolls.
    tops: RefCell<HashMap<u64, Pixels>>,
    held: Cell<Option<(u64, Pixels)>>,
}

impl Stay {
    /// Before the lines are made, which can happen several times for a picture.
    pub fn begin(&self) {
        self.tops.borrow_mut().clear();
    }

    /// Belongs behind the lines. What has not come by then does not come.
    pub fn end(self: &Rc<Self>) -> impl IntoElement {
        let this = self.clone();
        canvas(move |_, _, _| this.held.set(None), |_, _, _, _| ()).absolute().size_0()
    }

    /// Before the lines change: the first of these that is `below` the edge will
    /// be where it is now.
    pub fn hold(&self, lines: impl IntoIterator<Item = u64>, below: Pixels) {
        let tops = self.tops.borrow();
        let mut known = lines.into_iter().filter_map(|line| Some((line, *tops.get(&line)?)));
        self.held.set(known.find(|(_, top)| *top >= below));
    }

    /// Whether a line begins so far below the edge.
    pub fn is_below(&self, line: u64, below: Pixels) -> bool {
        self.tops.borrow().get(&line).is_some_and(|top| *top >= below)
    }

    /// Belongs into each of the lines.
    pub fn line(self: &Rc<Self>, line: u64) -> impl IntoElement {
        let this = self.clone();
        let mark = move |place: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let top = place.top() - window.content_mask().bounds.top();
            this.tops.borrow_mut().insert(line, top);
            if let Some((_, was)) = this.held.get().filter(|(held, _)| *held == line) {
                this.held.set(None);
                cx.default_global::<Sight>().moved = Some((place, top - was));
            }
        };
        canvas(mark, |_, _, _, _| ()).absolute().inset_0()
    }
}

const AIR: Pixels = px(4.);

/// Belongs into a part of something that scrolls, as its last child. Does what
/// [`in_sight`] does for what is in this part. `covered` is how much stays at
/// the top, above the rest.
pub(crate) fn part_in_sight(scroll: &ScrollHandle, covered: Pixels) -> impl IntoElement {
    let scroll = scroll.clone();
    let look = move |part: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let sight = cx.default_global::<Sight>();
        let is_in = |place: &Bounds<Pixels>| part.contains(&place.center());
        let (ring, top) = (sight.ring.filter(is_in), sight.top.filter(is_in));
        let view = scroll.bounds();
        let edge = view.top() + covered + sight.above;
        let moved = sight.moved.take_if(|(place, _)| is_in(place)).map(|(_, by)| by);
        let by = match (top, ring) {
            (Some(top), _) => view.top() + covered - top.top(),
            (None, None) if moved.is_some() => -moved.unwrap_or_default(),
            (None, Some(ring)) if ring.top() < edge => edge - ring.top() + AIR,
            (None, Some(ring)) if ring.bottom() > view.bottom() => view.bottom() - ring.bottom() - AIR,
            _ => return,
        };
        let offset = scroll.offset();
        let to = (offset.y + by).clamp(-scroll.max_offset().y, px(0.));
        if to != offset.y {
            scroll.set_offset(point(offset.x, to));
            window.defer(cx, |window, _| window.refresh());
        }
    };
    canvas(look, |_, _, _, _| ()).absolute().inset_0()
}

/// What is at this place and above it became so much higher. Whoever draws it
/// has drawn it where it was, and what scrolls follows for the next picture.
pub(super) fn stay(place: Bounds<Pixels>, by: Pixels, cx: &mut App) {
    let sight = cx.default_global::<Sight>();
    let before = sight.moved.map_or(px(0.), |(_, by)| by);
    sight.moved = Some((place, before + by));
}

/// Also says by how much this has moved what has to stay.
pub(super) fn while_drawing<T>(cx: &mut App, draw: impl FnOnce(&mut App) -> T) -> (T, Pixels) {
    let moved = |cx: &mut App| cx.default_global::<Sight>().moved.map_or(px(0.), |(_, by)| by);
    let before = moved(cx);
    let drawn = draw(cx);
    (drawn, moved(cx) - before)
}

/// Draws something that is above or below what has to stay, so that nothing
/// scrolls for it.
pub(super) fn aside<T>(cx: &mut App, draw: impl FnOnce(&mut App) -> T) -> T {
    let before = cx.default_global::<Sight>().moved;
    let drawn = draw(cx);
    cx.default_global::<Sight>().moved = before;
    drawn
}

/// Belongs behind something that scrolls and has controls in it, and not into
/// it. Scrolls to the one that has got the keyboard.
pub fn in_sight(scroll: &ScrollHandle) -> impl IntoElement {
    let scroll = scroll.clone();
    let look = move |_, window: &mut Window, cx: &mut App| {
        let sight = cx.default_global::<Sight>();
        let (view, offset, most) = (scroll.bounds(), scroll.offset(), scroll.max_offset().y);
        let content = Bounds::from_corners(
            point(view.left(), view.top() + offset.y),
            point(view.right(), view.bottom() + offset.y + most),
        );
        if most <= px(0.) {
            return;
        }
        let is_in = |place: &Bounds<Pixels>| content.contains(&place.center());
        let ring = sight.ring.filter(is_in);
        let by = match (ring, sight.moved.filter(|(place, _)| is_in(place))) {
            (Some(ring), _) if ring.top() < view.top() => view.top() - ring.top() + AIR,
            (Some(ring), _) if ring.bottom() > view.bottom() => view.bottom() - ring.bottom() - AIR,
            (_, Some((_, moved))) => {
                sight.moved = None;
                -moved
            }
            _ => return,
        };
        let to = (offset.y + by).clamp(-most, px(0.));
        if to != offset.y {
            scroll.set_offset(point(offset.x, to));
            // What is around it scrolls to where that is then.
            if let Some(ring) = ring {
                let ring = Bounds { origin: ring.origin + point(px(0.), to - offset.y), ..ring };
                cx.default_global::<Sight>().ring = Some(ring);
            }
            window.defer(cx, |window, _| window.refresh());
        }
    };
    canvas(look, |_, _, _, _| ()).absolute().size_0()
}
