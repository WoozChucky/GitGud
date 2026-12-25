use std::rc::Rc;
use std::time::Duration;

use gpui::{
    deferred, div, prelude::*, px, Animation, AnimationExt as _, App, Element, Role, SharedString, Task,
    Window,
};
use gpui_base::{Easing, TestSupportExt as _};

use super::{layer, Overlay};
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{Button, Icon, IconName, Live, Press};

/// A message in the corner that goes by itself.
#[derive(Clone)]
pub struct Toast {
    message: SharedString,
    is_error: bool,
    action: Option<Action>,
}

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
struct Action {
    label: SharedString,
    hint: SharedString,
    act: Act,
}

impl Toast {
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self { message: message.into(), is_error: false, action: None }
    }

    /// Stays longer.
    pub fn error(message: impl Into<SharedString>) -> Self {
        Self { message: message.into(), is_error: true, action: None }
    }

    /// Something to do about it. It stays longer then, but goes all the same, so
    /// there has to be another way to the same.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        hint: impl Into<SharedString>,
        act: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(Action { label: label.into(), hint: hint.into(), act: Rc::new(act) });
        self
    }

    fn time(&self) -> Duration {
        Duration::from_millis(match self.action {
            Some(_) => 12000,
            None if self.is_error => 8000,
            None => 3500,
        })
    }
}

pub(super) struct Shown {
    id: u64,
    toast: Toast,
    _timer: Task<()>,
}

impl Overlay {
    pub(super) fn show_toast(&mut self, toast: Toast, cx: &mut Context<Self>) {
        let (id, time) = (self.next(), toast.time());
        // The timer of the message before this one goes with it.
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| this.close_toast(id, cx));
        });
        self.toast = Some(Shown { id, toast, _timer: timer });
        cx.notify();
    }

    fn close_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.toast.as_ref().is_some_and(|toast| toast.id == id) {
            self.toast = None;
            cx.notify();
        }
    }
}

impl Shown {
    pub fn element(&self, cx: &mut Context<Overlay>) -> impl IntoElement + use<> {
        let tokens = tokens(cx);
        let (id, this) = (self.id, cx.weak_entity());
        let label = cx.t("toasts.close");
        let mut close = Press::new("close", label.clone());
        close.tooltip = Some(label);
        close.on_click = Some(Box::new(move |_, _, cx| {
            let _ = this.update(cx, |this, cx| this.close_toast(id, cx));
        }));
        let close = close
            .element(0., tokens.radius_sm)
            .justify_center()
            .size(px(20.))
            .rounded(tokens.radius_sm)
            .text_color(tokens.fg_dim)
            .hover(|style| style.bg(tokens.btn_bg_hover).text_color(tokens.fg))
            .active(|style| style.bg(tokens.btn_bg_active))
            .child(Icon::new(IconName::Cross).size(px(12.)));
        let act = self.toast.action.clone().map(|Action { label, hint, act }| {
            let this = cx.weak_entity();
            let button = Button::new("act", label).tooltip(hint).on_click(move |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.close_toast(id, cx));
                act(window, cx);
            });
            Live::quiet(div().flex_none().child(button))
        });
        let card = card(&self.toast, cx).children(act).child(Live::quiet(close.into_element()));
        // Each message comes in anew.
        let enter =
            Animation::new(Duration::from_millis(180)).with_easing(|part| Easing::EaseOut.sample(part));
        let card = card.with_animation(("toast", id), enter, |card, part| {
            card.opacity(part).bottom(px(18. - 10. * (1. - part)))
        });
        deferred(div().absolute().inset_0().child(card)).with_priority(layer::TOAST)
    }
}

/// Without its close button.
fn card(toast: &Toast, cx: &App) -> Live<impl Element + ParentElement + Styled + use<>> {
    let tokens = tokens(cx);
    let Toast { message, is_error, .. } = toast.clone();
    let colour = if is_error { tokens.red } else { tokens.accent };
    let icon = if is_error { IconName::Cross } else { IconName::Check };
    let card = crate::ui::text(cx)
        .id("toast")
        .test_support()
        .role(if is_error { Role::Alert } else { Role::Status })
        .aria_label(message.clone())
        .occlude()
        .absolute()
        .bottom(px(18.))
        .right(px(18.))
        .max_w(px(480.))
        .flex()
        .items_center()
        .gap(px(10.))
        .py(px(10.))
        .pr(px(10.))
        .pl(px(14.))
        .bg(tokens.bg_alt)
        .border_1()
        .border_color(colour)
        .rounded(tokens.radius_md)
        .child(Icon::new(icon).colour(colour))
        .child(div().flex_1().min_w_0().child(message));
    if is_error {
        Live::assertive(card)
    } else {
        Live::polite(card)
    }
}

#[cfg(test)]
mod tests {
    use gpui::accesskit::Live as Told;
    use gpui_kit::TestAppContext;

    use super::*;

    #[gpui_kit::test]
    fn a_message_is_told_to_screen_readers(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::theme::init(cx);
            assert_eq!(card(&Toast::new("Pushed"), cx).told(), Some(Told::Polite));
            assert_eq!(card(&Toast::error("Refused"), cx).told(), Some(Told::Assertive));
        });
    }
}
