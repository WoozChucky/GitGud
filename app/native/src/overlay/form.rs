use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui::{
    div, prelude::*, px, App, Entity, FocusHandle, Focusable as _, KeyDownEvent, Role, SharedString,
    Subscription, Task, Window,
};
use gpui_base::TestSupportExt as _;

use super::modal::{actions, message, title};
use super::{close_modal, open_modal, Answer, Modal, ModalId};
use crate::texts::{error_text, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    paragraph, visible, Button, ButtonKind, Checkbox, FieldEvent, Live, Select, SelectEvent, SelectOption,
    TextArea, TextField,
};

type Transform = Box<dyn Fn(&str) -> String>;
type Browse = Rc<dyn Fn(&mut Window, &mut App) -> Task<Result<Option<String>, String>>>;
type Submit = Rc<dyn Fn(FormValues, &mut Window, &mut App) -> Task<Result<(), String>>>;
type Link = Rc<dyn Fn(FormValues, &mut Window, &mut App)>;

/// What stands in a form, by the names of its fields.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FormValues {
    texts: BTreeMap<&'static str, SharedString>,
    ticks: BTreeMap<&'static str, bool>,
}

/// One of them can be a password, which must not get into a log.
impl fmt::Debug for FormValues {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_set().entries(self.texts.keys().chain(self.ticks.keys())).finish()
    }
}

impl FormValues {
    /// Of a field that is not there: nothing.
    pub fn text(&self, name: &str) -> SharedString {
        self.texts.get(name).cloned().unwrap_or_default()
    }

    pub fn is_checked(&self, name: &str) -> bool {
        self.ticks.get(name).copied().unwrap_or(false)
    }
}

enum FieldKind {
    Text,
    Password,
    Multiline,
    Checkbox(bool),
    Select(Vec<SelectOption>),
}

/// A line of a form.
pub struct FormField {
    name: &'static str,
    label: SharedString,
    kind: FieldKind,
    value: SharedString,
    placeholder: SharedString,
    hint: Option<SharedString>,
    required: bool,
    transform: Option<Transform>,
    browse: Option<Browse>,
}

impl FormField {
    pub fn text(name: &'static str, label: impl Into<SharedString>) -> Self {
        Self::of(name, label, FieldKind::Text)
    }

    pub fn password(name: &'static str, label: impl Into<SharedString>) -> Self {
        Self::of(name, label, FieldKind::Password)
    }

    pub fn multiline(name: &'static str, label: impl Into<SharedString>) -> Self {
        Self::of(name, label, FieldKind::Multiline)
    }

    pub fn checkbox(name: &'static str, label: impl Into<SharedString>, checked: bool) -> Self {
        Self::of(name, label, FieldKind::Checkbox(checked))
    }

    pub fn select(name: &'static str, label: impl Into<SharedString>, options: Vec<SelectOption>) -> Self {
        Self::of(name, label, FieldKind::Select(options))
    }

    fn of(name: &'static str, label: impl Into<SharedString>, kind: FieldKind) -> Self {
        Self {
            name,
            label: label.into(),
            kind,
            value: SharedString::default(),
            placeholder: SharedString::default(),
            hint: None,
            required: false,
            transform: None,
            browse: None,
        }
    }

    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into();
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Below the field.
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// The form cannot be sent without it.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Changes what is typed, such as a space in the name of a branch.
    pub fn transform(mut self, transform: impl Fn(&str) -> String + 'static) -> Self {
        self.transform = Some(Box::new(transform));
        self
    }

    /// Adds a button that fills the field, for example with a folder.
    pub fn browse(
        mut self,
        browse: impl Fn(&mut Window, &mut App) -> Task<Result<Option<String>, String>> + 'static,
    ) -> Self {
        self.browse = Some(Rc::new(browse));
        self
    }
}

/// Asks for several things at once, and stays open until they are accepted.
pub struct FormDialog {
    title: SharedString,
    message: Option<SharedString>,
    fields: Vec<FormField>,
    confirm: SharedString,
    link: Option<(SharedString, Link)>,
    danger: bool,
    submit: Submit,
}

impl FormDialog {
    /// What `submit` says went wrong is shown, and the form stays open. It
    /// goes on when the form is cancelled meanwhile.
    pub fn new(
        title: impl Into<SharedString>,
        confirm: impl Into<SharedString>,
        fields: Vec<FormField>,
        submit: impl Fn(FormValues, &mut Window, &mut App) -> Task<Result<(), String>> + 'static,
    ) -> Self {
        Self {
            title: title.into(),
            message: None,
            fields,
            confirm: confirm.into(),
            link: None,
            danger: false,
            submit: Rc::new(submit),
        }
    }

    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = Some(message.into());
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Something else to do beside the buttons, such as making a token.
    pub fn link(
        mut self,
        label: impl Into<SharedString>,
        open: impl Fn(FormValues, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.link = Some((label.into(), Rc::new(open)));
        self
    }

    /// Whether it was accepted.
    pub fn ask(self, window: &mut Window, cx: &mut App) -> Answer<bool> {
        let (sender, answer) = Answer::new();
        let label = self.title.clone();
        let view = cx.new(|cx| FormView::new(self, sender, window, cx));
        let first = view.read(cx).first.clone();
        let id = open_modal(Modal::new(label, view.clone(), first), window, cx);
        view.update(cx, |view, _| view.id = id);
        answer
    }
}

enum Control {
    Line(Entity<TextField>),
    Area(Entity<TextArea>),
    Tick(bool, FocusHandle),
    Choice(Entity<Select>),
}

struct Line {
    name: &'static str,
    label: SharedString,
    hint: Option<SharedString>,
    required: bool,
    browse: Option<Browse>,
    control: Control,
}

impl Line {
    fn new(
        field: FormField,
        events: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<FormView>,
    ) -> Self {
        let FormField { name, label, kind, value, placeholder, hint, required, transform, browse } = field;
        let control = match kind {
            FieldKind::Text | FieldKind::Password => {
                let field = cx.new(|cx| {
                    let mut field = TextField::new(label.clone(), window, cx).in_dialog();
                    if let FieldKind::Password = kind {
                        field = field.masked(window, cx);
                    }
                    if let Some(transform) = transform {
                        field = field.transform(transform);
                    }
                    let field = field.placeholder(placeholder, window, cx);
                    field.set_text(value, window, cx);
                    field
                });
                events.push(cx.subscribe_in(&field, window, FormView::on_field));
                Control::Line(field)
            }
            FieldKind::Multiline => {
                let field = cx.new(|cx| {
                    let field = TextArea::new(label.clone(), window, cx).in_dialog().rows(6);
                    let field = field.placeholder(placeholder, window, cx);
                    field.set_text(value, window, cx);
                    field
                });
                // Enter is a new line here, and Ctrl+Enter nothing.
                events.push(cx.subscribe(&field, |_, _, _, cx| cx.notify()));
                Control::Area(field)
            }
            FieldKind::Checkbox(checked) => Control::Tick(checked, cx.focus_handle()),
            FieldKind::Select(options) => {
                let select = cx.new(|cx| Select::new(label.clone(), options, &value, cx).in_dialog());
                events.push(cx.subscribe(&select, |_, _, _: &SelectEvent, cx| cx.notify()));
                Control::Choice(select)
            }
        };
        Self { name, label, hint, required, browse, control }
    }

    fn focus(&self, cx: &App) -> FocusHandle {
        match &self.control {
            Control::Line(field) => field.focus_handle(cx),
            Control::Area(field) => field.focus_handle(cx),
            Control::Tick(_, focus) => focus.clone(),
            Control::Choice(select) => select.focus_handle(cx),
        }
    }

    fn text(&self, cx: &App) -> SharedString {
        match &self.control {
            Control::Line(field) => field.read(cx).text(cx),
            Control::Area(field) => field.read(cx).text(cx),
            Control::Tick(..) => SharedString::default(),
            Control::Choice(select) => select.read(cx).value(),
        }
    }
}

struct FormView {
    title: SharedString,
    message: Option<SharedString>,
    lines: Vec<Line>,
    confirm: SharedString,
    link: Option<(SharedString, Link)>,
    danger: bool,
    submit: Submit,
    answer: Option<oneshot::Sender<bool>>,
    busy: bool,
    error: Option<SharedString>,
    /// Without fields that of the first button.
    first: FocusHandle,
    id: ModalId,
    _events: Vec<Subscription>,
}

impl FormView {
    fn new(
        form: FormDialog,
        answer: oneshot::Sender<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let FormDialog { title, message, fields, confirm, link, danger, submit } = form;
        let mut events = Vec::new();
        let lines: Vec<_> =
            fields.into_iter().map(|field| Line::new(field, &mut events, window, cx)).collect();
        let first = lines.first().map_or_else(|| cx.focus_handle(), |line| line.focus(cx));
        Self {
            title,
            message,
            lines,
            confirm,
            link,
            danger,
            submit,
            answer: Some(answer),
            busy: false,
            error: None,
            first,
            id: ModalId::NONE,
            _events: events,
        }
    }

    fn on_field(
        &mut self,
        _: &Entity<TextField>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Submit => self.submit(window, cx),
            // Perhaps the form can be sent now.
            FieldEvent::Change => cx.notify(),
        }
    }

    fn values(&self, cx: &App) -> FormValues {
        let mut values = FormValues::default();
        for line in &self.lines {
            match line.control {
                Control::Tick(checked, _) => drop(values.ticks.insert(line.name, checked)),
                _ => drop(values.texts.insert(line.name, line.text(cx))),
            }
        }
        values
    }

    fn is_complete(&self, cx: &App) -> bool {
        self.lines.iter().all(|line| {
            // A box is something in any case, as on the web page.
            !line.required || matches!(line.control, Control::Tick(..)) || !line.text(cx).trim().is_empty()
        })
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.is_complete(cx) {
            return;
        }
        self.busy = true;
        self.error = None;
        let (submit, values) = (self.submit.clone(), self.values(cx));
        cx.notify();
        let window_handle = window.window_handle();
        // Outside of this update: it may open a dialog or look at the form.
        let this = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let task = submit(values, window, cx);
            cx.spawn(async move |cx| {
                let result = task.await;
                // Either may be gone by now.
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.submitted(result, window, cx));
                });
            })
            .detach();
        });
    }

    fn submitted(&mut self, result: Result<(), String>, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        match result {
            Ok(()) => {
                if let Some(answer) = self.answer.take() {
                    let _ = answer.send(true);
                }
                self.close(window, cx);
            }
            // Git ends its lines, and an empty one says nothing.
            Err(error) => self.error = Some(error.trim_end().to_owned().into()),
        }
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.defer(cx, move |window, cx| close_modal(id, window, cx));
    }

    fn browse(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browse) = self.lines.get(at).and_then(|line| line.browse.clone()) else { return };
        let (this, window_handle) = (cx.weak_entity(), window.window_handle());
        window.defer(cx, move |window, cx| {
            let task = browse(window, cx);
            cx.spawn(async move |cx| {
                let result = task.await;
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.browsed(at, result, window, cx));
                });
            })
            .detach();
        });
    }

    fn browsed(
        &mut self,
        at: usize,
        result: Result<Option<String>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (result, self.lines.get(at).map(|line| &line.control)) {
            (Ok(Some(text)), Some(Control::Line(field))) => {
                field.update(cx, |field, cx| field.replace_text(text, window, cx));
            }
            (Err(error), _) => self.error = Some(error.into()),
            _ => {}
        }
        cx.notify();
    }

    fn line(&self, at: usize, line: &Line, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tokens = tokens(cx);
        let control = match &line.control {
            Control::Tick(checked, focus) => {
                let tick = Checkbox::new(("field", at), line.label.clone(), *checked).track_focus(focus);
                let tick = tick.on_change(cx.listener(move |this, checked: &bool, _, cx| {
                    if let Some(Line { control: Control::Tick(now, _), .. }) = this.lines.get_mut(at) {
                        *now = *checked;
                    }
                    cx.notify();
                }));
                // Enter sends the form from here too.
                let submit = cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "enter" && !event.keystroke.modifiers.modified() {
                        this.submit(window, cx);
                    }
                });
                return div().on_key_down(submit).child(tick).into_any_element();
            }
            Control::Line(field) => field.clone().into_any_element(),
            Control::Area(field) => field.clone().into_any_element(),
            Control::Choice(select) => select.clone().into_any_element(),
        };
        let focus = line.focus(cx);
        let browse = line.browse.is_some().then(|| {
            let button = Button::new("browse", cx.t("common.browse"));
            button.on_click(cx.listener(move |this, _, window, cx| this.browse(at, window, cx)))
        });
        div()
            .id(("field", at))
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(tokens.text_md)
            .text_color(tokens.fg_dim)
            .child(
                // A press on the text goes to the field.
                div()
                    .id("label")
                    .on_click(move |_, window, cx| focus.focus(window, cx))
                    .child(line.label.clone()),
            )
            .child(div().flex().gap(px(6.)).child(div().flex_1().min_w_0().child(control)).children(browse))
            .children(line.hint.clone().map(|hint| paragraph(hint).text_size(tokens.text_sm)))
            .into_any_element()
    }
}

/// What the core or a server said went wrong.
pub(crate) fn error_box(error: SharedString, cx: &App) -> Live<impl Element + use<>> {
    let error = SharedString::from(visible(&error_text(&error, cx)));
    let tokens = tokens(cx);
    let text = gpui_base::SelectableText::new("text", error.clone());
    Live::assertive(
        div()
            .id("error")
            .test_support()
            .role(Role::Alert)
            .aria_label(error)
            .max_h(px(140.))
            .overflow_y_scroll()
            .px(px(10.))
            .py(px(8.))
            .bg(tokens.wash_diff_del)
            .border_1()
            .border_color(tokens.line_danger)
            .rounded(tokens.radius_sm)
            .text_size(tokens.text_md)
            .text_color(tokens.red)
            .child(text.selection_color(tokens.accent_selection)),
    )
}

impl Render for FormView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = !self.busy && self.is_complete(cx);
        let kind = if self.danger { ButtonKind::Danger } else { ButtonKind::Primary };
        let lines: Vec<_> = self.lines.iter().enumerate().map(|(at, line)| self.line(at, line, cx)).collect();
        let error = self.error.clone().map(|error| error_box(error, cx));
        let first = self.lines.is_empty().then(|| self.first.clone());
        let first_of = |button: Button, is_first: bool| match &first {
            Some(focus) if is_first => button.track_focus(focus),
            _ => button,
        };
        let link = self.link.clone().map(|(label, open)| {
            let button = first_of(Button::new("link", label).kind(ButtonKind::Link), true);
            let button = button.on_click(cx.listener(move |this, _, window, cx| {
                let (open, values) = (open.clone(), this.values(cx));
                window.defer(cx, move |window, cx| open(values, window, cx));
            }));
            div().mr_auto().child(button)
        });
        let cancel = Button::new("cancel", cx.t("common.cancel")).kind(ButtonKind::Ghost);
        let cancel = first_of(cancel, self.link.is_none());
        let confirm = Button::new("confirm", self.confirm.clone()).kind(kind).disabled(!ready);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title(self.title.clone(), cx))
            .children(self.message.clone().map(|text| message(text, cx)))
            .child(
                div().flex().flex_col().gap(px(12.)).children(lines).children(error).child(
                    actions()
                        .children(link)
                        .child(cancel.on_click(cx.listener(|this, _, window, cx| this.close(window, cx))))
                        .child(confirm.on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;

    #[test]
    fn what_is_typed_is_not_in_a_log() {
        let texts = BTreeMap::from([("token", "the-secret".into())]);
        assert_eq!(format!("{:?}", FormValues { texts, ..FormValues::default() }), r#"{"token"}"#);
    }

    #[gpui_kit::test]
    fn an_error_is_told_to_screen_readers(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::theme::init(cx);
            assert_eq!(error_box("Taken".into(), cx).told(), Some(gpui::accesskit::Live::Assertive));
        });
    }
}
