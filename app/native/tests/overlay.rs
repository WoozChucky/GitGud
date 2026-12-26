//! Menus, dialogs and messages, as a user meets them.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use common::Ui;
use gitgud_native::frame::WORKSPACE;
use gitgud_native::overlay::{
    self, ConfirmDialog, FormDialog, FormField, FormValues, Menu, MenuItem, PromptDialog, Toast,
};
use gitgud_native::ui::{Button, SelectOption};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    actions, div, point, prelude::*, px, App, Bounds, Context, FocusHandle, Focusable, KeyBinding, Pixels,
    Render, Role, ScrollDelta, SharedString, Task, TestAppContext, Window,
};

actions!(test, [Shortcut]);

/// Two buttons, and a shortcut of the whole program.
struct Page {
    focus: FocusHandle,
    pressed: Vec<&'static str>,
    /// Shows a third button, which goes when it is pressed.
    once: bool,
}

impl Focusable for Page {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page {
    fn button(label: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(label, label).on_click(cx.listener(move |this, _, _, _| this.pressed.push(label)))
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Shortcut, _, _| this.pressed.push("shortcut")))
            .flex()
            .items_start()
            .gap(px(20.))
            .child(Self::button("First", cx))
            .child(Self::button("Second", cx))
            .when(self.once, |this| {
                let once = Button::new("Once", "Once");
                this.child(once.on_click(cx.listener(|this, _, _, cx| {
                    this.once = false;
                    cx.notify();
                })))
            })
    }
}

type Log = Rc<RefCell<Vec<String>>>;

fn open(cx: &mut TestAppContext) -> (Ui<'_>, gpui_kit::Entity<Page>) {
    let opened = Ui::open(cx, |_, cx| Page { focus: cx.focus_handle(), pressed: Vec::new(), once: false });
    opened.0.cx.update(|cx| cx.bind_keys([KeyBinding::new("ctrl-j", Shortcut, Some(WORKSPACE))]));
    opened
}

fn answer<T: Default + 'static>(
    ui: &mut Ui,
    ask: impl FnOnce(&mut Window, &mut App) -> overlay::Answer<T>,
) -> Rc<Cell<Option<T>>> {
    let result = Rc::new(Cell::new(None));
    let (answered, answer) = (result.clone(), ui.with(ask));
    ui.cx.foreground_executor().spawn(async move { answered.set(Some(answer.await)) }).detach();
    result
}

/// Items that write down their names.
fn item(label: &'static str, log: &Log) -> MenuItem {
    let log = log.clone();
    MenuItem::new(label, move |_, _| log.borrow_mut().push(label.into()))
}

fn a_menu(log: &Log) -> Vec<MenuItem> {
    vec![
        MenuItem::hint("A note"),
        item("One", log),
        item("Never", log).disabled(true),
        MenuItem::more("More", vec![item("Off", log).disabled(true), item("In", log), item("Side", log)])
            .separated(),
        item("Last", log).danger(),
    ]
}

fn show_menu(ui: &mut Ui, log: &Log) {
    let items = a_menu(log);
    ui.with(|window, cx| overlay::open_menu(Menu::new(point(px(300.), px(200.)), items), window, cx));
}

/// The item the keyboard is on is known only by its colour, so this picks it.
fn picked(ui: &mut Ui, log: &Log, keys: &[&str]) -> Vec<String> {
    log.borrow_mut().clear();
    show_menu(ui, log);
    for key in keys {
        ui.press(key);
    }
    log.borrow().clone()
}

#[gpui_kit::test]
fn a_menu_is_used_with_the_keyboard(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let log = Log::default();
    assert_eq!(picked(&mut ui, &log, &["down", "enter"]), ["One"]);
    assert!(!ui.is_open(), "picking closes the menu");
    assert_eq!(picked(&mut ui, &log, &["up", "enter"]), ["Last"]);
    assert_eq!(picked(&mut ui, &log, &["down", "up", "enter"]), ["Last"], "the first follows the last");
    assert_eq!(picked(&mut ui, &log, &["down", "down", "right", "enter"]), ["In"], "past what is disabled");
    assert_eq!(picked(&mut ui, &log, &["down", "down", "enter", "down", "enter"]), ["Side"]);
    assert_eq!(picked(&mut ui, &log, &["down", "down", "right", "left", "up", "enter"]), ["One"]);
    assert_eq!(picked(&mut ui, &log, &["enter"]), [""; 0], "nothing is marked at first");
    assert!(ui.is_open());
    // Escape closes all of it, also from the second menu.
    assert_eq!(picked(&mut ui, &log, &["down", "down", "right", "escape"]), [""; 0]);
    assert!(!ui.is_open());
}

#[gpui_kit::test]
fn a_menu_is_used_with_the_mouse(cx: &mut TestAppContext) {
    let (mut ui, page) = open(cx);
    let log = Log::default();
    show_menu(&mut ui, &log);
    ui.click("Never");
    assert!(ui.is_open() && log.borrow().is_empty(), "a disabled item does nothing");
    let more = ui.find("More").bounds();
    ui.move_to(more.center());
    let beside = ui.find("In").bounds();
    assert!(beside.left() > more.right(), "the second menu opens beside the item");
    ui.click("Side");
    assert_eq!(*log.borrow(), ["Side"]);
    assert!(!ui.is_open());

    // A press elsewhere closes it and still counts there.
    show_menu(&mut ui, &log);
    ui.click("Second");
    assert!(!ui.is_open());
    assert_eq!(page.read_with(ui.cx, |page, _| page.pressed.clone()), ["Second"]);
}

#[gpui_kit::test]
fn a_menu_stays_in_the_window(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let log = Log::default();
    let items = a_menu(&log);
    ui.with(|window, cx| overlay::open_menu(Menu::new(point(px(990.), px(690.)), items), window, cx));
    let menu = |ui: &mut Ui| {
        let menus = ui.with(|window, _| gpui_kit::test::TestQueryExt::find_all_by_role(window, Role::Menu));
        menus.iter().map(|menu| menu.bounds()).collect::<Vec<_>>()
    };
    let first = menu(&mut ui)[0];
    assert_eq!(first.right(), px(990.), "it opens to the other side");
    assert_eq!(first.bottom().floor(), px(692.));
    assert_eq!(first.size.width, px(200.));
    ui.press("down");
    ui.press("down");
    ui.press("right");
    let both = menu(&mut ui);
    let second = both.iter().find(|bounds| **bounds != first).unwrap();
    assert!(
        second.right() < first.left() + px(5.) && second.bottom().floor() <= px(692.),
        "{second:?} beside {first:?}"
    );
}

#[gpui_kit::test]
fn space_picks_only_in_the_second_menu(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let log = Log::default();
    assert_eq!(picked(&mut ui, &log, &["down", "space"]), [""; 0]);
    assert!(ui.is_open());
    assert_eq!(picked(&mut ui, &log, &["down", "down", "right", "space"]), ["In"]);
}

#[gpui_kit::test]
fn a_long_menu_scrolls_to_the_item_the_keyboard_is_on(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let items =
        |of: &str| (1..=80).map(|at| MenuItem::new(format!("{of} {at}"), |_, _| ())).collect::<Vec<_>>();
    let mut first = items("Item");
    first.push(MenuItem::more("More", items("Inner")).separated());
    ui.with(|window, cx| overlay::open_menu(Menu::new(point(px(20.), px(20.)), first), window, cx));
    let seen = |ui: &mut Ui, label: &str| {
        let item = ui.find(label).bounds();
        let menus = ui.with(|window, _| gpui_kit::test::TestQueryExt::find_all_by_role(window, Role::Menu));
        let mut menus = menus.iter().map(|menu| menu.bounds());
        menus.any(|menu| menu.contains(&item.origin) && menu.contains(&item.bottom_right()))
    };
    assert!(seen(&mut ui, "Item 1") && !seen(&mut ui, "More"));
    ui.press("up");
    assert!(seen(&mut ui, "More") && !seen(&mut ui, "Item 1"), "the last one");
    ui.press("right");
    assert!(seen(&mut ui, "Inner 1") && !seen(&mut ui, "Inner 80"));
    ui.press("up");
    assert!(seen(&mut ui, "Inner 80") && !seen(&mut ui, "Inner 1"));
    ui.press("down");
    assert!(seen(&mut ui, "Inner 1"));
    // A menu that is opened again starts at its top.
    ui.press("up");
    ui.press("left");
    ui.press("right");
    assert!(seen(&mut ui, "Inner 1"));
}

/// Every entry with its place, and the menus themselves.
fn places(ui: &mut Ui) -> Vec<(String, Bounds<Pixels>)> {
    let found = ui.with(|window, _| {
        [Role::Menu, Role::MenuItem].map(|role| window.find_all_by_role(role)).into_iter().flatten()
    });
    found.map(|element| (element.label().unwrap_or("menu").to_owned(), element.bounds())).collect()
}

#[gpui_kit::test]
fn a_menu_with_very_many_items_looks_like_any_other(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let log = Log::default();
    // The longest text is in an item, in one with an arrow, in the note, or is
    // too long for the window.
    for (note, name, more) in [
        ("A note", "A name that is longer than all of the others", "More"),
        ("A note", "A name", "More of what is longer than the others"),
        ("A note that is longer than all of the others here", "A name", "More"),
        ("A note", "A name", "More"),
        ("A note", &*"A name that has no end ".repeat(20), "More"),
    ] {
        for scale in [1., 1.25, 1.5] {
            ui.scale(scale);
            let mut look = |count: usize| {
                let name = item(name.to_owned().leak(), &log);
                let inner = vec![item("In", &log)];
                let mut items = vec![
                    MenuItem::hint(note.to_owned()),
                    name,
                    item("Off", &log).disabled(true),
                    MenuItem::more(more.to_owned(), inner).separated(),
                    item("Lost", &log).danger().separated(),
                ];
                items.extend((items.len()..count).map(|at| MenuItem::new(format!("{at}"), |_, _| ())));
                let menu = Menu::new(point(px(20.), px(20.)), items);
                ui.with(|window, cx| overlay::open_menu(menu, window, cx));
                ui.click(more);
                let mut places = places(&mut ui);
                // What is in view in any case.
                places.truncate(16);
                ui.press("escape");
                places
            };
            let (short, long) = (look(100), look(101));
            assert_eq!((short.len(), long.len()), (16, 16));
            assert_eq!(short, long, "{scale}: {note}, {name}, {more}");
        }
    }
}

#[gpui_kit::test]
fn of_very_many_items_only_those_in_view_are_made(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let log = Log::default();
    let items = |of: &'static str| {
        let log = log.clone();
        (0..10_000).map(move |at| {
            let log = log.clone();
            MenuItem::new(format!("{of} {at}"), move |_, _| log.borrow_mut().push(format!("{of} {at}")))
        })
    };
    let menu = |ui: &mut Ui| {
        let mut first: Vec<_> = items("Item").collect();
        first.push(MenuItem::more("More", items("Inner").collect()).separated());
        ui.with(|window, cx| overlay::open_menu(Menu::new(point(px(20.), px(20.)), first), window, cx));
    };
    // Whole, in one of the menus.
    let seen = |ui: &mut Ui, label: &str| {
        let places = places(ui);
        assert!(places.len() < 80, "{}", places.len());
        let Some((_, item)) = places.iter().find(|(name, _)| name == label) else { return false };
        let mut menus = places.iter().filter(|(name, _)| name == "menu");
        menus.any(|(_, menu)| menu.contains(&item.origin) && menu.contains(&item.bottom_right()))
    };
    menu(&mut ui);
    assert!(seen(&mut ui, "Item 0") && !seen(&mut ui, "Item 40"));
    ui.press("up");
    assert!(seen(&mut ui, "More") && seen(&mut ui, "Item 9999") && !seen(&mut ui, "Item 0"));
    ui.press("right");
    assert!(seen(&mut ui, "Inner 0") && seen(&mut ui, "More"));
    ui.press("up");
    assert!(seen(&mut ui, "Inner 9999") && !seen(&mut ui, "Inner 0"));
    // Screen readers are told where the keyboard is, also with that out of view.
    let turn = |ui: &mut Ui, id: &'static str, y: f32| {
        ui.with(|window, cx| window.scroll(id, ScrollDelta::Pixels(point(px(0.), px(y))), cx));
    };
    turn(&mut ui, "flyout", 28. * 5000.);
    assert!(ui.has("Inner 9999") && !seen(&mut ui, "Inner 9999") && !ui.has("Inner 9998"));
    ui.press("up");
    assert!(seen(&mut ui, "Inner 9998"));
    ui.press("down");
    ui.press("up");
    ui.press("enter");
    assert_eq!(log.take(), ["Inner 9998"]);

    // With the wheel, and then the mouse.
    menu(&mut ui);
    ui.move_to(point(px(100.), px(100.)));
    turn(&mut ui, "menu", -28. * 5000.);
    assert!(seen(&mut ui, "Item 5005") && !seen(&mut ui, "Item 0"));
    ui.click("Item 5005");
    assert_eq!(log.take(), ["Item 5005"]);
    assert!(!ui.is_open());

    // A menu of choices shows the one that counts, and goes to what is typed.
    let choices = Menu::new(point(px(20.), px(20.)), items("Item").collect()).choices().active(7000);
    ui.with(|window, cx| overlay::open_menu(choices, window, cx));
    assert!(seen(&mut ui, "Item 7000"));
    for key in ["i", "t", "e", "m", "space", "1", "2", "3"] {
        ui.press(key);
    }
    assert!(seen(&mut ui, "Item 123"));
    ui.press("enter");
    assert_eq!(log.take(), ["Item 123"]);
}

#[gpui_kit::test]
fn the_focus_returns_when_a_menu_closes(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let log = Log::default();
    ui.press("tab");
    assert_eq!(ui.focused(), ["First"]);
    show_menu(&mut ui, &log);
    assert_eq!(ui.focused(), [""; 0]);
    ui.press("tab");
    assert!(ui.is_open(), "Tab stays in the menu");
    ui.press("escape");
    assert_eq!(ui.focused(), ["First"]);
}

#[gpui_kit::test]
fn shortcuts_do_nothing_under_a_menu_or_a_dialog(cx: &mut TestAppContext) {
    let (mut ui, page) = open(cx);
    let pressed = |ui: &mut Ui| page.read_with(ui.cx, |page, _| page.pressed.len());
    ui.press("ctrl-j");
    assert_eq!(pressed(&mut ui), 1, "without anything focused");
    ui.press("tab");
    ui.press("ctrl-j");
    assert_eq!(pressed(&mut ui), 2);

    show_menu(&mut ui, &Log::default());
    ui.press("ctrl-j");
    assert_eq!(pressed(&mut ui), 2, "under a menu");
    ui.press("escape");

    let _sure = answer(&mut ui, |window, cx| ConfirmDialog::new("Sure?").ask(window, cx));
    ui.press("ctrl-j");
    ui.press("tab");
    ui.press("ctrl-j");
    // A press on its text takes the focus from its buttons, not to the page.
    let dialog = ui.find("Sure?").bounds();
    ui.click_at(dialog.origin + point(px(30.), px(25.)));
    ui.press("ctrl-j");
    assert_eq!(pressed(&mut ui), 2, "under a dialog");
    ui.press("escape");
    ui.press("ctrl-j");
    assert_eq!(pressed(&mut ui), 3, "and again after it");
}

#[gpui_kit::test]
fn shortcuts_go_on_when_what_had_the_focus_is_gone(cx: &mut TestAppContext) {
    let (mut ui, page) = open(cx);
    for how in ["keyboard", "mouse"] {
        ui.with(|_, cx| {
            page.update(cx, |page, cx| {
                page.once = true;
                cx.notify();
            })
        });
        match how {
            "keyboard" => {
                ui.tab_to("Once");
                ui.press("enter");
            }
            _ => ui.click("Once"),
        }
        assert!(!ui.has("Once"));
        ui.press("ctrl-j");
        assert_eq!(page.update(ui.cx, |page, _| std::mem::take(&mut page.pressed)), ["shortcut"], "{how}");
    }
}

/// The keyboard is in the dialog that is open and not behind it: a shortcut
/// does nothing, Tab goes to one of these, and Escape closes the dialog.
fn has_the_keyboard(ui: &mut Ui, page: &gpui_kit::Entity<Page>, controls: &[&str]) {
    ui.press("ctrl-j");
    assert_eq!(page.read_with(ui.cx, |page, _| page.pressed.clone()), [""; 0], "a shortcut ran");
    ui.press("tab");
    let focused = ui.focused();
    assert!(focused.iter().any(|name| controls.contains(&name.as_str())), "Tab went to {focused:?}");
    ui.press("escape");
    assert!(!ui.is_open(), "Escape did nothing");
}

/// A form with one field that is filled. What it is sent with never answers,
/// or says at once that it failed.
fn send_form(ui: &mut Ui, fails: bool) {
    ui.with(|window, cx| {
        let fields = vec![FormField::text("name", "Name").value("x")];
        let form = FormDialog::new("Create it", "Create", fields, move |_, _, cx| match fails {
            true => Task::ready(Err("It exists already".into())),
            false => cx.spawn(async |_| std::future::pending().await),
        });
        drop(form.ask(window, cx));
    });
}

#[gpui_kit::test]
fn a_form_that_is_sent_keeps_the_keyboard(cx: &mut TestAppContext) {
    let (mut ui, page) = open(cx);
    send_form(&mut ui, false);
    ui.tab_to("Create");
    ui.press("enter");
    assert_eq!(ui.find("Create").disabled(), Some(true));
    has_the_keyboard(&mut ui, &page, &["Name", "Cancel"]);

    send_form(&mut ui, false);
    ui.click("Create");
    assert_eq!(ui.find("Create").disabled(), Some(true));
    has_the_keyboard(&mut ui, &page, &["Name", "Cancel"]);

    send_form(&mut ui, true);
    ui.click("Create");
    assert!(ui.has("It exists already"));
    has_the_keyboard(&mut ui, &page, &["Name", "Cancel"]);
}

#[gpui_kit::test]
fn closing_a_message_leaves_the_keyboard_in_the_dialog(cx: &mut TestAppContext) {
    let (mut ui, page) = open(cx);
    let _sure = answer(&mut ui, |window, cx| ConfirmDialog::new("Sure?").ask(window, cx));
    ui.with(|_, cx| overlay::show_toast(Toast::new("Hello"), cx));
    ui.click("Close");
    assert!(!ui.has("Hello"));
    has_the_keyboard(&mut ui, &page, &["OK", "Cancel"]);

    // With a menu above the dialog it stays in the menu.
    let _sure = answer(&mut ui, |window, cx| ConfirmDialog::new("Sure?").ask(window, cx));
    show_menu(&mut ui, &Log::default());
    ui.with(|window, cx| {
        let gone = cx.focus_handle();
        gone.focus(window, cx);
    });
    ui.press("escape");
    assert!(!ui.has("One") && ui.has("Sure?"), "Escape closes the menu");
    has_the_keyboard(&mut ui, &page, &["OK", "Cancel"]);
}

#[gpui_kit::test]
fn a_form_without_fields_has_the_keyboard(cx: &mut TestAppContext) {
    let (mut ui, page) = open(cx);
    let form = || FormDialog::new("Nothing to fill", "Do it", Vec::new(), |_, _, _| Task::ready(Ok(())));
    let done = answer(&mut ui, |window, cx| form().ask(window, cx));
    assert_eq!(ui.focused(), ["Cancel"], "the first control, as on the web page");
    ui.press("tab");
    ui.press("enter");
    assert_eq!(done.get(), Some(true));
    let _done = answer(&mut ui, |window, cx| form().link("Help", |_, _, _| ()).ask(window, cx));
    assert_eq!(ui.focused(), ["Help"]);
    has_the_keyboard(&mut ui, &page, &["Cancel"]);
}

#[gpui_kit::test]
fn shortcuts_do_not_depend_on_the_focus_alone(cx: &mut TestAppContext) {
    let (mut ui, page) = open(cx);
    let _sure = answer(&mut ui, |window, cx| ConfirmDialog::new("Sure?").ask(window, cx));
    // Something late takes the focus back to the page.
    ui.with(|window, cx| page.read(cx).focus.clone().focus(window, cx));
    ui.press("ctrl-j");
    assert_eq!(page.read_with(ui.cx, |page, _| page.pressed.len()), 0);
}

#[gpui_kit::test]
fn a_question_is_answered(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let ask = |ui: &mut Ui| {
        answer(ui, |window, cx| ConfirmDialog::new("Delete?").message("Gone.").danger().ask(window, cx))
    };
    let sure = ask(&mut ui);
    assert_eq!(ui.focused(), ["OK"]);
    ui.press("enter");
    assert_eq!((sure.get(), ui.is_open()), (Some(true), false));

    let sure = ask(&mut ui);
    ui.click("Cancel");
    assert_eq!((sure.get(), ui.is_open()), (Some(false), false));

    let sure = ask(&mut ui);
    ui.press("escape");
    assert_eq!((sure.get(), ui.is_open()), (Some(false), false));

    let sure = ask(&mut ui);
    let card = ui.find("Delete?").bounds();
    ui.click_at(card.center());
    assert!(ui.is_open(), "a press on the dialog is not one beside it");
    ui.click_at(point(px(5.), px(600.)));
    assert_eq!((sure.get(), ui.is_open()), (Some(false), false));
}

/// As in Chromium, where a script that moves the focus shows it, unless the
/// user has moved it with the mouse before.
#[gpui_kit::test]
fn a_dialog_shows_where_the_keyboard_is(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let shows = |ui: &mut Ui| {
        let sure = answer(ui, |window, cx| ConfirmDialog::new("Sure?").ask(window, cx));
        assert_eq!(ui.focused(), ["OK"]);
        let is_ringed = |window: &mut Window, cx: &mut App| {
            window.focused(cx).is_some_and(|focus| gitgud_native::ui::is_ringed(&focus, window, cx))
        };
        let before = ui.with(is_ringed);
        let title = ui.find("Sure?").bounds().origin + point(px(30.), px(10.));
        ui.click_at(title);
        assert!(!ui.with(is_ringed), "after a press");
        ui.press("escape");
        assert_eq!(sure.get(), Some(false));
        before
    };
    ui.click_at(point(px(600.), px(500.)));
    assert!(shows(&mut ui), "after a press on nothing");
    ui.press("tab");
    ui.click("Second");
    assert!(!shows(&mut ui), "after a press on a button");
    ui.click("First");
    ui.press("ctrl-tab");
    assert!(!shows(&mut ui), "after a shortcut");
    ui.press("shift");
    assert!(shows(&mut ui), "after a key");
    ui.press("tab");
    ui.click_at(point(px(600.), px(500.)));
    assert!(shows(&mut ui), "after Tab");
}

#[gpui_kit::test]
fn a_dialog_keeps_the_focus_and_gives_it_back(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    ui.press("tab");
    ui.press("tab");
    assert_eq!(ui.focused(), ["Second"]);
    let _sure = answer(&mut ui, |window, cx| ConfirmDialog::new("Sure?").ask(window, cx));
    let mut seen = vec![ui.focused()];
    for key in ["tab", "tab", "tab", "shift-tab"] {
        ui.press(key);
        seen.push(ui.focused());
    }
    assert_eq!(seen, [["OK"], ["Cancel"], ["OK"], ["Cancel"], ["OK"]]);
    ui.press("escape");
    assert_eq!(ui.focused(), ["Second"]);
}

#[gpui_kit::test]
fn escape_closes_one_thing_at_a_time(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let first = answer(&mut ui, |window, cx| ConfirmDialog::new("Under").ask(window, cx));
    let second = answer(&mut ui, |window, cx| ConfirmDialog::new("Above").ask(window, cx));
    show_menu(&mut ui, &Log::default());
    ui.press("escape");
    assert!(!ui.has("One") && ui.has("Above"), "first the menu");
    ui.press("escape");
    assert!(!ui.has("Above") && ui.has("Under"), "then the dialog above");
    assert_eq!((first.get(), second.get()), (None, Some(false)));
    assert_eq!(ui.focused(), ["OK"], "and the one below goes on");
    ui.press("escape");
    assert_eq!(first.get(), Some(false));
}

#[gpui_kit::test]
fn a_dialog_that_closes_below_another_leaves_the_focus_right(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    ui.press("tab");
    let view = |ui: &mut Ui, label: &'static str| {
        ui.with(|window, cx| {
            let focus = cx.focus_handle();
            let view = cx.new(|_| Plain(focus.clone(), label));
            overlay::open_modal(overlay::Modal::new(label, view, focus), window, cx)
        })
    };
    let below = view(&mut ui, "Below");
    let _above = view(&mut ui, "Above");
    ui.with(|window, cx| overlay::close_modal(below, window, cx));
    assert!(ui.has("Above") && !ui.has("Below"));
    ui.press("escape");
    assert_eq!(ui.focused(), ["First"], "the dialog it came from is gone, the page is not");
}

struct Plain(FocusHandle, &'static str);

impl Render for Plain {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Button::new("inside", format!("In {}", self.1)).track_focus(&self.0)
    }
}

#[gpui_kit::test]
fn a_line_of_text_is_asked_for(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let ask = |ui: &mut Ui| answer(ui, |window, cx| PromptDialog::new("Name").value("old").ask(window, cx));
    let name = ask(&mut ui);
    ui.write("new");
    ui.press("enter");
    assert_eq!(name.take(), Some(Some("new".into())), "what was there is selected");

    let name = ask(&mut ui);
    ui.press("backspace");
    ui.click("OK");
    assert_eq!(name.take(), Some(Some("".into())), "nothing is an answer");

    let name = ask(&mut ui);
    ui.press("escape");
    assert_eq!(name.take(), Some(None));
}

fn a_form(
    sent: &Rc<RefCell<Vec<FormValues>>>,
    result: Rc<dyn Fn() -> Task<Result<(), String>>>,
) -> FormDialog {
    let sent = sent.clone();
    let fields = vec![
        FormField::text("name", "Name").required().transform(|text| text.replace(' ', "-")),
        FormField::password("token", "Token"),
        FormField::checkbox("push", "Push it", true),
        FormField::select(
            "kind",
            "Kind",
            vec![SelectOption::new("a", "Kind A"), SelectOption::new("b", "Kind B")],
        )
        .value("b"),
        FormField::multiline("text", "Text"),
    ];
    FormDialog::new("New branch", "Create", fields, move |values, _, _| {
        sent.borrow_mut().push(values);
        result()
    })
}

#[gpui_kit::test]
fn a_form_is_filled_and_sent(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let sent = Rc::default();
    let form = a_form(&sent, Rc::new(|| Task::ready(Ok(()))));
    let done = answer(&mut ui, |window, cx| form.ask(window, cx));
    assert_eq!(ui.find("Create").disabled(), Some(true), "the name is missing");
    ui.press("enter");
    assert!(sent.borrow().is_empty() && ui.is_open());

    ui.write("my branch");
    ui.press("tab");
    ui.write("secret");
    ui.press("tab");
    ui.press("space");
    ui.press("tab");
    ui.press("up");
    ui.press("tab");
    ui.write("one");
    ui.press("enter");
    ui.write("two");
    assert!(sent.borrow().is_empty(), "Enter is a new line there");
    ui.press("tab");
    assert_eq!(ui.focused(), ["Cancel"], "Tab leaves the text");
    ui.press("tab");
    ui.press("enter");

    let values = sent.borrow()[0].clone();
    assert_eq!(values.text("name"), "my-branch");
    assert_eq!(values.text("token"), "secret");
    assert_eq!(values.text("kind"), "a");
    assert_eq!(values.text("text"), "one\ntwo");
    assert!(!values.is_checked("push"));
    assert_eq!((done.get(), ui.is_open()), (Some(true), false));
}

/// The frames of the fields, from above.
fn frames(ui: &mut Ui) -> Vec<gpui_kit::Size<gpui_kit::Pixels>> {
    let elements = ui.elements();
    let mut frames: Vec<_> =
        elements.iter().filter(|element| element.path().last() == Some(&"field".into())).collect();
    frames.sort_by(|a, b| f32::from(a.bounds().top()).total_cmp(&b.bounds().top().into()));
    frames.iter().map(|frame| frame.bounds().size).collect()
}

#[gpui_kit::test]
fn the_fields_of_a_dialog_are_as_high_as_on_the_web_page(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let kinds = |long: &'static str| vec![SelectOption::new("a", "A"), SelectOption::new("b", long)];
    let fields = vec![
        FormField::text("folder", "Folder").browse(|_, _| Task::ready(Ok(None))),
        FormField::password("token", "Token"),
        FormField::multiline("text", "Text"),
        FormField::select("short", "Short", kinds("Squash")),
        FormField::select("long", "Long", kinds("Create a merge commit")),
        FormField::select("endless", "Endless", kinds(LONG)),
    ];
    let form = FormDialog::new("Sizes", "Go", fields, |_, _, _| Task::ready(Ok(())));
    let _done = answer(&mut ui, |window, cx| form.ask(window, cx));
    let heights: Vec<f32> = frames(&mut ui).iter().map(|size| size.height.into()).collect();
    assert_eq!(heights[..2], [28., 28.]);
    assert!((129. ..=130.).contains(&heights[2]), "{heights:?}");
    assert_eq!(ui.find("Browse…").bounds().size.height, px(28.));
    let selects = ["Short", "Long", "Endless"].map(|label| ui.find(label).bounds().size);
    assert_eq!(selects.map(|size| size.height), [px(35.); 3]);
    let row = px(378.);
    let [short, long, endless] = selects.map(|size| size.width);
    assert!(short < long && long < row, "as wide as the longest option: {short} {long}");
    assert_eq!(endless, row, "but not wider than the dialog");
    ui.press("escape");

    let _name = answer(&mut ui, |window, cx| PromptDialog::new("Name").ask(window, cx));
    assert_eq!(frames(&mut ui)[0].height, px(28.));
}

const LONG: &str = "An option whose text is so long that it does not fit into the dialog it is in, \
    whatever the letters of it look like and however wide each of them is";

#[gpui_kit::test]
fn a_form_stays_open_with_what_went_wrong(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let sent = Rc::default();
    let form = a_form(&sent, Rc::new(|| Task::ready(Err("It exists already".into()))));
    let done = answer(&mut ui, |window, cx| form.ask(window, cx));
    ui.write("x");
    ui.press("enter");
    assert_eq!(ui.find("It exists already").role(), Some(Role::Alert));
    assert_eq!((done.get(), sent.borrow().len()), (None, 1));
    // Enter on Cancel is a no, not another try. A press beside it is nothing.
    ui.click_at(point(px(5.), px(600.)));
    assert!(ui.is_open());
    ui.tab_to("Cancel");
    ui.press("enter");
    assert_eq!((done.get(), sent.borrow().len(), ui.is_open()), (Some(false), 1, false));
}

#[gpui_kit::test]
fn a_form_is_sent_once_while_it_waits(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let sent = Rc::default();
    let form = a_form(&sent, Rc::new(|| Task::ready(Ok(()))));
    let (sender, receiver) = futures::channel::oneshot::channel::<()>();
    let waiting = Rc::new(Cell::new(Some(receiver)));
    let slow = FormDialog::new("Slow", "Go", vec![FormField::text("a", "A").value("x")], {
        let sent = sent.clone();
        move |values, _, cx: &mut App| {
            sent.borrow_mut().push(values);
            let receiver = waiting.take().unwrap();
            cx.spawn(async move |_| receiver.await.map_err(|_| "gone".to_owned()))
        }
    });
    drop(form);
    let done = answer(&mut ui, |window, cx| slow.ask(window, cx));
    ui.press("enter");
    ui.press("enter");
    assert_eq!((sent.borrow().len(), done.get()), (1, None));
    assert_eq!(ui.find("Go").disabled(), Some(true));
    sender.send(()).unwrap();
    ui.wait(0);
    assert_eq!((done.get(), ui.is_open()), (Some(true), false));
}

#[gpui_kit::test]
fn a_message_goes_by_itself(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let show = |ui: &mut Ui, toast: Toast| ui.with(|_, cx| overlay::show_toast(toast, cx));
    show(&mut ui, Toast::new("Copied"));
    assert_eq!(ui.find("Copied").role(), Some(Role::Status));
    assert!(!ui.is_open(), "it is in nobody's way");
    ui.wait(3400);
    // The same again starts the time anew.
    show(&mut ui, Toast::new("Copied"));
    ui.wait(3400);
    assert!(ui.has("Copied"));
    ui.wait(200);
    assert!(!ui.has("Copied"));

    show(&mut ui, Toast::error("Failed"));
    assert_eq!(ui.find("Failed").role(), Some(Role::Alert));
    ui.wait(7900);
    assert!(ui.has("Failed"));
    ui.click("Close");
    assert!(!ui.has("Failed"));
}

#[gpui_kit::test]
fn everything_has_a_role_and_a_name(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx);
    let form = a_form(&Rc::default(), Rc::new(|| Task::ready(Ok(()))));
    let _done = answer(&mut ui, |window, cx| form.ask(window, cx));
    ui.with(|_, cx| overlay::show_toast(Toast::new("Hello"), cx));
    show_menu(&mut ui, &Log::default());
    let without: Vec<SharedString> = ui
        .elements()
        .iter()
        .filter(|element| element.role() != Some(Role::Menu))
        // The frame of a text field is nothing by itself; the field in it is.
        .filter(|element| element.path().last() != Some(&"field".into()))
        .filter(|element| element.role().is_none() || element.label().is_none_or(str::is_empty))
        .map(|element| format!("{:?} {:?}", element.path(), element.role()).into())
        .collect();
    assert!(without.is_empty(), "{without:#?}");
}
