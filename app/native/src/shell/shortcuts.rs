//! What can be done with the keyboard.

use gpui::{div, prelude::*, px, App, Context, FocusHandle, Window};

use super::parts::simple_dialog;
use crate::overlay::{actions, title};
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{key_cap, Button, ButtonKind};

struct Shortcuts {
    close: FocusHandle,
}

pub fn open(window: &mut Window, cx: &mut App) {
    let label = cx.t("shortcuts.title");
    simple_dialog(label, |close| Shortcuts { close }, |modal| modal, window, cx);
}

impl Render for Shortcuts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Only those that exist.
        let shortcuts = [
            ("Ctrl + O", cx.t("shortcuts.open")),
            ("Ctrl + Tab", cx.t("shortcuts.nextTab")),
            ("Alt + ← / →", cx.t("shortcuts.history")),
            ("Alt + 1…9", cx.t("shortcuts.favorites")),
            ("Ctrl + F", cx.t("shortcuts.find")),
            ("Ctrl + Alt + F", cx.t("shortcuts.filter")),
            ("↑ / ↓", cx.t("shortcuts.moveRows")),
            ("Space", cx.t("shortcuts.stage")),
            ("Ctrl + Enter", cx.t("shortcuts.commit")),
            ("Ctrl + `", cx.t("shortcuts.terminal")),
            ("← / → / ↑ / ↓", cx.t("shortcuts.splitter")),
            ("Esc", cx.t("shortcuts.escape")),
        ];
        let rows = shortcuts.map(|(keys, what)| {
            div()
                .flex()
                .gap(px(10.))
                .min_h(px(19.6))
                .child(div().flex_none().pt(px(1.)).child(key_cap(keys, cx)))
                .child(div().flex_1().min_w_0().text_color(tokens(cx).fg_dim).child(what))
        });
        let close = Button::new("close", cx.t("common.close"))
            .kind(ButtonKind::Ghost)
            .track_focus(&self.close)
            .on_click(super::parts::close_top);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title(cx.t("shortcuts.title"), cx))
            .child(div().flex().flex_col().gap(px(6.)).children(rows))
            .child(actions().child(close))
    }
}
