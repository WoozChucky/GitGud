use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, deferred, div, point, prelude::*, px, AnyElement, App, Bounds, Context, DispatchPhase, Entity,
    FocusHandle, KeyDownEvent, MouseDownEvent, PathBuilder, Pixels, Point, Role, ScrollEvent, ScrollHandle,
    SharedString, Size, Subscription, Window,
};
use gpui_base::{A11yDisabledExt as _, Scrollbar, TestSupportExt as _};

use crate::theme::tokens;
use crate::ui::{fit, letter, placed, TypeAhead};

type OnPick = Rc<dyn Fn(&mut Window, &mut App)>;
type OnClose = Box<dyn FnOnce(&mut Window, &mut App)>;
type Seen = Rc<Cell<Bounds<Pixels>>>;

const MARGIN: Pixels = px(8.);

/// A line of a menu.
#[derive(Clone)]
pub struct MenuItem {
    label: SharedString,
    kind: Kind,
    disabled: bool,
    danger: bool,
    separated: bool,
}

#[derive(Clone)]
enum Kind {
    Pick(OnPick),
    /// Opens another menu beside it.
    More(Vec<MenuItem>),
    /// Only says something.
    Hint,
}

impl MenuItem {
    /// `on_pick` runs once the menu is closed and the focus is back.
    pub fn new(label: impl Into<SharedString>, on_pick: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self::of(label, Kind::Pick(Rc::new(on_pick)))
    }

    pub fn more(label: impl Into<SharedString>, items: Vec<MenuItem>) -> Self {
        Self::of(label, Kind::More(items))
    }

    pub fn hint(label: impl Into<SharedString>) -> Self {
        Self::of(label, Kind::Hint)
    }

    fn of(label: impl Into<SharedString>, kind: Kind) -> Self {
        Self { label: label.into(), kind, disabled: false, danger: false, separated: false }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Loses something.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// With a line above it, unless it is the first.
    pub fn separated(mut self) -> Self {
        self.separated = true;
        self
    }

    fn is_usable(&self) -> bool {
        !self.disabled && !matches!(self.kind, Kind::Hint)
    }

    fn items(&self) -> Option<&[MenuItem]> {
        match &self.kind {
            Kind::More(items) => Some(items),
            _ => None,
        }
    }
}

/// A menu that is not open yet.
pub struct Menu {
    at: Point<Pixels>,
    items: Vec<MenuItem>,
    anchor: Option<Bounds<Pixels>>,
    min_width: Pixels,
    active: Option<usize>,
    choices: bool,
    on_close: Option<OnClose>,
}

impl Menu {
    /// Its corner goes to `at`, as far as there is room.
    pub fn new(at: Point<Pixels>, items: Vec<MenuItem>) -> Self {
        Self { at, items, anchor: None, min_width: px(200.), active: None, choices: false, on_close: None }
    }

    /// What the menu belongs to. Pressing it is left to that, so that it can
    /// close the menu instead of opening it again.
    pub fn anchor(mut self, anchor: Bounds<Pixels>) -> Self {
        self.anchor = Some(anchor);
        self
    }

    pub fn min_width(mut self, width: Pixels) -> Self {
        self.min_width = width;
        self
    }

    /// The item that is marked at first.
    pub fn active(mut self, item: usize) -> Self {
        self.active = Some(item);
        self
    }

    /// For the options of a field: typing letters goes to one, and Space picks.
    pub fn choices(mut self) -> Self {
        self.choices = true;
        self
    }

    /// However it closes, before anything is picked.
    pub fn on_close(mut self, on_close: impl FnOnce(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Box::new(on_close));
        self
    }
}

pub(super) struct OpenMenu {
    pub id: u64,
    pub view: Entity<MenuView>,
    pub focus: FocusHandle,
    layer: usize,
    /// What had the focus.
    before: Option<FocusHandle>,
    on_close: Option<OnClose>,
}

impl OpenMenu {
    pub fn new(id: u64, layer: usize, menu: Menu, window: &mut Window, cx: &mut App) -> Self {
        let focus = cx.focus_handle();
        let before = window.focused(cx);
        focus.focus(window, cx);
        let on_close = menu.on_close;
        let scroll = ScrollHandle::new();
        if let Some(active) = menu.active {
            scroll.scroll_to_item(row_of(&menu.items, active));
        }
        let view = cx.new(|cx| MenuView {
            at: menu.at,
            items: menu.items,
            anchor: menu.anchor,
            min_width: menu.min_width,
            active: menu.active,
            open: None,
            inner: None,
            focus: focus.clone(),
            seen: Seen::default(),
            seen_flyout: Seen::default(),
            seen_parent: Seen::default(),
            scroll,
            scroll_inner: ScrollHandle::new(),
            typed: menu.choices.then(TypeAhead::default),
            _resized: cx.observe_window_bounds(window, |_, window, cx| close_later(window, cx)),
        });
        Self { id, view, focus, layer, before, on_close }
    }

    /// After it was taken from the overlay.
    pub fn closed(self, window: &mut Window, cx: &mut App) {
        // Somebody else may have asked for the focus by now.
        if self.focus.is_focused(window) || window.focused(cx).is_none() {
            match self.before {
                Some(before) => before.focus(window, cx),
                None => window.blur(cx),
            }
        }
        if let Some(on_close) = self.on_close {
            on_close(window, cx);
        }
    }

    pub fn element(&self) -> impl IntoElement + use<> {
        deferred(div().absolute().inset_0().child(self.view.clone())).with_priority(self.layer)
    }
}

/// A menu cannot be taken away while it handles an event.
fn close_later(window: &mut Window, cx: &mut App) {
    window.defer(cx, super::close_menu);
}

pub(super) struct MenuView {
    at: Point<Pixels>,
    items: Vec<MenuItem>,
    anchor: Option<Bounds<Pixels>>,
    min_width: Pixels,
    /// The item the keyboard or the mouse is on.
    active: Option<usize>,
    /// The item whose own menu is open.
    open: Option<usize>,
    /// The item of that menu the keyboard is on. `None` while the keyboard is
    /// in the first one.
    inner: Option<usize>,
    focus: FocusHandle,
    seen: Seen,
    seen_flyout: Seen,
    seen_parent: Seen,
    scroll: ScrollHandle,
    scroll_inner: ScrollHandle,
    /// For a menu of choices.
    typed: Option<TypeAhead>,
    _resized: Subscription,
}

/// The next usable item in a direction, past the ends.
fn step(items: &[MenuItem], from: Option<usize>, forward: bool) -> Option<usize> {
    let usable: Vec<usize> =
        (0..items.len()).filter(|at| items.get(*at).is_some_and(MenuItem::is_usable)).collect();
    let last = usable.len().checked_sub(1)?;
    let now = from.and_then(|from| usable.iter().position(|at| *at == from));
    let next = match (now, forward) {
        (None, true) => 0,
        (None, false) => last,
        (Some(now), true) => {
            if now == last {
                0
            } else {
                now + 1
            }
        }
        (Some(now), false) => now.checked_sub(1).unwrap_or(last),
    };
    usable.get(next).copied()
}

/// The number of the element that shows an item: lines between the items are
/// elements too.
fn row_of(items: &[MenuItem], item: usize) -> usize {
    item + items.iter().take(item + 1).skip(1).filter(|item| item.separated).count()
}

impl MenuView {
    pub fn set_items(&mut self, items: Vec<MenuItem>, cx: &mut Context<Self>) {
        let still = |at: &usize| items.get(*at).is_some_and(MenuItem::is_usable);
        self.active = self.active.filter(still);
        self.open = self.open.filter(|at| items.get(*at).is_some_and(|item| item.items().is_some()));
        self.inner = self.inner.filter(|_| self.open.is_some());
        self.items = items;
        cx.notify();
    }

    fn inner_items(&self) -> &[MenuItem] {
        self.open.and_then(|at| self.items.get(at)?.items()).unwrap_or_default()
    }

    /// Opens the menu of an item. The keyboard goes with it, the mouse finds
    /// its way by itself.
    fn enter(&mut self, at: usize, with_keyboard: bool, cx: &mut Context<Self>) {
        if self.items.get(at).is_some_and(|item| item.is_usable() && item.items().is_some()) {
            self.active = Some(at);
            if self.open != Some(at) {
                self.seen_flyout = Seen::default();
                self.scroll_inner = ScrollHandle::new();
                self.inner = None;
            }
            self.open = Some(at);
            if with_keyboard {
                self.inner = step(self.inner_items(), None, true);
            }
            cx.notify();
        }
    }

    fn pick(&mut self, item: &MenuItem, window: &mut Window, cx: &mut Context<Self>) {
        let Kind::Pick(on_pick) = &item.kind else { return };
        let on_pick = on_pick.clone();
        window.defer(cx, move |window, cx| {
            super::close_menu(window, cx);
            // Not in the same breath: the focus that is back has to be known
            // to the window before an action is sent there.
            window.defer(cx, move |window, cx| on_pick(window, cx));
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Nothing goes past an open menu, and Tab has nowhere to go.
        cx.stop_propagation();
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        if self.type_letter(event, cx) {
            return;
        }
        let inside = self.inner.is_some();
        match event.keystroke.key.as_str() {
            "escape" => close_later(window, cx),
            "down" | "up" => {
                let forward = event.keystroke.key == "down";
                if inside {
                    self.inner = step(self.inner_items(), self.inner, forward);
                    if let Some(inner) = self.inner {
                        self.scroll_inner.scroll_to_item(row_of(self.inner_items(), inner));
                    }
                    cx.notify();
                } else {
                    self.go_to(step(&self.items, self.active, forward), cx);
                }
            }
            "right" if !inside => {
                if let Some(active) = self.active {
                    self.enter(active, true, cx);
                }
            }
            "left" if self.open.is_some() => {
                self.open = None;
                self.inner = None;
                cx.notify();
            }
            // In the first menu Space does nothing, as on the web page.
            key @ ("enter" | "space") if key == "enter" || inside || self.typed.is_some() => {
                let (items, at) =
                    if inside { (self.inner_items(), self.inner) } else { (&self.items[..], self.active) };
                let Some((at, item)) = at.and_then(|at| Some((at, items.get(at)?.clone()))) else { return };
                if item.items().is_some() {
                    self.enter(at, true, cx);
                } else if item.is_usable() {
                    self.pick(&item, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Puts the keyboard on an item of the first menu and shows it.
    fn go_to(&mut self, item: Option<usize>, cx: &mut Context<Self>) {
        self.active = item;
        if let Some(item) = item {
            self.scroll.scroll_to_item(row_of(&self.items, item));
        }
        cx.notify();
    }

    /// Goes to the choice that begins with what is typed. Says whether the key
    /// was a letter; Space is one only after others.
    fn type_letter(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let (Some(typed), Some(letter)) = (&mut self.typed, letter(&event.keystroke)) else { return false };
        let now = cx.background_executor().now();
        if letter == " " && !typed.is_going(now) {
            return false;
        }
        let labels = self.items.iter().map(|item| item.label.as_str());
        let found = typed.find(letter, self.active.unwrap_or(0), labels, now);
        if found.is_some() {
            self.go_to(found, cx);
        }
        true
    }

    /// The lines of the menu, or of the one beside it.
    fn rows(&self, inner: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tokens = tokens(cx);
        let (items, active) =
            if inner { (self.inner_items(), self.inner) } else { (&self.items[..], self.active) };
        let mut rows = Vec::with_capacity(items.len());
        for (at, item) in items.iter().enumerate() {
            if let Kind::Hint = item.kind {
                let hint = div().flex_none().px(px(10.)).pt(px(4.)).pb(px(6.));
                let hint = hint.text_color(tokens.fg_dim).text_size(tokens.text_sm).child(item.label.clone());
                rows.push(hint.into_any_element());
                continue;
            }
            if item.separated && at > 0 {
                let line = div().flex_none().h(px(1.)).mx(px(8.)).my(px(3.)).bg(tokens.border);
                rows.push(line.into_any_element());
            }
            let more = item.items().is_some();
            let is_open = !inner && self.open == Some(at);
            let wash = if item.danger { tokens.wash_diff_del } else { tokens.wash_white_strong };
            let colour = match (item.disabled, item.danger) {
                (_, true) => tokens.red,
                (true, false) => tokens.fg_dim,
                _ => tokens.fg,
            };
            let row = div()
                .id(("item", at))
                .test_support()
                .role(Role::MenuItem)
                .aria_label(item.label.clone())
                .when(more, |this| this.aria_expanded(is_open))
                .when(active == Some(at), |this| {
                    let this = if item.disabled { this } else { this.bg(wash) };
                    if inner || self.inner.is_none() {
                        this.aria_active_descendant()
                    } else {
                        this
                    }
                })
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_h(px(28.))
                .px(px(10.))
                .py(px(4.))
                .rounded(tokens.radius_sm)
                .text_size(tokens.text_md)
                .text_color(colour)
                .when(item.disabled, |this| this.opacity(0.45))
                .when(!item.disabled, |this| {
                    let picked = item.clone();
                    this.cursor_pointer()
                        .hover(|style| style.bg(wash))
                        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                            if *over && !inner {
                                this.active = Some(at);
                                this.inner = None;
                                this.enter(at, false, cx);
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| match more {
                            true => this.enter(at, true, cx),
                            false => this.pick(&picked, window, cx),
                        }))
                })
                .child(div().flex_1().whitespace_nowrap().child(item.label.clone()))
                .when(more, |this| this.child(arrow(cx)))
                .when(is_open, |this| {
                    let seen = self.seen_parent.clone();
                    this.child(watch(seen))
                });
            rows.push(row.a11y_disabled(item.disabled).into_any_element());
        }
        rows
    }
}

/// Remembers where an element is. It has to be `relative`.
fn watch(seen: Seen) -> impl IntoElement {
    canvas(move |here, _, _| seen.set(here), |_, (), _, _| ()).absolute().inset_0()
}

/// Says that there is more: a triangle of five by eight pixels.
fn arrow(cx: &App) -> impl IntoElement {
    let colour = tokens(cx).fg_dim;
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        let mut path = PathBuilder::fill();
        path.move_to(bounds.origin);
        path.line_to(point(bounds.right(), bounds.center().y));
        path.line_to(bounds.bottom_left());
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, colour);
        }
    };
    canvas(|_, _, _| (), paint).flex_none().w(px(5.)).h(px(8.))
}

fn card(
    id: &'static str,
    min_width: Pixels,
    room: Size<Pixels>,
    scroll: &ScrollHandle,
    rows: Vec<AnyElement>,
    cx: &App,
) -> impl StatefulInteractiveElement + ParentElement + IntoElement {
    let tokens = tokens(cx);
    crate::ui::text(cx)
        .id(id)
        .test_support()
        .role(Role::Menu)
        .flex()
        .flex_col()
        .min_w(min_width)
        .max_w(room.width - px(16.))
        .max_h(room.height * 0.7)
        .p(px(4.))
        .bg(tokens.bg_alt)
        .border_1()
        .border_color(tokens.border)
        .rounded(tokens.radius_md)
        .shadow(tokens.shadow_menu.boxes())
        .occlude()
        // The edge stays free, so an item that is scrolled to is seen whole.
        .child(
            div()
                .id("items")
                .flex()
                .flex_col()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .children(rows),
        )
}

impl Render for MenuView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let room = window.viewport_size();
        let at = self.at;
        let menu = card("menu", self.min_width, room, &self.scroll, self.rows(false, cx), cx)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key));
        // The bar and what looks at the size must not scroll along.
        let menu = div()
            .relative()
            .child(menu)
            .child(watch(self.seen.clone()))
            .child(Scrollbar::vertical(&self.scroll));
        let menu = placed(menu, move |size, room| {
            let over = at.x + size.width > room.width - MARGIN;
            let left = if over { (at.x - size.width).max(MARGIN) } else { at.x };
            point(left, fit(at.y, size.height, room.height))
        });

        let flyout = self.open.map(|_| {
            let parent = self.seen_parent.clone();
            let card = card("flyout", px(150.), room, &self.scroll_inner, self.rows(true, cx), cx);
            let card = div()
                .relative()
                .child(card)
                .child(watch(self.seen_flyout.clone()))
                .child(Scrollbar::vertical(&self.scroll_inner));
            placed(card, move |size, room| {
                let parent = parent.get();
                let right = parent.right() + px(4.);
                let over = right + size.width > room.width - MARGIN;
                let left = if over { (parent.left() - size.width - px(4.)).max(MARGIN) } else { right };
                point(left, fit(parent.top(), size.height, room.height))
            })
        });

        let (seen, seen_flyout, anchor) = (self.seen.clone(), self.seen_flyout.clone(), self.anchor);
        let open = self.open.is_some();
        // Presses and turns of the wheel elsewhere close the menu, and still
        // do what they do there.
        let outside = move |_, (), window: &mut Window, _: &mut App| {
            let within = move |at: Point<Pixels>| {
                seen.get().contains(&at) || (open && seen_flyout.get().contains(&at))
            };
            let within = Rc::new(within);
            let pressed = within.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                let anchored = anchor.is_some_and(|anchor| anchor.contains(&event.position));
                if phase == DispatchPhase::Capture && !anchored && !pressed(event.position) {
                    super::close_menu(window, cx);
                }
            });
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && !within(event.position) {
                    super::close_menu(window, cx);
                }
            });
        };
        div()
            .absolute()
            .inset_0()
            .child(canvas(|_, _, _| (), outside).absolute().size_0())
            .child(menu)
            .children(flyout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyboard_goes_round_and_past_what_cannot_be_picked() {
        let item = |label: &'static str| MenuItem::new(label, |_, _| ());
        let items = [
            item("off").disabled(true),
            MenuItem::hint("note"),
            item("a"),
            item("off").disabled(true),
            item("b"),
        ];
        assert_eq!(step(&items, None, true), Some(2));
        assert_eq!(step(&items, None, false), Some(4));
        assert_eq!(step(&items, Some(2), true), Some(4));
        assert_eq!(step(&items, Some(4), true), Some(2));
        assert_eq!(step(&items, Some(2), false), Some(4));
        assert_eq!(step(&items[..2], None, true), None);
    }

    #[test]
    fn a_line_above_an_item_is_an_element_too() {
        let item = |label: &'static str| MenuItem::new(label, |_, _| ());
        let items = [item("a").separated(), item("b"), item("c").separated(), item("d")];
        assert_eq!([0, 1, 2, 3].map(|at| row_of(&items, at)), [0, 1, 3, 4]);
    }
}
