//! The keys that scroll a text, as in a browser.

use gpui::{point, px, KeyDownEvent, Pixels, ScrollHandle, Window};

/// What the arrows move.
const STEP: Pixels = px(40.);

/// Scrolls `scroll` if this key does so. Give it no key that somebody else has
/// a use for: a field moves its cursor with them. `with_space` when no button
/// has the keyboard, which it would press.
pub fn scroll_by_key(
    event: &KeyDownEvent,
    with_space: bool,
    scroll: &ScrollHandle,
    window: &mut Window,
) -> bool {
    let key = &event.keystroke;
    let held = key.modifiers;
    if held.control || held.alt || held.platform || (held.shift && key.key != "space") {
        return false;
    }
    let (offset, most) = (scroll.offset(), scroll.max_offset().y);
    // Some of what was read stays in view.
    let page = (scroll.bounds().size.height * 0.875).max(STEP);
    let to = match key.key.as_str() {
        "down" => offset.y - STEP,
        "up" => offset.y + STEP,
        "pagedown" => offset.y - page,
        "pageup" => offset.y + page,
        "space" if with_space && held.shift => offset.y + page,
        "space" if with_space => offset.y - page,
        "home" => px(0.),
        "end" => -most,
        _ => return false,
    };
    let to = to.clamp(-most.max(px(0.)), px(0.));
    if to != offset.y {
        scroll.set_offset(point(offset.x, to));
        window.refresh();
    }
    true
}
