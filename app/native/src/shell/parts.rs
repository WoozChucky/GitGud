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
        .font_weight(tokens.medium)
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
