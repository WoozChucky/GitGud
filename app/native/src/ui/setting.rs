//! What pages with settings are made of.

use std::panic::Location;
use std::rc::Rc;

use gpui::{
    div, prelude::*, px, relative, AnyElement, App, ElementId, Entity, FocusHandle, Focusable, MouseButton,
    SharedString, Subscription, Task, Window,
};

use super::{FieldEvent, TextArea, TextField};
use crate::app::{self, tell_error};
use crate::bridge::{Epoch, Ticket};
use crate::overlay::error_box;
use crate::texts::Words;
use crate::theme::tokens;

/// Text that explains something, which screen readers find too. It has the place
/// in the code for an id, so in a list it needs a parent with one.
#[track_caller]
pub fn paragraph(text: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    let text = text.into();
    div()
        .id(ElementId::CodeLocation(*Location::caller()))
        .role(gpui::Role::Paragraph)
        .aria_label(text.clone())
        .child(text)
}

/// Settings that belong together, below a heading.
#[derive(IntoElement)]
pub struct SettingSection {
    id: ElementId,
    title: SharedString,
    hint: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl SettingSection {
    #[track_caller]
    pub fn new(title: impl Into<SharedString>) -> Self {
        let id = ElementId::CodeLocation(*Location::caller());
        Self { id, title: title.into(), hint: None, children: Vec::new() }
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl ParentElement for SettingSection {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for SettingSection {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let title = div()
            .id("title")
            .role(gpui::Role::Heading)
            .aria_label(self.title.clone())
            .mb(px(8.))
            .pb(px(6.))
            .border_b_1()
            .border_color(tokens.border)
            .text_size(tokens.text_xl)
            .font_weight(tokens.semibold)
            .child(self.title);
        let hint = self
            .hint
            .map(|hint| paragraph(hint).mb(px(10.)).line_height(relative(1.5)).text_color(tokens.fg_dim));
        div().id(self.id).mb(px(28.)).child(title).children(hint).children(self.children)
    }
}

/// A setting, with what it is at the left and its control at the right.
#[derive(IntoElement)]
pub struct SettingRow {
    label: SharedString,
    hint: Option<SharedString>,
    focus: Option<FocusHandle>,
    children: Vec<AnyElement>,
}

impl SettingRow {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), hint: None, focus: None, children: Vec::new() }
    }

    /// Below the control.
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// A press on the label goes there.
    pub fn is_for(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
}

impl ParentElement for SettingRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for SettingRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let hint = self.hint.map(|hint| {
            paragraph(hint).text_size(tokens.text_md).line_height(relative(1.4)).text_color(tokens.fg_dim)
        });
        let label = div().flex_none().w(px(200.)).pt(px(6.)).child(self.label).when_some(
            self.focus,
            |this, focus| {
                this.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    focus.focus(window, cx);
                    window.prevent_default();
                })
            },
        );
        let control = div().flex_1().min_w_0().flex().flex_col().gap(px(5.)).children(self.children);
        div().flex().items_start().gap(px(16.)).py(px(6.)).child(label).child(control.children(hint))
    }
}

enum Field {
    Line(Entity<TextField>),
    Area(Entity<TextArea>),
}

/// How saving something ended.
pub type Saved = Task<Result<(), String>>;

type Save = Rc<dyn Fn(String, &mut App) -> Saved>;

/// A text that is saved when it is left or with Enter, so that nothing half
/// typed is ever stored, and only when it is another one. What cannot be saved
/// stays, with the reason below it.
pub struct SettingText {
    field: Field,
    stored: SharedString,
    /// Is being saved.
    sent: Option<SharedString>,
    saves: Epoch,
    error: Option<SharedString>,
    save: Save,
    required: bool,
    is_over: bool,
    /// Whoever typed it meant the profile of then.
    ticket: Ticket,
    _changes: Vec<Subscription>,
}

impl Focusable for SettingText {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.field {
            Field::Line(field) => field.focus_handle(cx),
            Field::Area(field) => field.focus_handle(cx),
        }
    }
}

impl SettingText {
    /// `save` gets the text without blanks around it.
    pub fn new(
        label: impl Into<Words>,
        value: impl Into<SharedString>,
        save: impl Fn(String, &mut App) -> Saved + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextField::new(label, window, cx));
        let enter = cx.subscribe_in(&field, window, |this: &mut Self, _, event, window, cx| {
            if *event == FieldEvent::Submit {
                this.save(window, cx);
            }
        });
        Self::with(Field::Line(field), enter, value.into(), save, window, cx)
    }

    /// With several lines. Enter begins another one.
    pub fn area(
        label: impl Into<Words>,
        value: impl Into<SharedString>,
        save: impl Fn(String, &mut App) -> Saved + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextArea::new(label, window, cx).rows(3));
        let enter = cx.subscribe_in(&field, window, |this: &mut Self, _, event, window, cx| {
            if *event == FieldEvent::Submit {
                this.save(window, cx);
            }
        });
        Self::with(Field::Area(field), enter, value.into(), save, window, cx)
    }

    fn with(
        field: Field,
        enter: Subscription,
        stored: SharedString,
        save: impl Fn(String, &mut App) -> Saved + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            field,
            stored: stored.clone(),
            sent: None,
            saves: Epoch::default(),
            error: None,
            save: Rc::new(save),
            required: false,
            is_over: false,
            ticket: app::ticket(cx),
            _changes: Vec::new(),
        };
        this.show(stored, window, cx);
        let left = cx.on_blur(&this.focus_handle(cx), window, |this, window, cx| this.save(window, cx));
        // The page can go while the keyboard is still here.
        let gone = cx.on_release(|this, cx| {
            if let Some(text) = this.changed(cx) {
                tell_failure((this.save)(text, cx), cx);
            }
        });
        this._changes = vec![enter, left, gone];
        this
    }

    pub fn placeholder(self, text: impl Into<Words>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        self.set_placeholder(text, window, cx);
        self
    }

    pub fn set_placeholder(&self, text: impl Into<Words>, window: &mut Window, cx: &mut Context<Self>) {
        match &self.field {
            Field::Line(field) => field.update(cx, |field, cx| field.set_placeholder(text, window, cx)),
            Field::Area(field) => field.update(cx, |field, cx| field.set_placeholder(text, window, cx)),
        }
    }

    /// Nothing is never saved: what is stored comes back instead.
    pub fn set_required(&mut self, required: bool) {
        self.required = required;
    }

    /// What it was for is removed: the text in it does not count any more.
    pub fn end(&mut self) {
        (self.is_over, self.error) = (true, None);
    }

    /// Whether it has a text that is not saved yet, or could not be.
    pub fn is_unsaved(&self) -> bool {
        !self.is_over && (self.sent.is_some() || self.error.is_some())
    }

    pub fn text(&self, cx: &App) -> SharedString {
        match &self.field {
            Field::Line(field) => field.read(cx).text(cx),
            Field::Area(field) => field.read(cx).text(cx),
        }
    }

    /// This is stored now, and is what is shown, unless somebody typed
    /// something else.
    pub fn set(&mut self, value: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.into();
        if value == self.stored {
            return;
        }
        let is_shown = !self.is_unsaved() && self.text(cx).trim() == &*self.stored;
        self.stored = value.clone();
        if is_shown {
            self.show(value, window, cx);
        }
    }

    fn show(&self, text: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if self.text(cx) == text {
            return;
        }
        match &self.field {
            Field::Line(field) => field.update(cx, |field, cx| field.set_text(text, window, cx)),
            Field::Area(field) => field.update(cx, |field, cx| field.set_text(text, window, cx)),
        }
    }

    fn changed(&self, cx: &App) -> Option<String> {
        let text = self.text(cx).trim().to_owned();
        let is_known = text == **self.sent.as_ref().unwrap_or(&self.stored);
        let is_missing = self.required && text.is_empty();
        (!is_known && !is_missing && !self.is_over && self.ticket.holds()).then_some(text)
    }

    /// Also tries again what could not be saved.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = SharedString::from(self.text(cx).trim().to_owned());
        if let Some(text) = self.changed(cx) {
            (self.sent, self.error) = (Some(text.clone().into()), None);
            let (before, save) = (self.stored.clone(), self.save.clone());
            let (latest, this, on) = (self.saves.next(), cx.weak_entity(), window.window_handle());
            cx.defer(move |cx| {
                let saved = save(text, cx);
                cx.spawn(async move |cx| {
                    let saved = saved.await;
                    let shown = on.update(cx, |_, window, cx| {
                        let end = |this: &mut Self, cx: &mut Context<Self>| {
                            if latest.holds() {
                                this.has_saved(before, saved.clone(), window, cx);
                            }
                        };
                        this.update(cx, end)
                    });
                    if let (false, Err(error)) = (matches!(shown, Ok(Ok(()))), saved) {
                        cx.update(|cx| tell_error(error, cx));
                    }
                })
                .detach();
            });
        } else if self.required && text.is_empty() {
            self.error = None;
            return self.show(self.stored.clone(), window, cx);
        } else if self.sent.is_none() && text == self.stored {
            self.error = None;
        }
        self.show(text, window, cx);
        cx.notify();
    }

    fn has_saved(
        &mut self,
        before: SharedString,
        saved: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sent) = self.sent.take() else { return };
        cx.notify();
        if let Err(error) = saved {
            self.error = Some(error.into());
            return;
        }
        if self.stored == before {
            self.stored = sent.clone(); // nobody said so yet
        }
        if self.text(cx).trim() == &*sent {
            self.show(self.stored.clone(), window, cx);
        }
    }
}

/// For what has no place of its own where it could say why it was not saved.
pub fn tell_failure(saved: Saved, cx: &mut App) {
    cx.spawn(async move |cx| {
        if let Err(error) = saved.await {
            cx.update(|cx| tell_error(error, cx));
        }
    })
    .detach();
}

impl Render for SettingText {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = match &self.field {
            Field::Line(field) => field.clone().into_any_element(),
            Field::Area(field) => field.clone().into_any_element(),
        };
        let error = self.error.clone().map(|error| error_box(error, cx));
        div().flex().flex_col().gap(px(5.)).child(field).children(error)
    }
}
