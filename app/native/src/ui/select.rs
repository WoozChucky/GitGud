use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, Pixels, Role, SharedString, TextRun, Window,
};
use gpui_base::{A11yDisabledExt as _, TestSupportExt as _};

use super::press::{outline, Shown};
use super::{letter, Icon, IconName, TypeAhead};
use crate::overlay::{self, Menu, MenuItem};
use crate::texts::Words;
use crate::theme::tokens;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    pub value: SharedString,
    pub label: SharedString,
}

impl SelectOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { value: value.into(), label: label.into() }
    }
}

/// The user chose another option.
pub struct SelectEvent;

/// What is beside the text: its room on the left, the arrow and the border, as
/// in the browser.
const BESIDE: f32 = 12. + 13. + 12. + 2. + 2.;

/// One of several options, which open below it. As wide as the longest one, as
/// far as there is room.
pub struct Select {
    label: Words,
    options: Vec<SelectOption>,
    /// None only with a placeholder.
    chosen: Option<usize>,
    placeholder: Option<SharedString>,
    fills: bool,
    in_dialog: bool,
    disabled: bool,
    shown: Shown,
    /// The width of the longest option, once it is known.
    longest: Option<Pixels>,
    typed: TypeAhead,
    focus: FocusHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    open: bool,
}

impl EventEmitter<SelectEvent> for Select {}

impl Focusable for Select {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Select {
    pub fn new(
        label: impl Into<Words>,
        options: Vec<SelectOption>,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Self {
        // Without a match a browser shows the first one.
        let chosen = Some(options.iter().position(|option| option.value == value).unwrap_or(0));
        Self {
            label: label.into(),
            options,
            chosen,
            placeholder: None,
            fills: false,
            in_dialog: false,
            disabled: false,
            shown: Shown::Real,
            longest: None,
            typed: TypeAhead::default(),
            focus: cx.focus_handle().tab_stop(true),
            bounds: Rc::default(),
            open: false,
        }
    }

    /// With larger text, and a second line around it while it has the focus.
    pub fn in_dialog(mut self) -> Self {
        self.in_dialog = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// As wide as what it is in, whatever the options are.
    pub fn fill(mut self) -> Self {
        self.fills = true;
        self
    }

    /// What it says while none of the options is chosen. Its value is empty
    /// then.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = Some(text.into());
        self
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled != disabled {
            self.disabled = disabled;
            cx.notify();
        }
    }

    /// Other options, of which this one is chosen. Nobody is told.
    pub fn set_options(&mut self, options: Vec<SelectOption>, value: &str, cx: &mut Context<Self>) {
        let found = options.iter().position(|option| option.value == value);
        let chosen = found.or(self.placeholder.is_none().then_some(0));
        if self.options != options {
            (self.options, self.longest) = (options, None);
        } else if self.chosen == chosen {
            return;
        }
        self.chosen = chosen;
        cx.notify();
    }

    /// Only with a placeholder, which it says from then on. Nobody is told.
    pub fn choose_none(&mut self, cx: &mut Context<Self>) {
        if self.placeholder.is_some() && self.chosen.take().is_some() {
            cx.notify();
        }
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }

    pub fn value(&self) -> SharedString {
        self.now().map(|option| option.value.clone()).unwrap_or_default()
    }

    fn now(&self) -> Option<&SelectOption> {
        self.options.get(self.chosen?)
    }

    fn choose(&mut self, chosen: usize, cx: &mut Context<Self>) {
        if chosen < self.options.len() && Some(chosen) != self.chosen {
            self.chosen = Some(chosen);
            cx.emit(SelectEvent);
            cx.notify();
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let items = self.options.iter().map(|option| {
            let (this, value) = (this.clone(), option.value.clone());
            MenuItem::new(option.label.clone(), move |_, cx| {
                // There may be others by now.
                let _ = this.update(cx, |this, cx| {
                    if let Some(at) = this.options.iter().position(|option| option.value == value) {
                        this.choose(at, cx);
                    }
                });
            })
        });
        let bounds = self.bounds.get();
        let menu = Menu::new(point(bounds.left(), bounds.bottom() + px(2.)), items.collect())
            .anchor(bounds)
            .min_width(bounds.size.width)
            .choices()
            .active(self.chosen.unwrap_or(0))
            .on_close(move |_, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.open = false;
                    cx.notify();
                });
            });
        self.open = true;
        cx.notify();
        window.defer(cx, |window, cx| {
            overlay::open_menu(menu, window, cx);
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let alt = event.keystroke.modifiers.alt;
        let now = cx.background_executor().now();
        if let Some(letter) = letter(&event.keystroke).filter(|text| *text != " " || self.typed.is_going(now))
        {
            let labels = self.options.iter().map(|option| option.label.as_str());
            let from = self.chosen.unwrap_or(self.options.len().saturating_sub(1));
            if let Some(found) = self.typed.find(letter, from, labels, now) {
                self.choose(found, cx);
            }
            cx.stop_propagation();
            return;
        }
        match event.keystroke.key.as_str() {
            "enter" | "space" | "f4" => self.open(window, cx),
            "down" | "up" if alt => self.open(window, cx),
            "down" | "right" => self.choose(self.chosen.map_or(0, |chosen| chosen + 1), cx),
            "up" | "left" => self.choose(self.chosen.unwrap_or(0).saturating_sub(1), cx),
            "home" => self.choose(0, cx),
            "end" => self.choose(self.options.len().saturating_sub(1), cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn longest(&mut self, size: Pixels, window: &mut Window, cx: &App) -> Pixels {
        *self.longest.get_or_insert_with(|| {
            let tokens = tokens(cx);
            let widths = self.options.iter().map(|option| {
                let run = TextRun {
                    len: option.label.len(),
                    font: tokens.font_ui.clone(),
                    color: tokens.fg,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window.text_system().layout_line(option.label.clone(), size, &[run], None).width
            });
            widths.fold(px(0.), Pixels::max).ceil()
        })
    }
}

impl Render for Select {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let focused =
            self.shown == Shown::Focused || self.open || (!self.disabled && self.focus.is_focused(window));
        let size = if self.in_dialog { tokens.text_lg } else { tokens.text_md };
        let width = (!self.fills).then(|| self.longest(size, window, cx) + px(BESIDE));
        let bounds = self.bounds.clone();
        let placeholder = || self.placeholder.clone().unwrap_or_default();
        let now = self.now().map_or_else(placeholder, |option| option.label.clone());
        div()
            .id("select")
            .test_support()
            .role(Role::ComboBox)
            .aria_label(self.label.get(cx))
            .aria_value(now.clone())
            .aria_expanded(self.open)
            .relative()
            .map(|this| match width {
                Some(width) => this.w(width),
                None => this.w_full(),
            })
            .max_w_full()
            .min_w_0()
            .h(px(if self.in_dialog { 35. } else { 30. }))
            .flex()
            .items_center()
            .gap(px(13.))
            .pl(px(12.))
            .pr(px(2.))
            .bg(tokens.bg_input)
            .border_1()
            .border_color(if focused { tokens.accent } else { tokens.border })
            .rounded(tokens.radius_sm)
            .text_size(size)
            .text_color(tokens.fg)
            .map(|this| match self.disabled {
                true => this.opacity(0.55),
                false => this
                    .track_focus(&self.focus)
                    .cursor_pointer()
                    .on_key_down(cx.listener(Self::on_key))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| match overlay::menu_focus(cx) {
                            // It tells this entity, which is in use now.
                            Some(_) if this.open => window.defer(cx, overlay::close_menu),
                            _ => this.open(window, cx),
                        }),
                    ),
            })
            .child(canvas(move |here, _, _| bounds.set(here), |_, (), _, _| ()).absolute().inset(px(-1.)))
            .child(div().flex_1().min_w_0().truncate().child(now))
            .child(Icon::new(IconName::Down).size(px(12.)).colour(tokens.fg_dim))
            .when(focused && self.in_dialog, |this| this.child(outline(1., 1., 1., tokens.radius_sm, cx)))
            .a11y_disabled(self.disabled)
    }
}
