//! Asks before something happens and shows exactly what. That can be long, so it
//! scrolls by itself, and both answers stay visible.

use std::future::Future;

use futures::channel::oneshot;
use gpui::{
    div, point, prelude::*, px, App, FocusHandle, KeyDownEvent, Pixels, Role, ScrollHandle, SharedString,
    Window,
};
use gpui_base::TestSupportExt as _;

use crate::overlay::{actions, close_modal, open_modal, title, Modal, ModalId};
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{mono, Button, ButtonKind};

const HIGHEST: Pixels = px(180.);
/// How far Up and Down scroll.
const STEP: Pixels = px(34.);

pub(super) struct Question {
    pub title: SharedString,
    pub hint: Option<SharedString>,
    /// Each line of it stays one.
    pub what: SharedString,
    pub confirm: SharedString,
}

pub(super) struct QuestionView {
    question: Question,
    /// `None` once it is answered.
    answer: Option<oneshot::Sender<bool>>,
    first: FocusHandle,
    pub(super) scroll: ScrollHandle,
    id: Option<ModalId>,
}

impl Question {
    /// `false` also when the dialog is closed in any other way.
    pub(super) fn ask(self, window: &mut Window, cx: &mut App) -> impl Future<Output = bool> + use<> {
        let (sender, answer) = oneshot::channel();
        let (label, first) = (self.title.clone(), cx.focus_handle());
        let view = cx.new(|_| QuestionView {
            question: self,
            answer: Some(sender),
            first: first.clone(),
            scroll: ScrollHandle::new(),
            id: None,
        });
        let modal = Modal::new(label, view.clone(), first).close_on_backdrop();
        let id = open_modal(modal, window, cx);
        view.update(cx, |view, _| view.id = Some(id));
        async move { answer.await.unwrap_or_default() }
    }
}

impl QuestionView {
    fn close(&mut self, is_wanted: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(answer) = self.answer.take() {
            // Perhaps nobody waits any more.
            let _ = answer.send(is_wanted);
        }
        if let Some(id) = self.id {
            window.defer(cx, move |window, cx| close_modal(id, window, cx));
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let by = match event.keystroke.key.as_str() {
            "up" => STEP,
            "down" => -STEP,
            "pageup" => HIGHEST - STEP,
            "pagedown" => STEP - HIGHEST,
            _ => return,
        };
        let (now, most) = (self.scroll.offset(), self.scroll.max_offset());
        self.scroll.set_offset(point(now.x, (now.y + by).max(-most.y).min(px(0.))));
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for QuestionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let Question { title: label, hint, what, confirm } = &self.question;
        let cancel = Button::new("cancel", cx.t("common.cancel")).kind(ButtonKind::Ghost);
        let confirm = Button::new("confirm", confirm.clone()).kind(ButtonKind::Primary);
        div()
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title(label.clone(), cx))
            .children(hint.clone().map(|hint| div().text_color(tokens.fg_dim).child(hint)))
            .child(
                mono(div(), cx)
                    .id("what")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(what.clone())
                    .max_h(HIGHEST)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(10.))
                    .py(px(8.))
                    .bg(tokens.bg)
                    .border_1()
                    .border_color(tokens.border)
                    .rounded(tokens.radius_sm)
                    .text_size(tokens.text_md)
                    .child(what.clone()),
            )
            .child(
                actions()
                    .child(cancel.on_click(cx.listener(|this, _, window, cx| this.close(false, window, cx))))
                    .child(
                        confirm
                            .track_focus(&self.first)
                            .on_click(cx.listener(|this, _, window, cx| this.close(true, window, cx))),
                    ),
            )
    }
}
