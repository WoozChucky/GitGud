//! What gets the keyboard is brought into view, as in a browser. GPUI only
//! draws the ring where it is, even when that is not to be seen.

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
        sight.ring = None;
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

/// Belongs behind something that scrolls and has controls in it, and not into
/// it. Scrolls to the one that has got the keyboard.
pub fn in_sight(scroll: &ScrollHandle) -> impl IntoElement {
    const AIR: Pixels = px(4.);
    let scroll = scroll.clone();
    let look = move |_, window: &mut Window, cx: &mut App| {
        let Some(ring) = cx.default_global::<Sight>().ring else { return };
        let (view, offset, most) = (scroll.bounds(), scroll.offset(), scroll.max_offset().y);
        let content = Bounds::from_corners(
            point(view.left(), view.top() + offset.y),
            point(view.right(), view.bottom() + offset.y + most),
        );
        if most <= px(0.) || !content.contains(&ring.center()) {
            return;
        }
        let by = if ring.top() < view.top() {
            view.top() - ring.top() + AIR
        } else if ring.bottom() > view.bottom() {
            view.bottom() - ring.bottom() - AIR
        } else {
            return;
        };
        let to = (offset.y + by).clamp(-most, px(0.));
        if to != offset.y {
            scroll.set_offset(point(offset.x, to));
            // What is around it scrolls to where that is then.
            let ring = Bounds { origin: ring.origin + point(px(0.), to - offset.y), ..ring };
            cx.default_global::<Sight>().ring = Some(ring);
            window.defer(cx, |window, _| window.refresh());
        }
    };
    canvas(look, |_, _, _, _| ()).absolute().size_0()
}
