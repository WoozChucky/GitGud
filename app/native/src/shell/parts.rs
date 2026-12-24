use gpui::{div, prelude::*, px, App, ClickEvent, Div, FocusHandle, SharedString, Window};

use crate::overlay::{self, Modal};
use crate::theme::tokens;

/// The head of a pane.
pub fn pane_head(cx: &App) -> Div {
    let tokens = tokens(cx);
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(44.))
        .px(px(12.))
        .bg(tokens.bg_alt)
        .border_b_1()
        .border_color(tokens.border)
}

/// What stands in such a head and takes the room that is left.
pub fn pane_title(text: impl Into<SharedString>, cx: &App) -> Div {
    div().flex_1().min_w_0().truncate().font_weight(tokens(cx).medium).child(text.into())
}

/// A dialog that only shows something. `view` gets the focus of its button
/// that closes it.
pub fn simple_dialog<V: Render>(
    label: SharedString,
    view: impl FnOnce(FocusHandle) -> V + 'static,
    look: impl FnOnce(Modal) -> Modal + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    // Once the click or the key is over that asks for it.
    window.defer(cx, move |window, cx| {
        let first = cx.focus_handle();
        let view = cx.new(|_| view(first.clone()));
        overlay::open_modal(look(Modal::new(label, view, first).close_on_backdrop()), window, cx);
    });
}

/// For a button in the dialog on top.
pub fn close_top(_: &ClickEvent, window: &mut Window, cx: &mut App) {
    window.defer(cx, overlay::close_top_modal);
}
