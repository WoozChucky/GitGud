//! What everything that can be pressed has in common: a name and a role for
//! screen readers, the ring that shows the keyboard where it is, a tooltip,
//! and that nothing happens while it is disabled.

use std::cell::Cell;
use std::rc::Weak;
use std::time::Duration;

use gpui::{
    canvas, deferred, div, point, prelude::*, px, AnyElement, AnyView, App, Bounds, ClickEvent,
    DispatchPhase, Div, ElementId, FocusHandle, Global, Hsla, Interactivity, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, Role, SharedString, Stateful, StyleRefinement, Task, Toggled,
    Window,
};
use gpui_base::{A11yDisabledExt as _, ObservedElement, TestSupportExt as _};

use super::placed::{self, fit, placed};
use super::{in_sight, Anchor};
use crate::overlay::{self, layer};
use crate::soon::{self, After};
use crate::theme::tokens;

pub type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// How much is left of what is disabled.
pub const DISABLED: f32 = 0.45;

/// How a control looks, apart from what the mouse and the keyboard do to it.
/// The gallery shows all of them at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    /// As it is.
    #[default]
    Real,
    Hovered,
    Pressed,
    Focused,
}

/// The outline of what has the focus, two pixels wide and one pixel away, for
/// a control with the given border. Its parent has to be `relative`.
pub fn ring(border: f32, radius: Pixels, cx: &App) -> Div {
    outline(border, 1., 2., radius, cx).child(in_sight::mark())
}

/// The same for a row of a list, within its edges.
pub fn row_ring(cx: &App) -> Div {
    div().absolute().inset_0().border_1().border_color(tokens(cx).accent_line).child(in_sight::mark())
}

/// An outline `gap` pixels away. GPUI has none, so this is an element of its
/// own, which takes no room.
pub fn outline(border: f32, gap: f32, width: f32, radius: Pixels, cx: &App) -> Div {
    let out = gap + width;
    div()
        .absolute()
        .inset(px(-out - border))
        .border(px(width))
        .border_color(tokens(cx).accent)
        .rounded(radius + px(out))
}

/// How the focus is moved, for `:focus-visible` as Chromium has it.
#[derive(Default)]
struct Moves {
    /// A key was pressed after the last button of the mouse. GPUI has an answer
    /// of its own, but there the mouse only has to move.
    by_keyboard: bool,
    /// The user moved the focus with the mouse the last time, not with Tab.
    with_mouse: bool,
    /// The last Tab was one with Shift.
    backwards: bool,
    /// What got the focus from a dialog that opened, and shows it although the
    /// last thing pressed was the mouse.
    placed: Option<FocusHandle>,
}

impl Global for Moves {}

pub(super) fn init(cx: &mut App) {
    cx.set_global(Moves::default());
    let watch = cx.intercept_keystrokes(|event, window, cx| {
        // GPUI draws everything again for the first key after the mouse.
        let moves = cx.global_mut::<Moves>();
        let with = event.keystroke.modifiers;
        // A shortcut is not for what has the focus.
        if !(with.control || with.alt || with.platform) {
            moves.by_keyboard = true;
            if event.keystroke.key == "tab" {
                (moves.with_mouse, moves.backwards) = (false, with.shift);
            }
            in_sight::key_pressed(cx);
        }
        // It ends dragging, whatever has the focus, and is not for that then.
        if event.keystroke.key == "escape" && cx.stop_active_drag(window) {
            cx.stop_propagation();
        }
    });
    watch.detach();
}

/// Whether what has the focus shows it, as with `:focus-visible` in a browser:
/// after any key but a shortcut, until the mouse is pressed somewhere.
pub fn is_by_keyboard(cx: &App) -> bool {
    cx.global::<Moves>().by_keyboard
}

/// Whether the keyboard came from below, for what has several places for it.
pub(super) fn is_backwards(cx: &App) -> bool {
    cx.global::<Moves>().backwards
}

/// Puts the focus into what has just opened. A browser shows it there, unless
/// the mouse has moved the focus before.
pub(crate) fn place_focus(focus: &FocusHandle, window: &mut Window, cx: &mut App) {
    focus.focus(window, cx);
    let moves = cx.global_mut::<Moves>();
    moves.placed = (!moves.with_mouse).then(|| focus.clone());
}

/// For `.hover(…)` of what sometimes looks the same under the mouse, because it
/// is disabled or in front. It must not go without `.hover` then: GPUI keeps the
/// colour of a text from the last time it was under the mouse, and would not
/// hear that the mouse has left.
pub fn lit_when(
    on: bool,
    style: impl FnOnce(StyleRefinement) -> StyleRefinement,
) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    move |before| if on { style(before) } else { before }
}

/// Whether to draw a ring around what has this focus.
pub fn is_ringed(focus: &FocusHandle, window: &Window, cx: &App) -> bool {
    let moves = cx.global::<Moves>();
    focus.is_focused(window) && (moves.by_keyboard || moves.placed.as_ref() == Some(focus))
}

/// The focus of an element that nobody else keeps one for. GPUI finds it again
/// by the names of all elements around the one that is being drawn *now*. So
/// this is for an element that is made where it stands, which [`Press`] and
/// [`with_focus`] see to: asked for while the parts of a row are put together,
/// before the row is there, all rows would get the same one.
pub(super) fn focus_of(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    let key = ElementId::from((id.clone(), "focus"));
    window.use_keyed_state(key, cx, |_, cx| cx.focus_handle()).read(cx).clone()
}

/// The same for elements that a view lays out by itself, and of which it has to
/// know before that which one has the keyboard. Their ids have to be different
/// in all of the view.
pub(crate) fn focus_in_view(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    focus_of(id, window, cx)
}

type Make = Box<dyn FnOnce(FocusHandle, &mut Window, &mut App) -> AnyElement>;

/// An element with a focus of its own, which it keeps as long as it is drawn.
#[derive(IntoElement)]
pub struct WithFocus {
    id: ElementId,
    make: Make,
}

/// `make` is given the focus for the element with this id.
pub fn with_focus<E: IntoElement>(
    id: impl Into<ElementId>,
    make: impl FnOnce(FocusHandle, &mut Window, &mut App) -> E + 'static,
) -> WithFocus {
    WithFocus {
        id: id.into(),
        make: Box::new(move |focus, window, cx| make(focus, window, cx).into_any_element()),
    }
}

impl RenderOnce for WithFocus {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = focus_of(&self.id, window, cx);
        (self.make)(focus, window, cx)
    }
}

/// The parts of a control that is not drawn yet.
pub struct Press {
    pub id: ElementId,
    /// Its name, also for a button that shows only an icon.
    pub label: SharedString,
    pub role: Role,
    pub disabled: bool,
    /// Also while it is disabled.
    pub keeps_focus: bool,
    /// It has colours of its own for being disabled, and is not made paler.
    pub is_painted_disabled: bool,
    /// For a button that stays pressed.
    pub pressed: Option<bool>,
    pub tooltip: Option<SharedString>,
    pub focus: Option<FocusHandle>,
    /// The keyboard has another way to do the same, and passes this by.
    pub mouse_only: bool,
    pub on_click: Option<OnClick>,
    pub shown: Shown,
}

impl Press {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            role: Role::Button,
            disabled: false,
            keeps_focus: false,
            is_painted_disabled: false,
            pressed: None,
            tooltip: None,
            focus: None,
            mouse_only: false,
            on_click: None,
            shown: Shown::Real,
        }
    }

    /// The element, with a ring that fits its border and its corners.
    pub fn element(self, border: f32, radius: Pixels) -> Pressed {
        let element = div()
            .id(self.id.clone())
            .test_support()
            .role(self.role)
            .aria_label(self.label)
            .when_some(self.pressed, |this, pressed| {
                this.aria_toggled(if pressed { Toggled::True } else { Toggled::False })
            })
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .when_some(self.tooltip, |this, text| this.tooltip(tooltip(text)))
            .map(|this| {
                if self.disabled {
                    let paler = if self.is_painted_disabled { 1. } else { DISABLED };
                    return this.opacity(paler).cursor_default();
                }
                let this = this.cursor_pointer();
                match self.on_click {
                    Some(on_click) => this.on_click(on_click),
                    None => this,
                }
            });
        Pressed {
            element,
            id: self.id,
            disabled: self.disabled,
            has_focus: !self.disabled || self.keeps_focus,
            focus: self.focus,
            mouse_only: self.mouse_only,
            shown: self.shown,
            seen_in: None,
            border,
            radius,
        }
    }
}

/// What can be pressed, as an element. It gets its focus when it is drawn, so
/// that it is its own wherever it stands.
#[derive(IntoElement)]
pub struct Pressed {
    element: ObservedElement<Stateful<Div>>,
    id: ElementId,
    disabled: bool,
    has_focus: bool,
    focus: Option<FocusHandle>,
    mouse_only: bool,
    shown: Shown,
    seen_in: Option<SharedString>,
    border: f32,
    radius: Pixels,
}

impl Pressed {
    /// Only seen while the mouse is on this group, or the keyboard on it.
    pub fn seen_in(mut self, group: impl Into<SharedString>) -> Self {
        self.seen_in = Some(group.into());
        self
    }
}

impl Styled for Pressed {
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}

impl InteractiveElement for Pressed {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.element.interactivity()
    }
}

impl StatefulInteractiveElement for Pressed {}

impl ParentElement for Pressed {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.element.extend(elements);
    }
}

impl RenderOnce for Pressed {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self.focus.unwrap_or_else(|| focus_of(&self.id, window, cx));
        let is_reached = self.has_focus && !self.mouse_only;
        let ringed = self.shown == Shown::Focused || (self.has_focus && is_ringed(&focus, window, cx));
        self.element
            .when(is_reached, |this| this.track_focus(&focus.tab_stop(true)))
            .when_some(self.seen_in.filter(|_| !ringed), |this, group| {
                this.opacity(0.).group_hover(group, |style| style.opacity(1.))
            })
            .when(ringed, |this| this.child(ring(self.border, self.radius, cx)))
            .a11y_disabled(self.disabled)
    }
}

/// The colours of a control in one state.
#[derive(Clone, Copy)]
pub struct Paint {
    pub bg: Hsla,
    pub border: Hsla,
    pub text: Hsla,
}

/// GPUI shows a tooltip this long after the mouse has come to an element, unless
/// it has left it by then.
const DELAY: Duration = Duration::from_millis(500);
/// Longer than timers of Windows are out of step.
const MARGIN: Duration = Duration::from_millis(20);

/// Keeps tooltips from lying on what a press has opened. GPUI goes on waiting
/// when an element is pressed, begins again when the mouse moves on it
/// afterwards, and does not see what covers it by then.
///
/// GPUI does not say which element a tooltip is for, so this goes by the time:
/// what is under the mouse at a press has had its turn one [`DELAY`] later. An
/// empty tooltip is shown then instead, and GPUI keeps that until the mouse has
/// left the element.
#[derive(Default)]
struct Hush {
    /// How often it was asked for. What showed before is gone.
    count: u64,
    /// Where a button of the mouse went down, while it is.
    held_at: Option<Point<Pixels>>,
    /// Runs until everything that waited has had its turn.
    timer: Option<Task<()>>,
    /// The list of the bell, while it is open.
    only_in: Option<Weak<Cell<Bounds<Pixels>>>>,
}

impl Global for Hush {}

impl Hush {
    /// Which count a tooltip belongs to that shows now, unless none may.
    fn allows(window: &Window, cx: &mut App) -> Option<u64> {
        let (is_menu_open, is_open) = (overlay::is_menu_open(cx), overlay::is_open(cx));
        let hush = cx.default_global::<Self>();
        let is_beside = hush
            .only_in
            .as_ref()
            .and_then(Weak::upgrade)
            .is_some_and(|only_in| !only_in.get().contains(&window.mouse_position()));
        let is_quiet = hush.held_at.is_some()
            || hush.timer.is_some()
            || is_menu_open
            // A dialog is above the list, and what it covers has no mouse.
            || (is_beside && !is_open);
        (!is_quiet).then_some(hush.count)
    }
}

/// What is under the mouse now has no tooltip until the mouse has left it. For
/// presses, and for what opens by itself.
pub(crate) fn hush(cx: &mut App) {
    let timer = cx.spawn(async |cx| {
        cx.background_executor().timer(DELAY + MARGIN).await;
        cx.update(|cx| cx.default_global::<Hush>().timer = None);
    });
    let hush = cx.default_global::<Hush>();
    hush.count += 1;
    hush.timer = Some(timer);
}

/// While something is open that has tooltips of its own, but does not keep the
/// mouse from what is beside it.
pub(crate) fn tooltips_only_in(place: Option<&Anchor>, cx: &mut App) {
    cx.default_global::<Hush>().only_in = place.map(Anchor::weak);
}

/// Hears of every press in the window, before what is pressed does.
pub(crate) fn watch_mouse() -> impl IntoElement {
    let listen = |_, (), window: &mut Window, _: &mut App| {
        window.on_mouse_event(|event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                soon::draw(After::Click, cx);
                let moves = cx.global_mut::<Moves>();
                if std::mem::take(&mut moves.by_keyboard) | moves.placed.take().is_some() {
                    window.refresh(); // wherever the ring is
                }
                let before = window.focused(cx);
                window.defer(cx, move |window, cx| {
                    let now = window.focused(cx).filter(|now| now.tab_stop);
                    if now.is_some() && now != before {
                        cx.global_mut::<Moves>().with_mouse = true;
                    }
                });
                hush(cx);
                cx.default_global::<Hush>().held_at = Some(event.position);
            }
        });
        window.on_mouse_event(|_: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            soon::draw(After::Click, cx);
            if release(cx) && !window.last_input_was_touch() {
                window.defer(cx, wait_again);
            }
        });
        window.on_mouse_event(|event: &MouseMoveEvent, phase, window, cx| {
            // It was let go where the window could not hear of it.
            if phase == DispatchPhase::Capture && event.pressed_button.is_none() {
                release(cx);
                cx.stop_active_drag(window);
            }
        });
    };
    let listen = canvas(|_, _, _| (), listen).absolute().size_0();
    div().absolute().size_0().child(in_sight::begin()).child(listen)
}

/// Belongs into everything with `.on_drag(…)`, which has to be `relative` or
/// `absolute`: only from here on a press is taken for more than that, as in the
/// graph of the web page. GPUI asks for two pixels, which a quick click often
/// moves, and would then do nothing.
pub fn steady() -> impl IntoElement {
    const START: f32 = 5.;
    let listen = |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble || cx.has_active_drag() {
                return;
            }
            let held_at = cx.try_global::<Hush>().and_then(|hush| hush.held_at);
            let is_still = held_at.is_some_and(|at| {
                let moved = event.position - at;
                bounds.contains(&at) && f32::from(moved.x).abs() + f32::from(moved.y).abs() < START
            });
            if is_still {
                cx.stop_propagation();
            }
        });
    };
    canvas(|_, _, _| (), listen).absolute().inset_0()
}

/// Whether a button was down.
fn release(cx: &mut App) -> bool {
    let was_held = cx.try_global::<Hush>().is_some_and(|hush| hush.held_at.is_some());
    if was_held {
        cx.default_global::<Hush>().held_at = None;
        hush(cx);
    }
    was_held
}

/// A press ends the waiting. With the next move of the mouse it would begin
/// again, and nobody could tell whether that is still on the same element. So
/// it begins at once, with a move to where the mouse is.
fn wait_again(window: &mut Window, cx: &mut App) {
    let (position, modifiers) = (window.mouse_position(), window.modifiers());
    let here = MouseMoveEvent { position, pressed_button: None, modifiers };
    window.dispatch_event(PlatformInput::MouseMove(here), cx);
    hush(cx);
}

struct Tooltip {
    text: SharedString,
    /// See [`Hush::allows`].
    of: Option<u64>,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.of != cx.try_global::<Hush>().map(|hush| hush.count) {
            return gpui::Empty.into_any_element();
        }
        tip(&self.text, cx).into_any_element()
    }
}

fn tip(text: &SharedString, cx: &App) -> impl IntoElement {
    let tokens = tokens(cx);
    super::text(cx)
        .id(ElementId::from((ElementId::from("tooltip"), text.clone())))
        .test_support()
        .max_w(px(480.))
        .px(px(8.))
        .py(px(4.))
        .bg(tokens.bg_alt)
        .border_1()
        .border_color(tokens.border)
        .rounded(tokens.radius_sm)
        .text_size(tokens.text_md)
        .child(text.clone())
}

/// The same at once, for what has the keyboard: below `of`, or above it when
/// there is no room.
pub(super) fn tip_beside(of: Bounds<Pixels>, text: &SharedString, cx: &App) -> AnyElement {
    const GAP: Pixels = px(4.);
    let beside = move |size: gpui::Size<Pixels>, window: gpui::Size<Pixels>| {
        let below = of.bottom() + GAP;
        let is_below = below + size.height <= window.height - placed::MARGIN;
        let top = if is_below { below } else { of.top() - GAP - size.height };
        point(fit(of.left(), size.width, window.width), top.max(placed::MARGIN))
    };
    let tip = div().absolute().top_0().left_0().child(placed(tip(text, cx), beside));
    deferred(tip).with_priority(overlay::front(cx) + layer::HOVER_CARD).into_any_element()
}

/// For `.tooltip(…)` of an element. It does not show after a press until the
/// mouse has left the element, nor beside a menu or the list of the bell.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |window, cx| {
        let of = Hush::allows(window, cx);
        cx.new(|_| Tooltip { text: text.clone(), of }).into()
    }
}
