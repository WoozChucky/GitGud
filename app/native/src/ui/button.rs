use gpui::{
    div, prelude::*, px, svg, App, ClickEvent, ElementId, FocusHandle, SharedString, TimedTransformation,
    Transformation, Window,
};

use super::press::{lit_when, Paint, Press, Shown, DISABLED};
use super::{Icon, IconName};
use crate::theme::{tokens, Tokens};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonKind {
    #[default]
    Plain,
    /// What the user most likely wants.
    Primary,
    /// Commits.
    Success,
    /// Loses something.
    Danger,
    /// Beside another button.
    Ghost,
    /// Leads somewhere else, such as to a web page.
    Link,
}

impl ButtonKind {
    pub const ALL: [Self; 6] =
        [Self::Plain, Self::Primary, Self::Success, Self::Danger, Self::Ghost, Self::Link];

    fn paint(self, tokens: &Tokens, shown: Shown) -> Paint {
        let hovered = shown == Shown::Hovered;
        // Only the plain one looks pressed; the others have a colour of their
        // own under the mouse, and that wins on the web page.
        let pressed = shown == Shown::Pressed;
        let none = gpui::transparent_black();
        match self {
            Self::Plain => Paint {
                bg: match shown {
                    Shown::Hovered => tokens.btn_bg_hover,
                    Shown::Pressed => tokens.btn_bg_active,
                    _ => tokens.btn_bg,
                },
                border: if hovered || pressed { tokens.accent } else { tokens.border },
                text: tokens.fg,
            },
            Self::Primary => Paint {
                bg: if hovered || pressed { tokens.accent_hover() } else { tokens.accent },
                border: tokens.accent,
                text: tokens.on_accent,
            },
            Self::Success => Paint {
                bg: if hovered || pressed { tokens.btn_success_bg_hover } else { tokens.btn_success_bg },
                border: if hovered || pressed { tokens.green } else { tokens.btn_success_border },
                text: tokens.green,
            },
            Self::Danger => Paint {
                bg: if hovered || pressed { tokens.wash_diff_del } else { none },
                border: tokens.red,
                text: tokens.red,
            },
            Self::Ghost | Self::Link => Paint {
                bg: if hovered || pressed { tokens.wash_white } else { none },
                border: none,
                text: match self {
                    _ if hovered || pressed => tokens.fg,
                    Self::Link => tokens.accent,
                    _ => tokens.fg_dim,
                },
            },
        }
    }
}

/// A button with a text.
#[derive(IntoElement)]
pub struct Button {
    press: Press,
    text: Option<SharedString>,
    kind: ButtonKind,
    icon: Option<IconName>,
    is_icon_lit: bool,
    busy: bool,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            press: Press::new(id, label),
            text: None,
            kind: ButtonKind::Plain,
            icon: None,
            is_icon_lit: false,
            busy: false,
        }
    }

    /// What it says instead of its name, where what is around it says the rest.
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    /// Before the text.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The icon has the colour of GitGud while the button can be pressed.
    pub fn icon_lit(mut self, is_icon_lit: bool) -> Self {
        self.is_icon_lit = is_icon_lit;
        self
    }

    /// Something is going on, which the button may end.
    pub fn busy(mut self) -> Self {
        self.busy = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.press.disabled = disabled;
        self
    }

    /// Disabled as well, but the keyboard stays on it: for what is so because it
    /// was pressed.
    pub fn resting(mut self, resting: bool) -> Self {
        self.press.disabled |= resting;
        self.press.keeps_focus = resting;
        self
    }

    /// Also shown while the button is disabled, to say why.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.press.tooltip = Some(text.into());
        self
    }

    /// For whoever has to put the focus there.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.press.focus = Some(focus.clone());
        self
    }

    pub fn on_click(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.press.on_click = Some(Box::new(on_click));
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.press.shown = shown;
        self
    }
}

impl RenderOnce for Button {
    fn render(mut self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let (kind, disabled) = (self.kind, self.press.disabled);
        let text = self.text.take().unwrap_or_else(|| self.press.label.clone());
        let mut now = kind.paint(&tokens, self.press.shown);
        if disabled && kind == ButtonKind::Primary {
            // The browser fades the finished button. GPUI fades each part, and
            // the text would nearly vanish in the colour behind it.
            self.press.is_painted_disabled = true;
            now = Paint {
                bg: now.bg.opacity(DISABLED),
                border: gpui::transparent_black(), // that of the browser cannot be told apart
                text: tokens.bg_alt.blend(now.text.opacity(DISABLED)),
            };
        }
        let hovered = kind.paint(&tokens, Shown::Hovered);
        let pressed = kind.paint(&tokens, Shown::Pressed);
        let is_icon_lit = self.is_icon_lit && !disabled;
        let spinner = self.busy.then(|| Spinner::new((self.press.id.clone(), "busy")));
        self.press
            .element(1., tokens.radius_sm)
            .justify_center()
            .gap(px(6.))
            .px(px(10.))
            .py(px(4.))
            .border_1()
            .border_color(now.border)
            .rounded(tokens.radius_sm)
            .bg(now.bg)
            .text_color(now.text)
            .text_size(tokens.text_md)
            .whitespace_nowrap()
            .when(kind == ButtonKind::Primary, |this| this.font_weight(tokens.semibold))
            .hover(lit_when(!disabled, |style| {
                style.bg(hovered.bg).border_color(hovered.border).text_color(hovered.text)
            }))
            .when(!disabled, |this| this.active(|style| style.bg(pressed.bg).border_color(pressed.border)))
            .children(spinner)
            .children(self.icon.map(|icon| match is_icon_lit {
                true => Icon::new(icon).size(px(14.)).colour(tokens.accent),
                false => Icon::new(icon).size(px(15.)),
            }))
            .child(text)
    }
}

/// A button that is only an icon. Its name is its tooltip.
#[derive(IntoElement)]
pub struct IconButton {
    press: Press,
    icon: IconName,
    busy: bool,
    keeps: bool,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        let mut press = Press::new(id, label.clone());
        press.tooltip = Some(label);
        Self { press, icon, busy: false, keeps: false }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.press.disabled = disabled;
        self
    }

    /// Turns the icon.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// For a button that switches something on and off.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.press.pressed = Some(pressed);
        self
    }

    /// For one that has something open: it looks the same under the mouse then.
    pub fn opened(mut self, open: bool) -> Self {
        self.keeps = open;
        self.pressed(open)
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.press.tooltip = Some(text.into());
        self
    }

    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.press.focus = Some(focus.clone());
        self
    }

    pub fn on_click(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.press.on_click = Some(Box::new(on_click));
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.press.shown = shown;
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let on = self.press.pressed == Some(true);
        let lit = matches!(self.press.shown, Shown::Hovered | Shown::Pressed);
        let (id, disabled) = (self.press.id.clone(), self.press.disabled);
        let colour = match (lit, on) {
            (true, _) => tokens.fg,
            (_, true) => tokens.accent,
            _ => tokens.fg_dim,
        };
        let icon = if self.busy {
            let turning = Spin::new((id, "spin"), self.icon.path(), 900);
            turning.size(px(15.)).colour(colour).into_any_element()
        } else {
            Icon::new(self.icon).size(px(15.)).into_any_element()
        };
        self.press
            .element(1., tokens.radius_sm)
            .justify_center()
            .size(px(28.))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(tokens.radius_sm)
            .text_color(colour)
            .when(lit, |this| this.bg(tokens.wash_white_strong))
            .hover(lit_when(!disabled && !self.keeps, |style| {
                style.bg(tokens.wash_white_strong).text_color(tokens.fg)
            }))
            .child(icon)
    }
}

/// A button in a bar at the top: an icon and a word, without a frame.
#[derive(IntoElement)]
pub struct Tool {
    press: Press,
    icon: IconName,
    busy: bool,
    badge: Option<SharedString>,
    text: bool,
    narrow: bool,
}

impl Tool {
    pub fn new(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Self {
        Self { press: Press::new(id, label), icon, busy: false, badge: None, text: true, narrow: false }
    }

    /// Shows only the icon.
    pub fn icon_only(mut self, icon_only: bool) -> Self {
        self.text = !icon_only;
        self
    }

    /// Takes less room at the sides.
    pub fn narrow(mut self, narrow: bool) -> Self {
        self.narrow = narrow;
        self
    }

    /// A number behind the word; nothing for zero.
    pub fn badge(mut self, count: u32) -> Self {
        self.badge = (count > 0).then(|| count.to_string().into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.press.disabled = disabled;
        self
    }

    /// Turns the icon. It can also be pressed no more.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self.press.disabled |= busy;
        self
    }

    pub fn pressed(mut self, pressed: bool) -> Self {
        self.press.pressed = Some(pressed);
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.press.tooltip = Some(text.into());
        self
    }

    pub fn on_click(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.press.on_click = Some(Box::new(on_click));
        self
    }
}

impl RenderOnce for Tool {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let on = self.press.pressed == Some(true);
        let (id, disabled, label) = (self.press.id.clone(), self.press.disabled, self.press.label.clone());
        let colour = if on { tokens.accent } else { tokens.fg_dim };
        let icon = if self.busy {
            Spin::new((id, "spin"), self.icon.path(), 900).size(px(15.)).colour(colour).into_any_element()
        } else {
            Icon::new(self.icon).size(px(15.)).colour(colour).into_any_element()
        };
        let badge = self.badge.map(|count| {
            div()
                .px(px(5.))
                .rounded(tokens.radius_pill)
                .bg(tokens.accent)
                .text_color(tokens.on_accent)
                .text_size(tokens.text_xs)
                .font_weight(tokens.semibold)
                .line_height(px(15.))
                .child(count)
        });
        self.press
            .element(1., tokens.radius_sm)
            .h(px(30.))
            .px(px(if self.narrow { 6. } else { 9. }))
            .gap(px(if self.narrow { 3. } else { 6. }))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(tokens.radius_sm)
            .text_size(tokens.text_md)
            .text_color(tokens.fg)
            .whitespace_nowrap()
            .when(on, |this| this.bg(tokens.wash_active))
            .when(!disabled, |this| this.hover(|style| style.bg(tokens.wash_white_strong)))
            .child(icon)
            .when(self.text, |this| this.child(label))
            .children(badge)
    }
}

/// A picture that turns. Where Windows is told to show less movement it still
/// does, as on the web page: standing still would look like a program that
/// hangs. It then takes eight steps in two seconds.
#[derive(IntoElement)]
struct Spin {
    id: ElementId,
    path: SharedString,
    /// Milliseconds for one turn.
    turn: u64,
    size: gpui::Pixels,
    colour: gpui::Hsla,
}

impl Spin {
    fn new(id: impl Into<ElementId>, path: impl Into<SharedString>, turn: u64) -> Self {
        Self { id: id.into(), path: path.into(), turn, size: px(12.), colour: gpui::black() }
    }

    fn size(mut self, size: gpui::Pixels) -> Self {
        self.size = size;
        self
    }

    fn colour(mut self, colour: gpui::Hsla) -> Self {
        self.colour = colour;
        self
    }
}

/// How many eighths of a turn are done.
struct Steps(u8);

impl Steps {
    fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
            let step = this.update(cx, |this, cx| {
                this.0 = (this.0 + 1) % 8;
                cx.notify();
            });
            if step.is_err() {
                return; // it is no longer shown
            }
        })
        .detach();
        Self(0)
    }
}

impl RenderOnce for Spin {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let picture = svg().path(self.path).flex_none().size(self.size).text_color(self.colour);
        if cx.reduce_motion() {
            let step = window.use_keyed_state(self.id, cx, |_, cx| Steps::new(cx)).read(cx).0;
            let turned = gpui::radians(f32::from(step) * std::f32::consts::TAU / 8.);
            return picture.with_transformation(Transformation::rotate(turned));
        }
        let turn = std::time::Duration::from_millis(self.turn);
        picture.with_timed_transformation(TimedTransformation::rotation(turn, Transformation::default()))
    }
}

/// Something is going on. What it is stands beside it.
#[derive(IntoElement)]
pub struct Spinner {
    id: ElementId,
}

impl Spinner {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into() }
    }
}

impl RenderOnce for Spinner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let ring = div().absolute().inset_0().rounded_full().border_2().border_color(tokens.border);
        let arc = Spin::new(self.id, super::icon::ARC, 800).colour(tokens.accent);
        div().relative().flex_none().size(px(12.)).child(ring).child(arc)
    }
}

type OnChoose = std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Buttons that belong together, one of which is on.
struct Choices {
    id: ElementId,
    options: Vec<SharedString>,
    chosen: usize,
    disabled: bool,
    on_choose: Option<OnChoose>,
    tooltips: Vec<(usize, SharedString)>,
    shown: Vec<Shown>,
    small: bool,
}

impl Choices {
    fn new(id: impl Into<ElementId>, options: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        Self {
            id: id.into(),
            options: options.into_iter().map(Into::into).collect(),
            chosen: 0,
            disabled: false,
            on_choose: None,
            tooltips: Vec::new(),
            shown: Vec::new(),
            small: false,
        }
    }

    fn presses(self) -> impl Iterator<Item = (usize, bool, Press)> {
        let Self { options, chosen, disabled, on_choose, tooltips, shown, .. } = self;
        options.into_iter().enumerate().map(move |(at, label)| {
            let mut press = Press::new(at, label);
            press.disabled = disabled;
            press.pressed = Some(at == chosen);
            press.tooltip = tooltips.iter().find(|(of, _)| *of == at).map(|(_, text)| text.clone());
            press.shown = shown.get(at).copied().unwrap_or_default();
            press.on_click = on_choose.clone().map(|on_choose| -> super::press::OnClick {
                Box::new(move |_, window, cx| on_choose(at, window, cx))
            });
            (at, at == chosen, press)
        })
    }
}

macro_rules! choices {
    ($name:ident) => {
        impl $name {
            pub fn new(
                id: impl Into<ElementId>,
                options: impl IntoIterator<Item = impl Into<SharedString>>,
            ) -> Self {
                Self(Choices::new(id, options))
            }

            pub fn chosen(mut self, chosen: usize) -> Self {
                self.0.chosen = chosen;
                self
            }

            pub fn disabled(mut self, disabled: bool) -> Self {
                self.0.disabled = disabled;
                self
            }

            /// Told the number of the option, also of the one that is on.
            pub fn on_choose(mut self, on_choose: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
                self.0.on_choose = Some(std::rc::Rc::new(on_choose));
                self
            }

            /// Explains one of the options.
            pub fn tooltip(mut self, option: usize, text: impl Into<SharedString>) -> Self {
                self.0.tooltips.push((option, text.into()));
                self
            }

            /// How each option looks, for the gallery.
            pub fn shown(mut self, shown: impl Into<Vec<Shown>>) -> Self {
                self.0.shown = shown.into();
                self
            }
        }
    };
}

/// Options in one frame.
#[derive(IntoElement)]
pub struct Segment(Choices);

choices!(Segment);

impl RenderOnce for Segment {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let (id, disabled) = (self.0.id.clone(), self.0.disabled);
        let last = self.0.options.len().saturating_sub(1);
        // What is inside the frame, whose corners do not clip it.
        let corner = tokens.radius_sm - px(1.);
        div()
            .id(id)
            .flex_none()
            .flex()
            .border_1()
            .border_color(tokens.border)
            .rounded(tokens.radius_sm)
            .children(self.0.presses().map(|(at, on, press)| {
                let lit = matches!(press.shown, Shown::Hovered | Shown::Pressed);
                let label = press.label.clone();
                press
                    .element(0., px(0.))
                    .px(px(10.))
                    .py(px(3.))
                    .text_size(tokens.text_sm)
                    .whitespace_nowrap()
                    .text_color(if on || lit { tokens.fg } else { tokens.fg_dim })
                    .when(on, |this| this.bg(tokens.wash_active))
                    .when(lit, |this| this.bg(tokens.wash_white))
                    .when(at == 0, |this| this.rounded_l(corner))
                    .when(at == last, |this| this.rounded_r(corner))
                    .when(at > 0, |this| this.border_l_1().border_color(tokens.border))
                    .hover(lit_when(!disabled, |style| style.bg(tokens.wash_white).text_color(tokens.fg)))
                    .child(label)
            }))
    }
}

/// Options side by side, each with a frame of its own.
#[derive(IntoElement)]
pub struct ToggleRow(Choices);

choices!(ToggleRow);

impl ToggleRow {
    /// As they are in the head of a list.
    pub fn small(mut self) -> Self {
        self.0.small = true;
        self
    }
}

impl RenderOnce for ToggleRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let (id, disabled) = (self.0.id.clone(), self.0.disabled);
        let (x, y, size) = match self.0.small {
            true => (8., 2., tokens.text_sm),
            false => (10., 4., tokens.text_md),
        };
        // In a narrow place they go below each other.
        let row = div().id(id).flex_none().max_w_full().flex().flex_wrap().gap(px(4.));
        row.children(self.0.presses().map(|(_, on, press)| {
            let shown = press.shown;
            let label = press.label.clone();
            press
                .element(1., tokens.radius_sm)
                .px(px(x))
                .py(px(y))
                .border_1()
                .rounded(tokens.radius_sm)
                .text_size(size)
                .whitespace_nowrap()
                .map(|this| match shown {
                    Shown::Hovered => this.bg(tokens.btn_bg_hover).border_color(tokens.accent),
                    Shown::Pressed => this.bg(tokens.btn_bg_active).border_color(tokens.accent),
                    _ if on => this.bg(tokens.wash_active).border_color(tokens.accent_line),
                    _ => this.border_color(tokens.border),
                })
                .text_color(if on { tokens.fg } else { tokens.fg_dim })
                .when(!disabled, |this| {
                    this.hover(|style| style.bg(tokens.btn_bg_hover).border_color(tokens.accent))
                        .active(|style| style.bg(tokens.btn_bg_active))
                })
                .child(label)
        }))
    }
}
