//! Fields for text. The editing itself, with input methods for Chinese and the
//! like, undo and the clipboard, comes from the kit; the frame, the menu and
//! some keys are GitGud's.

use std::rc::Rc;

use gpui::{
    actions, div, prelude::*, px, relative, App, Edges, Entity, EventEmitter, FocusHandle, Focusable, Global,
    KeyBinding, MouseButton, Pixels, Role, SharedString, Subscription, Unbind, Window,
};
use gpui_base::input::{
    Copy, Cut, DiagnosticColors, Input, InputAccessibility, InputBase, InputBaseState,
    InputContextMenuCapabilities, InputEditorStyle, InputEvent, InputModeKind, InputState, Paste, Redo,
    SelectAll, Textarea, TextareaState, Undo,
};

use super::in_sight;
use super::press::{is_by_keyboard, outline, Shown};
use crate::overlay::{self, Menu, MenuItem};
use crate::soon::{self, After};
use crate::spelling::{self, Spelling};
use crate::texts::{Translate as _, Words};
use crate::theme::{tokens, Tokens};

actions!(field, [OpenMenu]);

/// The element that holds a text field has this name for key bindings.
const FIELD: &str = "Field";
const AREA: &str = "TextArea";

/// Whether the last key was Tab. A field that gets the focus with it has all
/// of its text selected, as in browsers; one that only gets it back, because a
/// menu or a dialog closed, stays as it was.
#[derive(Default)]
struct Tabbed(bool);

impl Global for Tabbed {}

pub(super) fn init(cx: &mut App) {
    cx.set_global(Tabbed::default());
    let watch = cx.intercept_keystrokes(|event, _, cx| {
        cx.global_mut::<Tabbed>().0 = event.keystroke.key == "tab";
    });
    watch.detach();
    let area = format!("{AREA} > Input");
    let field = format!("{FIELD} > Input");
    cx.bind_keys([
        // Tab leaves the field, also one with several lines. The kit would
        // write a tab there; without its binding that of the window counts.
        KeyBinding::new("tab", Unbind("input::IndentInline".into()), Some(&area)),
        KeyBinding::new("shift-tab", Unbind("input::OutdentInline".into()), Some(&area)),
        KeyBinding::new("ctrl-shift-z", Redo, Some("Input")),
        KeyBinding::new("menu", OpenMenu, Some(&area)),
        KeyBinding::new("shift-f10", OpenMenu, Some(&area)),
        KeyBinding::new("menu", OpenMenu, Some(&field)),
        KeyBinding::new("shift-f10", OpenMenu, Some(&field)),
    ]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldEvent {
    /// The user changed the text.
    Change,
    /// Enter in a field with one line, Ctrl+Enter in any.
    Submit,
}

type Transform = Rc<dyn Fn(&str) -> String>;

/// What both kinds of field have besides their text.
struct Look {
    label: Words,
    placeholder: Words,
    disabled: bool,
    /// With larger text, and more room above and below it.
    large: bool,
    /// With a second line around it while it has the focus.
    outlined: bool,
    /// With that line only: the frame stays as it is.
    single: bool,
    /// With more room above and below it, and a paler frame while it has the
    /// focus.
    in_panel: bool,
    shown: Shown,
    frame: FocusHandle,
}

impl Look {
    fn new(label: impl Into<Words>, cx: &mut App) -> Self {
        Self {
            label: label.into(),
            placeholder: "".into(),
            disabled: false,
            large: false,
            outlined: false,
            single: false,
            in_panel: false,
            shown: Shown::Real,
            frame: cx.focus_handle(),
        }
    }
}

macro_rules! field {
    ($name:ident, $state:ident) => {
        impl EventEmitter<FieldEvent> for $name {}

        impl Focusable for $name {
            fn focus_handle(&self, cx: &App) -> FocusHandle {
                self.state.read(cx).presentation().focus_handle().clone()
            }
        }

        impl $name {
            pub fn placeholder(
                mut self,
                text: impl Into<Words>,
                window: &mut Window,
                cx: &mut Context<Self>,
            ) -> Self {
                self.set_placeholder(text, window, cx);
                self
            }

            pub fn set_placeholder(
                &mut self,
                text: impl Into<Words>,
                window: &mut Window,
                cx: &mut Context<Self>,
            ) {
                self.look.placeholder = text.into();
                self.look.hold_place(&self.state, window, cx);
            }

            pub fn shown(mut self, shown: Shown) -> Self {
                self.look.shown = shown;
                self
            }

            /// The kit's part of it, for what is not offered here.
            pub fn state(&self) -> &Entity<$state> {
                &self.state
            }

            pub fn text(&self, cx: &App) -> SharedString {
                self.state.read(cx).value()
            }

            /// Another text, and undo starts again.
            pub fn set_text(
                &self,
                text: impl Into<SharedString>,
                window: &mut Window,
                cx: &mut Context<Self>,
            ) {
                let text: SharedString = text.into();
                self.state.update(cx, |state, cx| state.set_value(text, window, cx));
            }

            /// Another text that the user can undo.
            pub fn replace_text(
                &self,
                text: impl Into<SharedString>,
                window: &mut Window,
                cx: &mut Context<Self>,
            ) {
                self.state.update(cx, |state, cx| state.replace_all(text, window, cx));
            }

            pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
                self.look.disabled = disabled;
                self.state.update(cx, |state, cx| state.set_disabled(disabled, cx));
                cx.notify();
            }

            pub fn select_all(&self, window: &mut Window, cx: &mut Context<Self>) {
                self.state.update(cx, |state, cx| state.select_all(window, cx));
            }

            /// Whether something is typed that is not a text yet, as with
            /// Chinese. Enter then ends that and nothing else.
            pub fn is_composing(&self, cx: &App) -> bool {
                self.state.read(cx).is_composing()
            }

            fn open_menu(&mut self, _: &OpenMenu, window: &mut Window, cx: &mut Context<Self>) {
                open_edit_menu(&self.state, window, cx);
            }
        }
    };
}

/// A field with one line.
pub struct TextField {
    state: Entity<InputState>,
    look: Look,
    transform: Option<Transform>,
    has_icon: bool,
    room: Option<(f32, f32)>,
    _events: Subscription,
}

field!(TextField, InputState);

impl TextField {
    /// `label` is its name for screen readers.
    pub fn new(label: impl Into<Words>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| InputState::new(window, cx));
        prepare(&state, cx);
        let events = cx.subscribe_in(&state, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.rewrite(window, cx);
                cx.emit(FieldEvent::Change);
            }
            InputEvent::PressEnter { .. } => {
                if !this.is_composing(cx) {
                    cx.emit(FieldEvent::Submit);
                }
            }
            InputEvent::Focus if is_by_keyboard(cx) && cx.global::<Tabbed>().0 => {
                this.select_all(window, cx);
            }
            _ => {}
        });
        Self {
            state,
            look: Look::new(label, cx),
            transform: None,
            has_icon: false,
            room: None,
            _events: events,
        }
    }

    /// As a field with one line is in a dialog.
    pub fn in_dialog(mut self) -> Self {
        self.look.outlined = true;
        self
    }

    /// As the field for a password that git asks for.
    pub fn of_git(mut self) -> Self {
        self.look.large = true;
        self.look.single = true;
        self.in_dialog()
    }

    /// As the first line of a commit message.
    pub fn in_panel(mut self) -> Self {
        self.look.large = true;
        self.look.in_panel = true;
        self
    }

    /// Whoever shows it puts an icon in front of the text.
    pub fn room_for_icon(mut self) -> Self {
        self.has_icon = true;
        self
    }

    /// The room before and after the text, for whoever puts something there.
    pub fn room(mut self, before: f32, after: f32) -> Self {
        self.room = Some((before, after));
        self
    }

    /// For a password: shows dots, and neither copies nor tells it to screen
    /// readers.
    pub fn masked(self, window: &mut Window, cx: &mut Context<Self>) -> Self {
        self.state.update(cx, |state, cx| state.set_masked(true, window, cx));
        self
    }

    /// Changes what is typed, such as a space in the name of a branch.
    pub fn transform(mut self, transform: impl Fn(&str) -> String + 'static) -> Self {
        self.transform = Some(Rc::new(transform));
        self
    }

    fn rewrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(transform) = self.transform.clone().filter(|_| !self.is_composing(cx)) else { return };
        self.state.update(cx, |state, cx| {
            let text = state.value();
            let wanted = transform(&text);
            if wanted == *text {
                return;
            }
            // The caret stays behind what it was behind.
            let caret = state.cursor().min(text.len());
            let before = text.get(..caret).map_or(wanted.len(), |before| transform(before).len());
            state.replace_all(wanted, window, cx);
            state.set_selected_range(before..before, cx);
        });
    }
}

/// A field with several lines, which scroll once there are more.
pub struct TextArea {
    state: Entity<TextareaState>,
    look: Look,
    /// `None` fills what it is in.
    rows: Option<usize>,
    _events: Subscription,
}

field!(TextArea, TextareaState);

impl TextArea {
    pub fn new(label: impl Into<Words>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| TextareaState::new(window, cx));
        prepare(&state, cx);
        let events = cx.subscribe_in(&state, window, |this, _, event, _, cx| match event {
            InputEvent::Change => cx.emit(FieldEvent::Change),
            InputEvent::PressEnter { secondary: true, .. } if !this.is_composing(cx) => {
                cx.emit(FieldEvent::Submit);
            }
            _ => {}
        });
        Self { state, look: Look::new(label, cx), rows: None, _events: events }
    }

    /// As a field with several lines is in a dialog.
    pub fn in_dialog(mut self) -> Self {
        self.look.large = true;
        self.look.outlined = true;
        self
    }

    /// As the rest of a commit message.
    pub fn in_panel(mut self) -> Self {
        self.look.in_panel = true;
        self
    }

    /// As the field for a message that git asks for.
    pub fn of_git(mut self) -> Self {
        self.look.single = true;
        self.in_panel().outlined()
    }

    /// The same where it is what a dialog is about: the focus shows as in one.
    pub fn outlined(mut self) -> Self {
        self.look.outlined = true;
        self
    }

    /// Checks the spelling: for a text that people read, where the browser does
    /// it on the web page.
    pub fn spelled(self, cx: &mut App) -> Self {
        Spelling::check(&self.state, cx);
        self
    }

    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = Some(rows);
        self
    }
}

/// The parts of a field that never change.
pub(crate) fn prepare<M: InputModeKind, V: 'static>(state: &Entity<InputBaseState<M>>, cx: &mut Context<V>) {
    let tokens = tokens(cx);
    let field = state.downgrade();
    // An input method writes without a key that GitGud hears of. What it has not
    // finished yet is no change of the text.
    let write = cx.subscribe(state, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            soon::draw(After::Key, cx);
        }
    });
    let compose = cx.observe(state, |_, state, cx| {
        if state.read(cx).is_composing() {
            soon::draw(After::Key, cx);
        }
    });
    write.detach();
    compose.detach();
    state.update(cx, |state, _| {
        state.set_editor_style(field_style(&tokens));
        state.on_context_menu(Rc::new(move |_, can, at, window, cx| {
            if let Some(field) = field.upgrade() {
                let place = field.read(cx).context_menu_offset().unwrap_or(0);
                edit_menu(&field, can, place, at, window, cx);
            }
        }));
    });
}

/// The colours of a field.
pub(crate) fn field_style(tokens: &Tokens) -> InputEditorStyle {
    InputEditorStyle {
        foreground: tokens.fg,
        muted_foreground: tokens.fg_faint,
        background: tokens.bg_input,
        border: tokens.border,
        selection: tokens.accent_selection,
        caret: tokens.fg,
        // Under words that are spelled wrong.
        diagnostics: DiagnosticColors { error: tokens.red, ..DiagnosticColors::default() },
        ..InputEditorStyle::default()
    }
}

/// The menu of a field at its caret, for the keyboard.
pub(crate) fn open_edit_menu<M: InputModeKind>(
    state: &Entity<InputBaseState<M>>,
    window: &mut Window,
    cx: &mut App,
) {
    let field = state.read(cx);
    let at = field.cursor_layout().map_or_else(
        || field.input_bounds().origin,
        |(caret, line)| gpui::point(caret.left(), caret.top() + line),
    );
    let can = field.context_menu_capabilities();
    let place = field.cursor();
    let state = state.clone();
    window.defer(cx, move |window, cx| edit_menu(&state, can, place, at, window, cx));
}

/// What the menu has for a word that is spelled wrong, at a byte of the text.
fn corrections<M: InputModeKind>(field: &Entity<InputBaseState<M>>, place: usize, cx: &App) -> Vec<MenuItem> {
    let Some(spelling) = Spelling::shared(cx).filter(|spelling| spelling.checks(field.entity_id())) else {
        return Vec::new();
    };
    let text = field.read(cx).value();
    let Some((range, guesses)) = spelling.wrong_at(&text, place) else { return Vec::new() };
    let word: SharedString = text.get(range.clone()).unwrap_or("").to_owned().into();
    let mut items: Vec<_> = guesses
        .iter()
        .map(|guess| {
            let (field, word, range, guess) = (field.clone(), word.clone(), range.clone(), guess.clone());
            MenuItem::new(guess.clone(), move |window, cx| {
                field.update(cx, |field, cx| {
                    // Something else may be there by now, such as a text of the AI.
                    if field.value().get(range.clone()) == Some(word.as_ref()) {
                        field.set_selected_range(range.clone(), cx);
                        field.replace(guess.clone(), window, cx);
                    }
                });
            })
        })
        .collect();
    let learn = MenuItem::new(spelling::learn_text(cx), move |_, cx| spelling.learn(&word, cx));
    items.push(learn);
    items
}

/// The menu of a field, as Windows programs have it. `place` is the byte of the
/// text that it is for.
fn edit_menu<M: InputModeKind>(
    field: &Entity<InputBaseState<M>>,
    can: InputContextMenuCapabilities,
    place: usize,
    at: gpui::Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let editable = can.is_editable();
    let copyable = can.is_copyable() && can.has_selection();
    // The menu gives the focus back before anything is picked.
    let item = |label: SharedString, enabled: bool, action: fn() -> Box<dyn gpui::Action>| {
        MenuItem::new(label, move |window, cx| window.dispatch_action(action(), cx)).disabled(!enabled)
    };
    let mut items = if editable { corrections(field, place, cx) } else { Vec::new() };
    let is_first = items.is_empty();
    let undo = item(cx.t("edit.undo"), editable, || Box::new(Undo));
    items.push(if is_first { undo } else { undo.separated() });
    items.extend([
        item(cx.t("edit.redo"), editable, || Box::new(Redo)),
        item(cx.t("edit.cut"), editable && copyable, || Box::new(Cut)).separated(),
        item(cx.t("edit.copy"), copyable, || Box::new(Copy)),
        item(cx.t("edit.paste"), editable, || Box::new(Paste)),
        item(cx.t("edit.selectAll"), true, || Box::new(SelectAll)).separated(),
    ]);
    let focus = field.read(cx).presentation().focus_handle().clone();
    focus.focus(window, cx);
    overlay::open_menu(Menu::new(at, items), window, cx);
    // What is selected stays visible while the menu has the focus.
    let menu = overlay::menu_focus(cx);
    field.update(cx, |field, cx| field.set_selection_focus(menu, cx));
}

impl Look {
    /// The placeholder in the language of now.
    fn hold_place<M: InputModeKind>(
        &self,
        state: &Entity<InputBaseState<M>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let text = self.placeholder.get(cx);
        if *state.read(cx).presentation().placeholder() != text {
            state.update(cx, |state, cx| state.set_placeholder(text, window, cx));
        }
    }

    /// The frame around the text.
    fn frame<M: InputModeKind>(
        &self,
        state: &Entity<InputBaseState<M>>,
        role: Role,
        padding: Edges<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> InputBase {
        self.hold_place(state, window, cx);
        let tokens = tokens(cx);
        let field = state.read(cx).presentation();
        let focused = self.shown == Shown::Focused
            || (!self.disabled && state.read(cx).has_selection_focus(window, cx));
        let placeholder = Some(field.placeholder().clone()).filter(|text| !text.is_empty());
        let accessibility = InputAccessibility::new(Some(role))
            .with_label(Some(self.label.get(cx)))
            .with_placeholder(placeholder)
            .with_value_exposed(!field.is_masked());
        state.update(cx, |state, _| state.set_accessibility(accessibility));
        let focus = field.focus_handle().clone();
        let lit = if self.in_panel && !self.outlined { tokens.accent_line } else { tokens.accent };
        InputBase::new("field")
            .semantic_owner(state.entity_id())
            .focused(focused)
            .disabled(self.disabled)
            .track_focus(&self.frame)
            .relative()
            .w_full()
            .min_w_0()
            .min_h(px(28.))
            .flex()
            .pt(padding.top)
            .pr(padding.right)
            .pb(padding.bottom)
            .pl(padding.left)
            .bg(tokens.bg_input)
            .border_1()
            .border_color(if focused && !self.single { lit } else { tokens.border })
            .rounded(tokens.radius_sm)
            .text_color(tokens.fg)
            .text_size(if self.large { tokens.text_lg } else { tokens.text_md })
            .map(|this| match self.disabled {
                true => this.opacity(0.55).cursor_default(),
                // The room around the text belongs to it.
                false => this.cursor_text().on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    if !window.default_prevented() {
                        focus.focus(window, cx);
                        window.prevent_default();
                    }
                }),
            })
            .when(focused && self.outlined, |this| this.child(outline(1., 1., 1., tokens.radius_sm, cx)))
            // Those without an outline are brought into view as well.
            .when(focused && !self.outlined, |this| this.child(in_sight::mark()))
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let y = px(if self.look.large { 7. } else { 5. });
        let (left, right) = self.room.unwrap_or(if self.has_icon { (32., 9.) } else { (9., 9.) });
        let padding = Edges { top: y, right: px(right), bottom: y, left: px(left) };
        let role = if self.state.read(cx).presentation().is_masked() {
            Role::PasswordInput
        } else {
            Role::TextInput
        };
        let frame = self.look.frame(&self.state, role, padding, window, cx);
        div().key_context(FIELD).on_action(cx.listener(Self::open_menu)).w_full().min_w_0().child(
            frame
                .when(self.has_icon, |this| this.h(px(32.)))
                .items_center()
                .child(div().flex_1().min_w_0().child(Input::new(&self.state))),
        )
    }
}

/// `line-height` of a `textarea`.
const AREA_LINE: f32 = 1.45;

impl Render for TextArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let y = px(if self.look.large || self.look.in_panel { 7. } else { 5. });
        let padding = Edges { top: y, right: px(9.), bottom: y, left: px(9.) };
        // Inside of what scrolls, so that lines go up to the frame.
        self.state.update(cx, |state, _| state.set_editor_paddings(padding));
        let size = if self.look.large { tokens.text_lg } else { tokens.text_md };
        let height = self.rows.map(|rows| (size * AREA_LINE).round() * rows as f32 + y * 2. + px(2.));
        let frame = self.look.frame(&self.state, Role::MultilineTextInput, Edges::default(), window, cx);
        div()
            .key_context(AREA)
            .on_action(cx.listener(Self::open_menu))
            .w_full()
            .min_w_0()
            .when(self.rows.is_none(), |this| this.h_full())
            .child(
                frame
                    .line_height(relative(AREA_LINE))
                    .map(|this| match height {
                        Some(height) => this.h(height),
                        None => this.h_full(),
                    })
                    .child(div().flex_1().min_w_0().h_full().child(Textarea::new(&self.state))),
            )
    }
}

/// Text that can be selected and copied, but not changed, such as what a
/// command has printed. Long lines are broken.
pub struct ReadText {
    state: Entity<TextareaState>,
    label: Words,
}

impl ReadText {
    pub fn new(label: impl Into<Words>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| TextareaState::new(window, cx));
        prepare(&state, cx);
        state.update(cx, |state, cx| state.set_readonly(true, cx));
        Self { state, label: label.into() }
    }

    pub fn set_text(&self, text: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let text: SharedString = text.into();
        self.state.update(cx, |state, cx| state.set_value(text, window, cx));
    }

    pub fn text(&self, cx: &App) -> SharedString {
        self.state.read(cx).value()
    }
}

impl Focusable for ReadText {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.read(cx).presentation().focus_handle().clone()
    }
}

impl Render for ReadText {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let accessibility =
            InputAccessibility::new(Some(Role::MultilineTextInput)).with_label(Some(self.label.get(cx)));
        self.state.update(cx, |state, _| {
            state.set_accessibility(accessibility);
            state.set_editor_paddings(Edges { top: px(10.), right: px(14.), bottom: px(10.), left: px(14.) });
        });
        super::mono(div(), cx)
            .key_context(AREA)
            .size_full()
            .min_w_0()
            .text_size(tokens.text_md)
            .text_color(tokens.fg)
            .child(Textarea::new(&self.state))
    }
}
