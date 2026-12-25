//! What pages with settings are made of.

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Entity, FocusHandle, Focusable, MouseButton,
    SharedString, Subscription, Window,
};

use super::{FieldEvent, TextArea, TextField};
use crate::app;
use crate::bridge::Ticket;
use crate::texts::Words;
use crate::theme::tokens;

/// Text that explains something, which screen readers find too.
pub fn paragraph(text: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    let text = text.into();
    div().id(text.clone()).role(gpui::Role::Paragraph).aria_label(text.clone()).child(text)
}

/// Settings that belong together, below a heading.
#[derive(IntoElement)]
pub struct SettingSection {
    title: SharedString,
    hint: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl SettingSection {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), hint: None, children: Vec::new() }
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
            .id(self.title.clone())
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
        div().mb(px(28.)).child(title).children(hint).children(self.children)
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

type Save = Rc<dyn Fn(String, &mut App)>;

/// A text that is saved when it is left or with Enter, so that nothing half
/// typed is ever stored, and only when it is another one.
pub struct SettingText {
    field: Field,
    /// What is stored.
    value: SharedString,
    save: Save,
    required: bool,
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
        save: impl Fn(String, &mut App) + 'static,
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
        save: impl Fn(String, &mut App) + 'static,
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
        value: SharedString,
        save: impl Fn(String, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            field,
            value: value.clone(),
            save: Rc::new(save),
            required: false,
            ticket: app::ticket(cx),
            _changes: Vec::new(),
        };
        this.show(value, window, cx);
        let left = cx.on_blur(&this.focus_handle(cx), window, |this, window, cx| this.save(window, cx));
        // The page can go while the keyboard is still here.
        let gone = cx.on_release(|this, cx| {
            if let Some((save, text)) = this.changed(cx) {
                save(text, cx);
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

    pub fn text(&self, cx: &App) -> SharedString {
        match &self.field {
            Field::Line(field) => field.read(cx).text(cx),
            Field::Area(field) => field.read(cx).text(cx),
        }
    }

    /// Another one is stored now. That is what is shown, unless it is what was
    /// before: then somebody may be typing.
    pub fn set(&mut self, value: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.into();
        if value != self.value {
            self.value = value.clone();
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

    fn changed(&self, cx: &App) -> Option<(Save, String)> {
        let text = self.text(cx).trim().to_owned();
        (text != *self.value && !(self.required && text.is_empty()) && self.ticket.holds())
            .then(|| (self.save.clone(), text))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((save, text)) = self.changed(cx) {
            // Leaving it after Enter is not another change.
            self.value = text.clone().into();
            cx.defer(move |cx| save(text, cx));
        }
        // Without the blanks around it.
        self.show(self.value.clone(), window, cx);
    }
}

impl Render for SettingText {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.field {
            Field::Line(field) => field.clone().into_any_element(),
            Field::Area(field) => field.clone().into_any_element(),
        }
    }
}
