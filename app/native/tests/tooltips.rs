//! When a tooltip shows and when not.

mod common;

use common::Ui;
use gitgud_native::overlay::{self, ConfirmDialog, Menu, MenuItem};
use gitgud_native::ui::{tooltip, IconButton, IconName};
use gpui_kit::test::TestSupportExt as _;
use gpui_kit::{
    div, point, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, InputEvent as _,
    MouseMoveEvent, Pixels, Point, Render, Role, TestAppContext, Window,
};

/// A button and a row beside each other, each with a tooltip.
struct Page {
    focus: FocusHandle,
    draws: usize,
}

impl Focusable for Page {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.draws += 1;
        let row = div()
            .id("row")
            .test_support()
            .role(Role::Row)
            .aria_label("Row")
            .size(px(100.))
            .tooltip(tooltip("About the row"))
            .on_click(cx.listener(|_, _, _, cx| cx.notify()));
        let button = IconButton::new("button", IconName::Branch, "Button").on_click(|_, _, _| ());
        div().size_full().track_focus(&self.focus).flex().items_start().child(button).child(row)
    }
}

const AWAY: Point<Pixels> = point(px(600.), px(20.));
const NONE: [&str; 0] = [];

fn open(cx: &mut TestAppContext) -> (Ui<'_>, Entity<Page>) {
    Ui::open(cx, |_, cx| Page { focus: cx.focus_handle(), draws: 0 })
}

fn middle(ui: &mut Ui, label: &str) -> Point<Pixels> {
    ui.find(label).bounds().center()
}

fn moved(at: Point<Pixels>, by: f32) -> Point<Pixels> {
    point(at.x + px(by), at.y)
}

#[gpui_kit::test]
fn a_tooltip_shows_each_time_the_mouse_rests(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    for (label, text) in [("Button", "Button"), ("Row", "About the row"), ("Button", "Button")] {
        let at = middle(&mut ui, label);
        ui.move_to(at);
        ui.wait(400);
        assert_eq!(ui.tooltips(), NONE);
        ui.wait(200);
        assert_eq!(ui.tooltips(), [text]);
        ui.move_to(AWAY);
        assert_eq!(ui.tooltips(), NONE);
    }
}

#[gpui_kit::test]
fn what_is_pressed_has_none_until_the_mouse_has_left_it(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    for (label, text) in [("Button", "Button"), ("Row", "About the row")] {
        let at = middle(&mut ui, label);
        // Pressed before its tooltip shows, and after.
        for rest in [100, 600] {
            ui.move_to(at);
            ui.wait(rest);
            ui.click_at(at);
            assert_eq!(ui.tooltips(), NONE);
            for by in [0., 1., 2., -1.] {
                ui.wait(1000);
                assert_eq!(ui.tooltips(), NONE, "{label} after {rest}, moved by {by}");
                ui.move_to(moved(at, by));
            }
            ui.wait(1000);
            assert_eq!(ui.tooltips(), NONE);
            ui.move_to(AWAY);
            ui.move_to(at);
            ui.wait(600);
            assert_eq!(ui.tooltips(), [text], "it was left");
            ui.move_to(AWAY);
        }
    }
}

#[gpui_kit::test]
fn a_long_press_has_none_either(cx: &mut TestAppContext) {
    use gpui_kit::test::TestEventExt as _;
    use gpui_kit::MouseButton;
    let (mut ui, _) = open(cx);
    let at = middle(&mut ui, "Row");
    ui.move_to(at);
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
    ui.wait(3000);
    assert_eq!(ui.tooltips(), NONE);
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    ui.move_to(moved(at, 1.));
    ui.wait(1000);
    assert_eq!(ui.tooltips(), NONE);
}

#[gpui_kit::test]
fn what_is_beside_the_pressed_has_its_own(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let (button, row) = (middle(&mut ui, "Button"), middle(&mut ui, "Row"));
    ui.click_at(button);
    ui.wait(50);
    ui.move_to(row);
    ui.wait(600);
    assert_eq!(ui.tooltips(), ["About the row"]);
}

/// A question that nobody asked for with the mouse, as those of Git are.
fn ask(ui: &mut Ui) {
    ui.with(|window, cx| drop(ConfirmDialog::new("Sure?").ask(window, cx)));
}

#[gpui_kit::test]
fn nothing_shows_above_a_dialog_that_opens_by_itself(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let at = middle(&mut ui, "Row");
    ui.move_to(at);
    ui.wait(100);
    ask(&mut ui);
    assert!(ui.is_open());
    ui.wait(1000);
    assert_eq!(ui.tooltips(), NONE, "it still waited");
    ui.press("escape");
    ui.move_to(AWAY);

    ui.move_to(at);
    ui.wait(600);
    assert_eq!(ui.tooltips(), ["About the row"]);
    ask(&mut ui);
    assert_eq!(ui.tooltips(), NONE, "it was there");
}

#[gpui_kit::test]
fn nothing_shows_while_a_menu_is_open(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let at = middle(&mut ui, "Row");
    ui.with(|window, cx| {
        let items = vec![MenuItem::new("Item", |_, _| ())];
        overlay::open_menu(Menu::new(point(px(300.), px(10.)), items), window, cx);
    });
    ui.move_to(at);
    ui.wait(1000);
    assert!(ui.is_open());
    assert_eq!(ui.tooltips(), NONE, "it would lie on the menu");
    ui.press("escape");
    ui.move_to(AWAY);
    ui.move_to(at);
    ui.wait(600);
    assert_eq!(ui.tooltips(), ["About the row"]);
}

#[gpui_kit::test]
fn moving_over_what_was_pressed_draws_nothing(cx: &mut TestAppContext) {
    let (mut ui, page) = open(cx);
    let at = middle(&mut ui, "Row");
    ui.click_at(at);
    ui.wait(1000);
    let draws = |ui: &mut Ui| page.read_with(ui.cx, |page, _| page.draws);
    let before = draws(&mut ui);
    for by in 1..20 {
        let event = MouseMoveEvent { position: moved(at, by as f32), ..MouseMoveEvent::default() };
        ui.send(event.to_platform_input(), 100);
    }
    assert_eq!(draws(&mut ui), before);
}
