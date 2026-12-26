use futures::channel::oneshot;
use gpui::{
    div, prelude::*, px, App, Entity, FocusHandle, Focusable as _, SharedString, Subscription, Window,
};

use super::modal::{actions, message, title};
use super::{close_modal, open_modal, Answer, Modal, ModalId};
use crate::texts::Translate as _;
use crate::ui::{Button, ButtonKind, FieldEvent, TextField};

/// Asks whether to do something.
pub struct ConfirmDialog {
    title: SharedString,
    message: Option<SharedString>,
    confirm: Option<SharedString>,
    danger: bool,
}

impl ConfirmDialog {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), message: None, confirm: None, danger: false }
    }

    /// Each line of it stays one.
    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Instead of "OK".
    pub fn confirm_label(mut self, label: impl Into<SharedString>) -> Self {
        self.confirm = Some(label.into());
        self
    }

    /// It loses something.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn ask(self, window: &mut Window, cx: &mut App) -> Answer<bool> {
        let (sender, answer) = Answer::new();
        let focus = cx.focus_handle();
        open(self, Asking::Confirm(sender), focus.clone(), focus, window, cx);
        answer
    }
}

/// Asks for a line of text.
pub struct PromptDialog {
    dialog: ConfirmDialog,
    value: SharedString,
    placeholder: SharedString,
}

impl PromptDialog {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            dialog: ConfirmDialog::new(title),
            value: SharedString::default(),
            placeholder: SharedString::default(),
        }
    }

    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.dialog = self.dialog.message(message);
        self
    }

    pub fn confirm_label(mut self, label: impl Into<SharedString>) -> Self {
        self.dialog = self.dialog.confirm_label(label);
        self
    }

    /// What is in the field at first, all of it selected.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into();
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Nothing typed is an answer too, and not the same as none.
    pub fn ask(self, window: &mut Window, cx: &mut App) -> Answer<Option<SharedString>> {
        let (sender, answer) = Answer::new();
        let field = cx.new(|cx| {
            let field = TextField::new(self.dialog.title.clone(), window, cx).in_dialog();
            let field = field.placeholder(self.placeholder, window, cx);
            field.set_text(self.value, window, cx);
            field.select_all(window, cx);
            field
        });
        let first = field.focus_handle(cx);
        let confirm = cx.focus_handle();
        open(self.dialog, Asking::Prompt(sender, field), first, confirm, window, cx);
        answer
    }
}

enum Asking {
    Confirm(oneshot::Sender<bool>),
    Prompt(oneshot::Sender<Option<SharedString>>, Entity<TextField>),
}

struct ConfirmView {
    dialog: ConfirmDialog,
    /// `None` once it is answered. Without an answer it is a no.
    asking: Option<Asking>,
    confirm: FocusHandle,
    id: ModalId,
    _submit: Option<Subscription>,
}

fn open(
    dialog: ConfirmDialog,
    asking: Asking,
    first: FocusHandle,
    confirm: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let label = dialog.title.clone();
    let view = cx.new(|cx| {
        let submit = match &asking {
            Asking::Confirm(_) => None,
            Asking::Prompt(_, field) => {
                Some(cx.subscribe_in(field, window, |this: &mut ConfirmView, _, event, window, cx| {
                    if *event == FieldEvent::Submit {
                        this.accept(window, cx);
                    }
                }))
            }
        };
        ConfirmView { dialog, asking: Some(asking), confirm, id: ModalId::NONE, _submit: submit }
    });
    let modal = Modal::new(label, view.clone(), first).close_on_backdrop();
    let id = open_modal(modal, window, cx);
    view.update(cx, |view, _| view.id = id);
}

impl ConfirmView {
    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Perhaps nobody waits any more.
        match self.asking.take() {
            Some(Asking::Confirm(sender)) => drop(sender.send(true)),
            Some(Asking::Prompt(sender, field)) => drop(sender.send(Some(field.read(cx).text(cx)))),
            None => return,
        }
        self.close(window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.defer(cx, move |window, cx| close_modal(id, window, cx));
    }
}

impl Render for ConfirmView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dialog = &self.dialog;
        let kind = if dialog.danger { ButtonKind::Danger } else { ButtonKind::Primary };
        let field = match &self.asking {
            Some(Asking::Prompt(_, field)) => Some(field.clone()),
            _ => None,
        };
        let confirm = dialog.confirm.clone().unwrap_or_else(|| cx.t("modal.confirm"));
        let confirm = Button::new("confirm", confirm).kind(kind).track_focus(&self.confirm);
        let cancel = Button::new("cancel", cx.t("common.cancel")).kind(ButtonKind::Ghost);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title(dialog.title.clone(), cx))
            .children(dialog.message.clone().map(|text| message(text, cx)))
            .children(field)
            .child(
                actions()
                    .child(cancel.on_click(cx.listener(|this, _, window, cx| this.close(window, cx))))
                    .child(confirm.on_click(cx.listener(|this, _, window, cx| this.accept(window, cx)))),
            )
    }
}
