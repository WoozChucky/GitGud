//! Controls, as a user meets them.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use common::Ui;
use gitgud_native::app::{unsent, DraftKey, Moment};
use gitgud_native::soon;
use gitgud_native::ui::pictures::{self, PictureOf};
use gitgud_native::ui::{
    in_sight, Avatar, Button, Checkbox, Chip, CommentTexts, Comments, DetailCard, EmptyState, FieldEvent,
    FileTree, HoverCard, IconButton, IconName, Markdown, PaneSize, PaneSizeEvent, Press, Rows, RowsState,
    Segment, Select, SelectEvent, SelectOption, SettingText, Side, SortedFiles, Splitter, Sticky, TextArea,
    TextField,
    ToggleRow, WriteButton, WritePress, Writing,
};
use gpui_kit::test::{TestEventExt, TestInput, TestQueryExt, TestSupportExt as _, TestWindowExt};
use gpui_kit::{
    div, point, prelude::*, px, AnyElement, App, Bounds, Context, ElementInputHandler, Entity,
    EntityInputHandler as _, FocusHandle, Focusable, KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput,
    Render, Role, Subscription, Task, TestAppContext, UniformListScrollHandle, Window,
};

type Draw<T> = fn(&T, &mut Window, &mut Context<Page<T>>) -> AnyElement;

/// Shows one thing and writes down what it says.
struct Page<T: 'static> {
    focus: FocusHandle,
    log: Vec<String>,
    pictures: std::cell::Cell<usize>,
    thing: T,
    draw: Draw<T>,
    _events: Vec<Subscription>,
}

impl<T> Focusable for Page<T> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<T> Render for Page<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.pictures.set(self.pictures.get() + 1);
        div().size_full().track_focus(&self.focus).child((self.draw)(&self.thing, window, cx))
    }
}

fn open<T>(
    cx: &mut TestAppContext,
    make: impl FnOnce(&mut Window, &mut Context<Page<T>>) -> (T, Vec<Subscription>),
    draw: Draw<T>,
) -> (Ui<'_>, Entity<Page<T>>) {
    Ui::open(cx, |window, cx| {
        let (thing, events) = make(window, cx);
        Page {
            focus: cx.focus_handle(),
            log: Vec::new(),
            pictures: Default::default(),
            thing,
            draw,
            _events: events,
        }
    })
}

fn log<T>(ui: &mut Ui, page: &Entity<Page<T>>) -> Vec<String> {
    page.update(ui.cx, |page, _| std::mem::take(&mut page.log))
}

/// Rows are put together before they are drawn, and their parts have the same
/// names. Each has to have a focus of its own anyway.
#[gpui_kit::test]
fn what_is_in_a_row_is_not_what_is_in_the_others(cx: &mut TestAppContext) {
    let (mut ui, page) = open(
        cx,
        |_, _| ((), Vec::new()),
        |(), _, cx| {
            let rows = ["one", "two", "three"].map(|name| {
                let mut press = Press::new("open", name);
                press.on_click = Some(Box::new(cx.listener(move |page: &mut Page<()>, _, _, _| {
                    page.log.push(name.into());
                })));
                let pressed = press.element(0., px(0.)).child(name);
                // Made here too, but asks for its choices only when it is drawn.
                let how = Segment::new("how", [format!("{name} a"), format!("{name} b")]);
                div().id(name).child(pressed).child(how).into_any_element()
            });
            div().children(rows).into_any_element()
        },
    );
    let mut seen = Vec::new();
    for _ in 0..9 {
        ui.press("tab");
        let focused = ui.focused();
        assert_eq!(focused.len(), 1, "{focused:?}");
        seen.extend(focused);
        ui.press("enter");
    }
    assert_eq!(seen, ["one", "one a", "one b", "two", "two a", "two b", "three", "three a", "three b"]);
    assert_eq!(log(&mut ui, &page), ["one", "two", "three"]);
}

/// Every test looks for this: see `Ui::open`.
#[gpui_kit::test]
#[should_panic(expected = "Duplicate a11y node id")]
fn two_things_with_one_name_are_found(cx: &mut TestAppContext) {
    let same = || Button::new("same", "Same");
    let (mut ui, _) = open(
        cx,
        |_, _| (same, Vec::new()),
        |same, _, _| div().child(same()).child(same()).into_any_element(),
    );
    ui.press("tab");
}

#[gpui_kit::test]
fn buttons_are_pressed_with_both_and_not_while_disabled(cx: &mut TestAppContext) {
    let (mut ui, page) = open(
        cx,
        |_, _| ((), Vec::new()),
        |(), _, cx| {
            let press = |label: &'static str| {
                cx.listener(move |page: &mut Page<()>, _: &gpui_kit::ClickEvent, _, _| {
                    page.log.push(label.into())
                })
            };
            let chosen = |of: &'static str| {
                cx.listener(move |page: &mut Page<()>, at: &usize, _, _| page.log.push(format!("{of} {at}")))
            };
            let (segment, row) = (chosen("segment"), chosen("row"));
            div()
                .child(Button::new("off", "Off").disabled(true).on_click(press("off")))
                .child(Button::new("save", "Save").on_click(press("save")))
                .child(IconButton::new("fetch", IconName::Fetch, "Fetch").on_click(press("fetch")))
                .child(
                    Segment::new("how", ["Unified", "Split"])
                        .chosen(1)
                        .on_choose(move |at, window, cx| segment(&at, window, cx)),
                )
                .child(
                    ToggleRow::new("what", ["A", "B"]).on_choose(move |at, window, cx| row(&at, window, cx)),
                )
                .into_any_element()
        },
    );
    ui.click("Off");
    ui.click("Save");
    ui.click("Unified");
    ui.click("B");
    assert_eq!(log(&mut ui, &page), ["save", "segment 0", "row 1"]);
    ui.with(|window, cx| window.blur(cx));
    // Tab passes what is disabled.
    let mut order = Vec::new();
    for _ in 0..6 {
        ui.press("tab");
        order.extend(ui.focused());
    }
    order.sort();
    assert_eq!(order, ["A", "B", "Fetch", "Save", "Split", "Unified"]);
    ui.tab_to("Fetch");
    ui.press("space");
    ui.press("enter");
    assert_eq!(log(&mut ui, &page), ["fetch", "fetch"]);
    let split = ui.find("Split");
    assert_eq!((split.role(), split.checked()), (Some(Role::Button), Some(true)));
    assert_eq!(ui.find("Off").disabled(), Some(true));
}

#[gpui_kit::test]
fn one_of_several_buttons_explains_itself(cx: &mut TestAppContext) {
    let (mut ui, _page) = open(
        cx,
        |_, _| ((), Vec::new()),
        |(), _, _| {
            div()
                .child(Segment::new("how", ["Unified", "Split"]).tooltip(1, "Next to each other"))
                .into_any_element()
        },
    );
    for (label, says) in [("Unified", None), ("Split", Some("Next to each other")), ("Unified", None)] {
        let at = ui.find(label).bounds().center();
        ui.move_to(at);
        ui.wait(600);
        assert_eq!(ui.tooltips(), Vec::from_iter(says), "{label}");
    }
}

#[gpui_kit::test]
fn what_to_do_about_nothing_explains_itself(cx: &mut TestAppContext) {
    let (mut ui, _page) = open(
        cx,
        |_, _| ((), Vec::new()),
        |(), _, _| {
            let state = EmptyState::new(IconName::Pulls, "Not connected");
            let state = state.action("connect", "Connect", |_, _, _| {});
            state.tooltip("Opens the settings").into_any_element()
        },
    );
    let at = ui.find("Connect").bounds().center();
    ui.move_to(at);
    ui.wait(600);
    assert_eq!(ui.tooltips(), ["Opens the settings"]);
}

/// A page with one field, which has the focus.
fn field(
    cx: &mut TestAppContext,
    change: impl FnOnce(TextField, &mut Window, &mut Context<TextField>) -> TextField,
) -> (Ui<'_>, Entity<Page<Entity<TextField>>>) {
    let (mut ui, page) = open(
        cx,
        |window, cx| {
            let field = cx.new(|cx| {
                let field = TextField::new("Name", window, cx);
                change(field, window, cx)
            });
            let events = cx.subscribe(&field, |page: &mut Page<_>, _, event: &FieldEvent, _| {
                page.log.push(format!("{event:?}"));
            });
            (field, vec![events])
        },
        |field, _, _| div().w(px(300.)).child(field.clone()).into_any_element(),
    );
    ui.press("tab");
    (ui, page)
}

fn text(ui: &mut Ui, page: &Entity<Page<Entity<TextField>>>) -> String {
    ui.with(|_, cx| page.read(cx).thing.read(cx).text(cx).to_string())
}

#[gpui_kit::test]
fn the_window_is_drawn_right_after_keys_and_clicks(cx: &mut TestAppContext) {
    let (mut ui, page) = open(
        cx,
        |_, _| ((), Vec::new()),
        |_, _, cx| {
            let press = cx.listener(|page, _, _, _| page.log.push("pressed".into()));
            Button::new("a", "Press").on_click(press).into_any_element()
        },
    );
    ui.with(|_, cx| soon::paint_with(|| true, cx));
    let asked = |ui: &mut Ui| ui.with(|_, cx| soon::asked(cx));
    ui.click("Press");
    assert_eq!(asked(&mut ui), 2, "once when it goes down, once when it goes up");
    assert_eq!(log(&mut ui, &page), ["pressed"]);
    ui.move_to(point(px(300.), px(300.)));
    assert_eq!(asked(&mut ui), 2, "a moving mouse is no question");

    ui.press("tab");
    for key in ["space", "enter"] {
        let keystroke = Keystroke::parse(key).unwrap();
        std::thread::sleep(Duration::from_millis(30)); // keys do not come faster
        let before = asked(&mut ui);
        let down =
            KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false };
        ui.send(PlatformInput::KeyDown(down), 0);
        let down = asked(&mut ui);
        ui.send(PlatformInput::KeyUp(KeyUpEvent { keystroke }), 0);
        assert_eq!((down, asked(&mut ui)), (before + 1, before + 2), "{key} presses it when it goes up");
        assert_eq!(log(&mut ui, &page), ["pressed"]);
    }
    let before = asked(&mut ui);
    ui.send(PlatformInput::KeyUp(KeyUpEvent { keystroke: Keystroke::parse("a").unwrap() }), 0);
    assert_eq!(asked(&mut ui), before, "a letter does nothing when it goes up");
}

/// An input method sends no key that GitGud hears of.
#[gpui_kit::test]
fn what_an_input_method_writes_is_drawn_at_once(cx: &mut TestAppContext) {
    let (mut ui, page) = field(cx, |field, _, _| field);
    ui.with(|_, cx| soon::paint_with(|| true, cx));
    let state = page.read_with(ui.cx, |page, cx| page.thing.read(cx).state().clone());
    for (text, is_finished) in [("k", false), ("か", false), ("か", true)] {
        std::thread::sleep(Duration::from_millis(30));
        let before = ui.with(|_, cx| soon::asked(cx));
        ui.with(|window, cx| {
            state.update(cx, |state, cx| match is_finished {
                true => state.replace_text_in_range(None, text, window, cx),
                false => state.replace_and_mark_text_in_range(None, text, None, window, cx),
            });
        });
        assert_eq!(ui.with(|_, cx| soon::asked(cx)), before + 1, "{text}");
    }
    assert_eq!(text(&mut ui, &page), "か");
}

#[gpui_kit::test]
fn a_field_is_typed_in(cx: &mut TestAppContext) {
    let (mut ui, page) = field(cx, |field, _, _| field);
    ui.write("héllo");
    assert_eq!(text(&mut ui, &page), "héllo");
    assert_eq!(log(&mut ui, &page), ["Change"; 5]);
    ui.press("backspace");
    ui.press("ctrl-z");
    assert_eq!(text(&mut ui, &page), "héllo");
    ui.press("ctrl-shift-z");
    assert_eq!(text(&mut ui, &page), "héll");
    ui.press("ctrl-z");
    ui.press("ctrl-y");
    assert_eq!(text(&mut ui, &page), "héll");
    log(&mut ui, &page);
    ui.press("enter");
    assert_eq!(log(&mut ui, &page), ["Submit"]);
    let field = ui.with(|window, _| window.find_all_by_role(Role::TextInput).pop().unwrap());
    assert_eq!((field.label(), field.value()), (Some("Name"), Some("héll")));
}

#[gpui_kit::test]
fn the_keyboard_selects_all_of_a_field_and_the_mouse_does_not(cx: &mut TestAppContext) {
    let (mut ui, page) = field(cx, |field, window, cx| {
        field.set_text("old text", window, cx);
        field
    });
    ui.write("a");
    assert_eq!(text(&mut ui, &page), "a");
    ui.press("tab");
    ui.click_at(point(px(250.), px(12.)));
    ui.write("b");
    assert_eq!(text(&mut ui, &page), "ab", "the caret is where the mouse was");
}

#[gpui_kit::test]
fn what_is_typed_is_changed_behind_the_caret(cx: &mut TestAppContext) {
    let (mut ui, page) = field(cx, |field, _, _| field.transform(|text| text.replace(' ', "-")));
    ui.write("ab");
    ui.press("left");
    ui.write(" ");
    ui.write("x");
    assert_eq!(text(&mut ui, &page), "a-xb");
}

/// What Windows does while something is composed.
fn typing<'a>(page: &Entity<Page<Entity<TextField>>>, window: &'a mut Window, cx: &App) -> TestInput<'a> {
    let state = page.read(cx).thing.read(cx).state().clone();
    TestInput::new(ElementInputHandler::new(Bounds::default(), state), window)
}

#[gpui_kit::test]
fn nothing_is_changed_or_sent_while_something_is_composed(cx: &mut TestAppContext) {
    let (mut ui, page) = field(cx, |field, _, _| field.transform(|text| text.replace('~', "-")));
    // The dead key of a Portuguese keyboard, then the letter it belongs to.
    ui.with(|window, cx| typing(&page, window, cx).compose_text(None, "~", None, cx));
    assert_eq!(text(&mut ui, &page), "~");
    ui.press("enter");
    assert!(!log(&mut ui, &page).contains(&"Submit".to_owned()));
    ui.with(|window, cx| typing(&page, window, cx).commit_text("ã", cx));
    assert_eq!(text(&mut ui, &page), "ã");
    // The next word can begin before the field hears that the last one is there.
    ui.with(|window, cx| {
        typing(&page, window, cx).commit_text("~", cx);
        typing(&page, window, cx).compose_text(None, "n", None, cx);
    });
    assert_eq!(text(&mut ui, &page), "ã~n");
    ui.with(|window, cx| typing(&page, window, cx).commit_text("ñ", cx));
    assert_eq!(text(&mut ui, &page), "ã-ñ");
}

#[gpui_kit::test]
fn a_password_is_not_told(cx: &mut TestAppContext) {
    let (mut ui, page) = field(cx, |field, window, cx| field.masked(window, cx));
    ui.write("secret");
    assert_eq!(text(&mut ui, &page), "secret");
    let field = ui.with(|window, _| window.find_all_by_role(Role::PasswordInput).pop().unwrap());
    assert!(field.value().is_none_or(|value| !value.contains("secret")), "{:?}", field.value());
    ui.press("ctrl-a");
    ui.press("ctrl-c");
    let copied = ui.cx.read_from_clipboard().and_then(|item| item.text());
    assert!(copied.is_none_or(|text| !text.contains("secret")));
}

#[gpui_kit::test]
fn a_field_has_a_menu(cx: &mut TestAppContext) {
    let (mut ui, page) = field(cx, |field, _, _| field);
    ui.write("text");
    for key in ["menu", "shift-f10"] {
        ui.press(key);
        assert!(ui.is_open(), "{key}");
        assert_eq!(ui.find("Copy").disabled(), Some(true), "nothing is selected");
        ui.press("escape");
    }
    ui.press("menu");
    ui.click("Select all");
    ui.press("menu");
    ui.click("Cut");
    assert_eq!(text(&mut ui, &page), "");
    assert_eq!(ui.cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some("text"));
    let at = point(px(20.), px(12.));
    ui.with(|window, cx| {
        gpui_kit::test::TestEventExt::pointer_down(window, at, gpui_kit::MouseButton::Right, cx);
        gpui_kit::test::TestEventExt::pointer_up(window, at, gpui_kit::MouseButton::Right, cx);
    });
    ui.click("Paste");
    assert_eq!(text(&mut ui, &page), "text");
    ui.press("menu");
    ui.click("Undo");
    assert_eq!(text(&mut ui, &page), "");
}

#[gpui_kit::test]
fn tab_leaves_a_text_area_and_does_not_write(cx: &mut TestAppContext) {
    let (mut ui, page) = open(
        cx,
        |window, cx| {
            let area = cx.new(|cx| TextArea::new("Message", window, cx).rows(3));
            let events = cx.subscribe(&area, |page: &mut Page<_>, _, event: &FieldEvent, _| {
                page.log.push(format!("{event:?}"));
            });
            (area, vec![events])
        },
        |area, _, _| {
            let after = Button::new("after", "After");
            div().child(Button::new("before", "Before")).child(area.clone()).child(after).into_any_element()
        },
    );
    let text = |ui: &mut Ui| ui.with(|_, cx| page.read(cx).thing.read(cx).text(cx).to_string());
    ui.press("tab");
    ui.press("tab");
    ui.write("a");
    ui.press("enter");
    ui.write("b");
    log(&mut ui, &page);
    ui.press("ctrl-enter");
    assert_eq!((text(&mut ui), log(&mut ui, &page)), ("a\nb".into(), vec!["Submit".to_owned()]));
    ui.press("tab");
    assert_eq!(ui.focused(), ["After"]);
    ui.press("shift-tab");
    ui.press("shift-tab");
    assert_eq!(ui.focused(), ["Before"]);
    assert_eq!(text(&mut ui), "a\nb");
}

/// A page with the choice of a number, which writes down each that is chosen.
fn select<'a>(
    cx: &'a mut TestAppContext,
    labels: impl IntoIterator<Item = String>,
    value: &'static str,
) -> (Ui<'a>, Entity<Page<Entity<Select>>>) {
    let options = labels.into_iter().map(|label| SelectOption::new(label.to_lowercase(), label)).collect();
    open(
        cx,
        |_, cx| {
            let select = cx.new(|cx| Select::new("Number", options, value, cx));
            let events =
                cx.subscribe(&select, |page: &mut Page<Entity<Select>>, select, _: &SelectEvent, cx| {
                    page.log.push(select.read(cx).value().to_string());
                });
            (select, vec![events])
        },
        |select, _, _| div().w(px(200.)).child(select.clone()).into_any_element(),
    )
}

#[gpui_kit::test]
fn a_long_choice_opens_at_what_is_chosen(cx: &mut TestAppContext) {
    let (mut ui, _) = select(cx, (1..=200).map(|at| format!("Option {at}")), "option 150");
    ui.click("Number");
    let menu = ui.with(|window, _| window.find_all_by_role(Role::Menu).pop().unwrap()).bounds();
    let chosen = ui.find("Option 150").bounds();
    assert!(menu.contains(&chosen.origin) && menu.contains(&chosen.bottom_right()), "{chosen:?} in {menu:?}");
    ui.press("down");
    ui.press("enter");
    assert_eq!(ui.find("Number").value(), Some("Option 151"));
}

#[gpui_kit::test]
fn a_choice_opens_with_every_key_that_a_browser_has_for_it(cx: &mut TestAppContext) {
    let (mut ui, page) = select(cx, ["One", "Two"].map(str::to_owned), "one");
    ui.press("tab");
    for key in ["enter", "space", "f4", "alt-down", "alt-up"] {
        ui.press(key);
        assert!(ui.is_open(), "{key}");
        ui.press("escape");
        assert!(!ui.is_open(), "{key}");
    }
    ui.press("enter");
    ui.press("down");
    ui.press("enter");
    assert_eq!((log(&mut ui, &page), ui.is_open()), (vec!["two".to_owned()], false));
}

#[gpui_kit::test]
fn a_choice_is_found_by_its_first_letters(cx: &mut TestAppContext) {
    let labels = ["main", "Feature one", "feature two", "fix", "10", "release"].map(str::to_owned);
    let (mut ui, page) = select(cx, labels, "main");
    ui.press("tab");
    let now = |ui: &mut Ui| ui.find("Number").value().unwrap().to_owned();
    ui.press("f");
    assert_eq!(now(&mut ui), "Feature one");
    ui.press("i");
    assert_eq!(now(&mut ui), "fix", "both letters together");
    ui.wait(1100);
    ui.press("f");
    ui.press("f");
    assert_eq!(now(&mut ui), "feature two", "the same letter again goes on to the next");
    ui.wait(1100);
    for key in ["f", "e", "a", "t", "u", "r", "e", "space", "o"] {
        ui.press(key);
    }
    assert_eq!(now(&mut ui), "Feature one", "a space belongs to the text");
    assert!(!ui.is_open());
    ui.press("ctrl-r");
    ui.press("x");
    assert_eq!(now(&mut ui), "Feature one");
    log(&mut ui, &page);

    // And in the open list, where nothing is chosen until Enter.
    ui.wait(1100);
    ui.press("space");
    assert!(ui.is_open());
    ui.press("r");
    assert_eq!(log(&mut ui, &page), [""; 0]);
    ui.press("enter");
    assert_eq!(log(&mut ui, &page), ["release"]);
    ui.wait(1100);
    ui.press("space");
    ui.press("m");
    ui.wait(1100);
    ui.press("space");
    assert_eq!((log(&mut ui, &page), ui.is_open()), (vec!["main".to_owned()], false));
}

#[gpui_kit::test]
fn a_select_is_used_with_both(cx: &mut TestAppContext) {
    let (mut ui, page) = select(cx, ["One", "Two", "Three"].map(str::to_owned), "two");
    ui.press("tab");
    assert_eq!(ui.find("Number").value(), Some("Two"));
    ui.press("down");
    ui.press("down");
    ui.press("home");
    assert_eq!(log(&mut ui, &page), ["three", "one"]);
    ui.press("space");
    assert!(ui.is_open());
    ui.press("down");
    ui.press("enter");
    assert_eq!(log(&mut ui, &page), ["two"], "the menu starts at what is chosen");
    assert_eq!(ui.focused(), ["Number"]);
    ui.click("Number");
    assert!(ui.is_open());
    ui.click("Number");
    assert!(!ui.is_open(), "the same press closes it");
    ui.click("Number");
    ui.click("Three");
    assert_eq!(log(&mut ui, &page), ["three"]);
}

/// Otherwise it is still lit when it can be pressed again, wherever the mouse is.
#[gpui_kit::test]
fn a_button_hears_that_the_mouse_leaves_while_it_is_disabled(cx: &mut TestAppContext) {
    let (mut ui, page) = open(
        cx,
        |_, _| (false, Vec::new()),
        |disabled, _, _| Button::new("push", "Push").disabled(*disabled).into_any_element(),
    );
    let drawn = Rc::new(std::cell::Cell::new(0));
    let of = drawn.clone();
    let _watching = ui.cx.update(|cx| cx.observe(&page, move |_, _| of.set(of.get() + 1)));
    let at = ui.find("Push").bounds().center();
    ui.move_to(at);
    assert_eq!(drawn.take(), 1);
    ui.with(|_, cx| page.update(cx, |page, _| page.thing = true));
    ui.move_to(at + point(px(300.), px(300.)));
    assert_eq!(drawn.take(), 1);
}

#[gpui_kit::test]
fn a_box_is_ticked(cx: &mut TestAppContext) {
    let (mut ui, _) = open(
        cx,
        |_, _| (false, Vec::new()),
        |checked, _, cx| {
            let tick = Checkbox::new("tick", "Push it", *checked);
            tick.on_change(cx.listener(|page: &mut Page<bool>, checked: &bool, _, cx| {
                page.thing = *checked;
                cx.notify();
            }))
            .into_any_element()
        },
    );
    ui.click("Push it");
    assert_eq!(ui.find("Push it").checked(), Some(true));
    ui.press("tab");
    ui.press("space");
    assert_eq!(ui.find("Push it").checked(), Some(false));
}

fn pane(
    cx: &mut TestAppContext,
    side: Side,
    draw: Draw<Entity<PaneSize>>,
) -> (Ui<'_>, Entity<Page<Entity<PaneSize>>>) {
    let size = move || match side {
        Side::Top => PaneSize::new(side, None, 50., 10., 90.),
        _ => PaneSize::new(side, Some(300.), 260., 180., 480.),
    };
    open(
        cx,
        |_, cx| {
            let pane = cx.new(|_| size());
            let events = cx.subscribe(&pane, |page: &mut Page<_>, _, event: &PaneSizeEvent, _| {
                page.log.push(event.0.to_string());
            });
            (pane, vec![events])
        },
        draw,
    )
}

fn drag(ui: &mut Ui, by: (f32, f32)) {
    use gpui_kit::{test::TestEventExt, MouseButton};
    let from = ui.find("Resize").bounds().center();
    ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    let half = from + point(px(by.0 / 2.), px(by.1 / 2.));
    ui.with(|window, cx| window.pointer_move(half, Some(MouseButton::Left), cx));
    let to = from + point(px(by.0), px(by.1));
    ui.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    ui.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
}

#[gpui_kit::test]
fn a_pane_is_made_wider(cx: &mut TestAppContext) {
    let (mut ui, page) = pane(cx, Side::Left, |pane, _, cx| {
        let width = px(pane.read(cx).size());
        div()
            .flex()
            .size_full()
            .child(div().relative().flex_none().w(width).child(PaneSize::measure(pane)))
            .child(Splitter::new("grip", "Resize", pane))
            .into_any_element()
    });
    drag(&mut ui, (40., 5.));
    assert_eq!(log(&mut ui, &page), ["340"], "said once, at the end");
    drag(&mut ui, (900., 0.));
    drag(&mut ui, (0., 0.));
    assert_eq!(log(&mut ui, &page), ["480"], "not wider than it may be, and nothing without a change");
    assert_eq!(ui.find("Resize").bounds().left(), px(480.));
    ui.double_click("grip");
    assert_eq!(log(&mut ui, &page), ["260"]);
    ui.press("tab");
    assert_eq!(ui.focused(), ["Resize"]);
    for key in ["right", "shift-right", "left", "up"] {
        ui.press(key);
    }
    assert_eq!(log(&mut ui, &page), ["268", "300", "292"]);
    let grip = ui.find("Resize");
    assert_eq!((grip.role(), grip.numeric_value()), (Some(Role::Splitter), Some(292.)));
}

#[gpui_kit::test]
fn a_pane_on_the_right_grows_to_the_left(cx: &mut TestAppContext) {
    let (mut ui, page) = pane(cx, Side::Right, |pane, _, cx| {
        let width = px(pane.read(cx).size());
        div()
            .flex()
            .size_full()
            .child(div().flex_1())
            .child(Splitter::new("grip", "Resize", pane))
            .child(div().relative().flex_none().w(width).child(PaneSize::measure(pane)))
            .into_any_element()
    });
    drag(&mut ui, (-50., 0.));
    ui.press("tab");
    ui.press("left");
    assert_eq!(log(&mut ui, &page), ["350", "358"]);
}

#[gpui_kit::test]
fn a_share_is_changed_in_percent(cx: &mut TestAppContext) {
    let (mut ui, page) = pane(cx, Side::Top, |pane, _, cx| {
        let share = pane.read(cx).size();
        div()
            .flex()
            .flex_col()
            .relative()
            .size_full()
            .child(PaneSize::measure_whole(pane))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(gpui_kit::relative(share / 100.))
                    .child(PaneSize::measure(pane)),
            )
            .child(Splitter::new("grip", "Resize", pane))
            .into_any_element()
    });
    drag(&mut ui, (0., 70.));
    ui.press("tab");
    ui.press("up");
    ui.press("shift-down");
    assert_eq!(log(&mut ui, &page), ["60", "58", "66"]);
}

#[gpui_kit::test]
fn details_come_after_a_moment_and_go_at_once(cx: &mut TestAppContext) {
    let (mut ui, _) = open(
        cx,
        |_, _| ((), Vec::new()),
        |(), window, cx| {
            let row = div().id("row").w(px(200.)).h(px(28.));
            let card = HoverCard::new("row", |_, _| {
                use gpui_kit::test::TestSupportExt as _;
                let details = div().id("details").test_support().role(Role::Label).aria_label("Details");
                details.child("Who and when").into_any_element()
            });
            div().p(px(50.)).child(card.on(row, window, cx)).into_any_element()
        },
    );
    ui.move_to(point(px(100.), px(60.)));
    ui.wait(200);
    assert!(!ui.has("Details"));
    ui.wait(150);
    let details = ui.find("Details").bounds();
    assert_eq!(details.left(), px(50. + 200. + 8. + 13.), "beside the row");
    ui.move_to(point(px(600.), px(400.)));
    assert!(!ui.has("Details"));
    // The mouse only passes.
    ui.move_to(point(px(100.), px(60.)));
    ui.wait(100);
    ui.move_to(point(px(600.), px(400.)));
    ui.wait(500);
    assert!(!ui.has("Details"));
    ui.move_to(point(px(100.), px(60.)));
    ui.wait(350);
    ui.click_at(point(px(100.), px(60.)));
    assert!(!ui.has("Details"), "a press sends it away");
}

#[gpui_kit::test]
fn a_tree_makes_only_the_lines_in_view(cx: &mut TestAppContext) {
    struct Files {
        paths: Vec<String>,
        sorted: SortedFiles,
        scroll: UniformListScrollHandle,
    }
    let (mut ui, page) = open(
        cx,
        |_, _| {
            let paths: Vec<_> =
                (0..100_000).map(|at| format!("folder{:03}/file{at:06}", at / 1000)).collect();
            let sorted = SortedFiles::new(paths.iter().map(String::as_str));
            (Files { paths, sorted, scroll: UniformListScrollHandle::new() }, Vec::new())
        },
        |files, _, cx| {
            let rows = files.sorted.rows(&Default::default());
            let paths = Rc::new(files.paths.clone());
            let toggle = cx.listener(|page: &mut Page<Files>, path: &gpui_kit::SharedString, _, _| {
                page.log.push(path.to_string());
            });
            let tree =
                FileTree::new("files", Rc::new(rows), &files.scroll, toggle, move |at, depth, _, _| {
                    div()
                        .id(at)
                        .test_support()
                        .role(Role::TreeItem)
                        .aria_label(paths[at].clone())
                        .h(px(28.))
                        .pl(FileTree::indent(depth))
                        .into_any_element()
                });
            div().size_full().child(tree).into_any_element()
        },
    );
    let lines = ui.with(|window, _| window.find_all_by_role(Role::TreeItem).len());
    assert!((20..40).contains(&lines), "{lines} lines");
    ui.click("folder000");
    assert_eq!(log(&mut ui, &page), ["folder000"]);
    assert_eq!(ui.find("folder000").expanded(), Some(true));
}

/// A description in a box that scrolls.
struct Text {
    view: Entity<Markdown>,
    scroll: gpui_kit::ScrollHandle,
}

fn show_text<'a>(cx: &'a mut TestAppContext, text: &str) -> (Ui<'a>, Entity<Page<Text>>) {
    let text = text.to_owned();
    open(
        cx,
        |_, cx| {
            let view = cx.new(|cx| Markdown::new(text, gud_markdown::Breaks::Kept, cx));
            (Text { view, scroll: gpui_kit::ScrollHandle::new() }, Vec::new())
        },
        |text, _, cx| {
            let press = |name: &'static str| {
                Button::new(name, name).on_click(cx.listener(move |page: &mut Page<Text>, _, _, _| {
                    page.log.push(name.into());
                }))
            };
            let scroll = div().id("scroll").w(px(400.)).h(px(300.)).overflow_y_scroll();
            div()
                .child(press("Before"))
                .child(
                    div()
                        .relative()
                        .child(scroll.track_scroll(&text.scroll).child(text.view.clone()))
                        .child(in_sight(&text.scroll)),
                )
                .child(press("After"))
                .into_any_element()
        },
    )
}

fn labels(ui: &mut Ui, role: Role) -> Vec<String> {
    let found = ui.with(|window, _| window.find_all_by_role(role));
    found.iter().filter_map(|element| element.label().map(str::to_owned)).collect()
}

fn clipboard(ui: &mut Ui) -> Option<String> {
    ui.cx.read_from_clipboard().and_then(|item| item.text())
}

#[gpui_kit::test]
fn markdown_shows_headings_lists_tables_and_code(cx: &mut TestAppContext) {
    let written = "## Why\n\nIt was **slow** and `odd`.\n\n1. one\n2. two\n\n|a|b|\n|-|-|\n|1|2|\n\n\
                   ```rust\nlet a = 1;\nlet b = 2;\n```\n\n> quoted";
    let (mut ui, page) = show_text(cx, written);
    assert_eq!(labels(&mut ui, Role::Heading), ["Why"]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["It was slow and odd.", "quoted"]);
    assert_eq!(labels(&mut ui, Role::ListItem), ["one", "two"]);
    assert_eq!(labels(&mut ui, Role::Row), ["a b", "1 2"]);
    assert_eq!(labels(&mut ui, Role::Code), ["let a = 1;", "let b = 2;"]);
    // Nothing covers anything else, and all of it has a place.
    let tops: Vec<_> =
        ["Why", "one", "a b", "let b = 2;", "quoted"].map(|name| ui.find(name).bounds()).into();
    assert!(tops.windows(2).all(|two| two[0].bottom() <= two[1].top()), "{tops:?}");
    let height = page.read_with(ui.cx, |page, cx| page.thing.view.read(cx).height());
    assert!(height > px(200.) && height < px(400.), "{height}");
    // Another text takes its place.
    page.update(ui.cx, |page, cx| page.thing.view.update(cx, |view, cx| view.set("other", cx)));
    assert_eq!(labels(&mut ui, Role::Paragraph), ["other"]);
    assert!(!ui.has("Why"));
}

#[gpui_kit::test]
fn a_link_opens_with_mouse_and_keyboard_and_only_web_addresses(cx: &mut TestAppContext) {
    let far = "word\n\n".repeat(40);
    let written = format!(
        "[one](https://one.test/a?b=c) [no](javascript:alert(1)) [no](file:///c:/windows)\n\n{far}[two](http://two.test)"
    );
    let (mut ui, page) = show_text(cx, &written);
    assert_eq!(ui.opened(), [""; 0], "nothing opens by itself");
    assert_eq!(labels(&mut ui, Role::Link), ["one"]);
    ui.click("one");
    assert_eq!(ui.opened(), ["https://one.test/a?b=c"]);
    // Whoever drags over it wants the text.
    let link = ui.find("one").bounds();
    ui.with(|window, cx| {
        window.drag(link.origin + point(px(1.), px(8.)), link.top_right() + point(px(-1.), px(8.)), cx)
    });
    assert_eq!(ui.opened(), [""; 0]);
    // The address is told, as it is.
    ui.move_to(point(px(900.), px(600.)));
    ui.wait(1000);
    ui.move_to(link.center());
    ui.wait(1000);
    assert_eq!(ui.tooltips(), ["https://one.test/a?b=c"]);
    ui.click("Before");
    for (key, on) in
        [("tab", "one"), ("tab", "two"), ("tab", "After"), ("shift-tab", "two"), ("shift-tab", "one")]
    {
        ui.press(key);
        assert_eq!(ui.focused(), [on]);
        assert!(ui.on().visible());
        // Whoever has no mouse sees where it leads as well.
        let address = match on {
            "one" => vec!["https://one.test/a?b=c"],
            "two" => vec!["http://two.test"],
            _ => Vec::new(),
        };
        assert_eq!(ui.tooltips(), address);
    }
    ui.press("tab");
    ui.press("enter");
    assert_eq!(ui.opened(), ["http://two.test"]);
    ui.press("shift-tab");
    ui.press("shift-tab");
    assert_eq!(ui.focused(), ["Before"]);
    log(&mut ui, &page);
}

/// Nobody can hit one of thousands, but the keyboard gets to each.
#[gpui_kit::test]
fn not_every_link_of_very_many_can_be_pressed(cx: &mut TestAppContext) {
    let written: String = (0..400).map(|at| format!("[{}](https://a.test/{at}) ", at % 10)).collect();
    let (mut ui, _) = show_text(cx, &written);
    assert_eq!(labels(&mut ui, Role::Link).len(), 300);
    ui.click("After");
    ui.press("shift-tab");
    assert_eq!(ui.focused(), ["9"]);
    ui.press("enter");
    assert_eq!(ui.opened(), ["https://a.test/399"]);
}

#[gpui_kit::test]
fn an_address_cannot_look_like_another_one(cx: &mut TestAppContext) {
    let (mut ui, _) = show_text(cx, "[\u{202e}moc.knab](https://evil.test/\u{202e}gpj)");
    let name = "<U+202E>moc.knab";
    assert_eq!(labels(&mut ui, Role::Link), [name]);
    let link = ui.with(|window, _| window.find_all_by_role(Role::Link)[0].bounds());
    ui.move_to(link.center());
    ui.wait(1000);
    let told = ui.tooltips();
    assert!(told.len() == 1 && !told[0].contains('\u{202e}'), "{told:?}");
}

#[gpui_kit::test]
fn text_of_a_description_can_be_selected_and_copied(cx: &mut TestAppContext) {
    let far = "word\n\n".repeat(40);
    let written = format!(
        "## Title\n\nfirst **bold** text\n\n- a\n- b\n\n|x|y|\n|-|-|\n|1|2|\n\nsome `code` here\n\n{far}last"
    );
    let (mut ui, page) = show_text(cx, &written);
    let place = |ui: &mut Ui, name: &str| ui.find(name).bounds();
    let (from, to) = (place(&mut ui, "Title"), place(&mut ui, "1 2"));
    ui.with(|window, cx| {
        window.drag(from.origin + point(px(1.), px(8.)), to.bottom_right() - point(px(2.), px(4.)), cx)
    });
    ui.press("ctrl-c");
    assert_eq!(clipboard(&mut ui).as_deref(), Some("Title\n\nfirst bold text\n\na\nb\n\nx\ty\n1\t2"));
    // Without the room beside code.
    let (from, to) = (place(&mut ui, "some code here"), place(&mut ui, "some code here"));
    ui.with(|window, cx| {
        window.drag(from.origin + point(px(1.), px(8.)), to.bottom_right() - point(px(2.), px(4.)), cx)
    });
    ui.press("ctrl-c");
    assert_eq!(clipboard(&mut ui).as_deref(), Some("some code here"));
    // Only a part of a line.
    let line = place(&mut ui, "first bold text");
    let at = line.bottom_left() + point(px(1.), px(-8.));
    ui.with(|window, cx| window.drag(at, at + point(px(30.), px(0.)), cx));
    ui.press("ctrl-c");
    let part = clipboard(&mut ui).unwrap();
    assert!("first bold text".starts_with(&part) && part.len() > 2 && part.len() < 9, "{part}");
    // What was scrolled away in between belongs to it.
    let start = place(&mut ui, "Title").origin + point(px(1.), px(8.));
    ui.with(|window, cx| window.pointer_down(start, gpui_kit::MouseButton::Left, cx));
    ui.with(|window, cx| {
        window.pointer_move(start + point(px(9.), px(9.)), Some(gpui_kit::MouseButton::Left), cx)
    });
    page.update(ui.cx, |page, cx| {
        page.thing.scroll.scroll_to_bottom();
        cx.notify();
    });
    let end = place(&mut ui, "last");
    let end = end.bottom_left() + point(px(200.), px(-2.));
    ui.with(|window, cx| window.pointer_move(end, Some(gpui_kit::MouseButton::Left), cx));
    ui.with(|window, cx| window.pointer_up(end, gpui_kit::MouseButton::Left, cx));
    ui.press("ctrl-c");
    let all = clipboard(&mut ui).unwrap();
    assert_eq!(all.matches("word").count(), 40, "{all}");
    assert!(all.starts_with("Title") && all.ends_with("last"), "{all}");
}

/// With `--release` a window with a text of any length has to be ready for the
/// next picture of the screen.
#[gpui_kit::test]
fn a_megabyte_of_markdown_does_not_hold_up_the_window(cx: &mut TestAppContext) {
    let limit = Duration::from_millis(if cfg!(debug_assertions) { 400 } else { 16 });
    let part = "Some **text** with a [link](https://a.test) and `code`, and more of it.\n\n";
    let texts = [
        part.repeat(14_000),
        "word ".repeat(200_000),
        "x".repeat(1_000_000),
        "[a](https://a.test) ".repeat(5_000),
        format!("|a|b|\n|-|-|\n{}", "|one|[two](https://a.test)|\n".repeat(20_000)),
        format!("```\n{}\n```", "let a = 1;\n".repeat(80_000)),
        "> ".repeat(500_000),
        "- a\n".repeat(250_000),
    ];
    let (mut ui, page) = show_text(cx, "short");
    for text in texts {
        let name: String = text.chars().take(20).collect();
        let start = std::time::Instant::now();
        page.update(ui.cx, |page, cx| page.thing.view.update(cx, |view, cx| view.set(text, cx)));
        ui.cx.update(|_| ()); // the picture that still has the old text
        assert!(start.elapsed() < limit, "{name}: {:?} to begin", start.elapsed());
        assert!(ui.with(|_, _| true)); // it is read
        for by in [0., -500., -100_000_000.] {
            ui.wheel(point(px(100.), px(150.)), by);
            let start = std::time::Instant::now();
            ui.with(|window, _| window.refresh());
            // Two pictures: the one asked for and the one of the test.
            let took = start.elapsed() / 2;
            assert!(took < limit, "{name}: {took:?} for a picture after {by}");
        }
        page.update(ui.cx, |page, _| page.thing.scroll.set_offset(point(px(0.), px(0.))));
    }
    assert_eq!(ui.opened(), [""; 0]);
}

// ---- people ----

/// A PNG of one pixel.
fn pixel() -> std::sync::Arc<gpui_kit::RenderImage> {
    std::sync::Arc::new(gpui_kit::RenderImage::new([image::Frame::new(image::RgbaImage::new(1, 1))]))
}

/// Who was asked for a picture. Those of ada get one.
fn asked_pictures(cx: &mut TestAppContext) -> Rc<RefCell<Vec<PictureOf>>> {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let list = asked.clone();
    cx.update(|cx| {
        let load = move |of: PictureOf, cx: &mut App| {
            let is_there = format!("{of:?}").contains("ada");
            list.borrow_mut().push(of);
            let wait = cx.background_executor().timer(Duration::from_millis(10));
            cx.background_executor().spawn(async move {
                wait.await;
                is_there.then(pixel)
            })
        };
        pictures::start(load, cx);
    });
    asked
}

/// The settings are not even read, so authors may not be asked for.
#[gpui_kit::test]
fn pictures_of_hosts_do_not_depend_on_the_setting_for_authors(cx: &mut TestAppContext) {
    let place = common::place::Place::new(cx);
    place.model(cx);
    let asked = asked_pictures(cx);
    let (mut ui, page) = open(
        cx,
        |_, _| ((), Vec::new()),
        |(), _, _| {
            let address = |name: &str| PictureOf::Address(format!("https://host.test/{name}").into());
            div()
                .child(Avatar::new(address("ada"), "ada", 20.))
                .child(Avatar::new(address("ada"), "ada", 20.))
                .child(Avatar::new(address("bob"), "bob", 20.))
                .child(Avatar::new(PictureOf::Address("".into()), "eve", 20.))
                .child(Avatar::new(PictureOf::Mail("ada@example.com".into()), "ada", 20.))
                .into_any_element()
        },
    );
    ui.wait(100);
    page.update(ui.cx, |_, cx| cx.notify());
    ui.wait(100);
    let mut asked = asked.borrow().clone();
    asked.sort_by_key(|of| format!("{of:?}"));
    let address = |name: &str| PictureOf::Address(format!("https://host.test/{name}").into());
    assert_eq!(asked, [address("ada"), address("bob")], "each once, and nobody else");
    let pictures = ui.cx.read(pictures::get).unwrap();
    assert!(pictures.read_with(ui.cx, |pictures, _| pictures.picture(&address("ada")).is_some()));
}

/// Something else is drawn again while the picture is on its way.
#[gpui_kit::test]
fn a_picture_shows_as_soon_as_it_is_there(cx: &mut TestAppContext) {
    let asked = asked_pictures(cx);
    let (mut ui, page) = open(
        cx,
        |_, _| (Rc::new(Cell::new(0)), Vec::new()),
        |draws, _, _| {
            draws.set(draws.get() + 1);
            let of = PictureOf::Address("https://host.test/ada".into());
            div().child(Avatar::new(of, "ada", 20.)).into_any_element()
        },
    );
    for _ in 0..3 {
        page.update(ui.cx, |_, cx| cx.notify());
        ui.with(|_, _| ());
    }
    assert_eq!(asked.borrow().len(), 1);
    let draws = page.read_with(ui.cx, |page, _| page.thing.clone());
    let before = draws.get();
    ui.cx.executor().advance_clock(Duration::from_millis(20));
    ui.cx.run_until_parked();
    assert!(draws.get() > before, "nobody draws it");
}

/// No answer is no picture for now only. That there is none is for good.
#[gpui_kit::test]
fn a_picture_is_asked_for_again_after_a_failure(cx: &mut TestAppContext) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let list = asked.clone();
    cx.update(|cx| {
        let load = move |of: PictureOf, _: &mut App| {
            let name = format!("{of:?}").contains("eve");
            list.borrow_mut().push(name);
            gpui_kit::Task::ready(if name { pictures::Answer::None } else { pictures::Answer::Failed })
        };
        pictures::start(load, cx);
    });
    let (mut ui, page) = open(
        cx,
        |_, _| ((), Vec::new()),
        |(), _, _| {
            let of = |name: &str| PictureOf::Address(format!("https://host.test/{name}").into());
            let avatars = ["bob", "eve"].map(|name| Avatar::new(of(name), name, 20.));
            div().children(avatars).into_any_element()
        },
    );
    let look = |ui: &mut Ui| {
        for _ in 0..5 {
            page.update(ui.cx, |_, cx| cx.notify());
            ui.wait(1000);
        }
        std::mem::take(&mut *asked.borrow_mut())
    };
    let mut first = look(&mut ui);
    first.sort_unstable();
    assert_eq!(first, [false, true]);
    assert!(look(&mut ui).is_empty(), "nobody is asked all the time");
    ui.wait(5 * 60_000);
    assert_eq!(look(&mut ui), [false]);
}

/// Hosts are asked first, and a card that is gone is forgotten in the end.
#[gpui_kit::test]
fn a_few_pictures_are_asked_for_at_once(cx: &mut TestAppContext) {
    let asked = asked_pictures(cx);
    let pictures = cx.read(pictures::get).unwrap();
    pictures.update(cx, |pictures, cx| {
        for at in 0..200 {
            pictures.ask(PictureOf::Address(format!("https://host.test/{at}").into()), cx);
        }
    });
    assert_eq!(asked.borrow().len(), 6);
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    let asked = asked.borrow();
    assert!(asked.len() > 6 && asked.len() <= 6 + 64, "{}", asked.len());
    assert_eq!(asked[6], PictureOf::Address("https://host.test/199".into()), "the newest first");
}

// ---- comments ----

fn comment(id: u64, body: &str) -> gud_integrations::Comment {
    gud_integrations::Comment {
        id: id.to_string(),
        author: gud_integrations::UserRef { login: "ada".into(), avatar_url: None },
        body: body.into(),
        created_at: "2001-09-09T12:00:00Z".into(),
    }
}

/// Who waits for an answer.
type Answer = futures::channel::oneshot::Sender<Result<gud_integrations::Comment, String>>;

/// What was sent, and what it is still waiting for.
type Said = (String, Option<Answer>);

struct Talk {
    comments: Option<Entity<Comments>>,
    sent: Rc<RefCell<Vec<Said>>>,
}

impl Talk {
    fn answer(&self, at: usize, answer: Result<gud_integrations::Comment, String>) {
        self.sent.borrow_mut()[at].1.take().unwrap().send(answer).unwrap();
    }

    fn texts(&self) -> Vec<String> {
        self.sent.borrow().iter().map(|(text, _)| text.clone()).collect()
    }
}

fn comments(
    sent: &Rc<RefCell<Vec<Said>>>,
    about: &str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Comments> {
    let (sent, key) = (sent.clone(), DraftKey::new("C:/a", about, cx));
    let texts = CommentTexts { empty: "None".into(), placeholder: "Say it".into(), send: "Comment".into() };
    let send = move |text: String, cx: &mut App| {
        let (answer, wait) = futures::channel::oneshot::channel();
        sent.borrow_mut().push((text, Some(answer)));
        cx.background_executor().spawn(async move { wait.await.unwrap() })
    };
    cx.new(|cx| Comments::new("comments", key, texts, send, window, cx))
}

fn talk(cx: &mut TestAppContext) -> (Ui<'_>, Entity<Page<Talk>>) {
    open(
        cx,
        |window, cx| {
            let sent = Rc::default();
            let view = comments(&sent, "pull 1", window, cx);
            view.update(cx, |view, cx| view.set(Moment::now(), vec![comment(1, "first")], cx));
            (Talk { comments: Some(view), sent }, Vec::new())
        },
        |talk, _, _| div().w(px(400.)).children(talk.comments.clone()).into_any_element(),
    )
}

fn say(ui: &mut Ui, text: &str) {
    ui.click("Say it");
    ui.write(text);
    ui.press("ctrl-enter");
}

/// The answer to a question that was asked at that moment.
fn list(ui: &mut Ui, page: &Entity<Page<Talk>>, asked: Moment, comments: Vec<gud_integrations::Comment>) {
    let view = page.read_with(ui.cx, |page, _| page.thing.comments.clone().unwrap());
    view.update(ui.cx, |view, cx| view.set(asked, comments, cx));
    ui.wait(10);
}

fn written(ui: &mut Ui, about: &str) -> String {
    ui.with(|_, cx| {
        let key = DraftKey::new("C:/a", about, cx);
        unsent(cx).read(cx).text(&key).to_string()
    })
}

#[gpui_kit::test]
fn a_comment_stays_until_it_was_sent(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first"]);
    ui.click("Say it");
    ui.press("ctrl-enter");
    ui.write("  ");
    ui.press("ctrl-enter");
    assert!(page.read_with(ui.cx, |page, _| page.thing.texts().is_empty()), "nothing to say");
    ui.write("so _it_ is\n");
    ui.press("ctrl-enter");
    assert_eq!(page.read_with(ui.cx, |page, _| page.thing.texts()), ["so _it_ is"]);
    ui.write("more");
    assert_eq!(written(&mut ui, "pull 1"), "  so _it_ is\n", "not while it is on its way");
    page.read_with(ui.cx, |page, _| page.thing.answer(0, Err("The server is asleep.".into())));
    ui.wait(10);
    assert!(ui.has("The server is asleep."));
    assert_eq!(written(&mut ui, "pull 1"), "  so _it_ is\n");
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first"]);
    // Again, and with more, without touching the mouse.
    ui.write("more");
    ui.press("ctrl-enter");
    page.read_with(ui.cx, |page, _| page.thing.answer(1, Ok(comment(2, "so _it_ is\nmore"))));
    ui.wait(10);
    assert_eq!(page.read_with(ui.cx, |page, _| page.thing.texts()), ["so _it_ is", "so _it_ is\nmore"]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "so it is more"]);
    assert_eq!(written(&mut ui, "pull 1"), "");
    ui.write("next");
    assert_eq!(written(&mut ui, "pull 1"), "next", "the keyboard is still there");
}

#[gpui_kit::test]
fn a_comment_is_sent_once(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    ui.click("Say it");
    ui.write("once");
    let button = ui.find("Comment").bounds().center();
    ui.click_at(button);
    ui.click_at(button);
    ui.press("ctrl-enter");
    ui.press("enter");
    assert_eq!(page.read_with(ui.cx, |page, _| page.thing.texts()), ["once"]);
    page.read_with(ui.cx, |page, _| page.thing.answer(0, Ok(comment(2, "once"))));
    ui.wait(10);
    ui.click_at(button);
    ui.press("ctrl-enter");
    assert_eq!(page.read_with(ui.cx, |page, _| page.thing.texts()), ["once"]);
    // The list was read again with it, before or after.
    list(&mut ui, &page, Moment::now(), vec![comment(1, "first"), comment(2, "once")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "once"]);
}

/// An approval needs no text, so an empty one is sent as well.
#[gpui_kit::test]
fn what_is_on_its_way_is_not_sent_again(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    let draft =
        page.read_with(ui.cx, |page, cx| page.thing.comments.as_ref().unwrap().read(cx).draft().clone());
    let times = Rc::new(Cell::new(0));
    let (answer, wait) = futures::channel::oneshot::channel::<Result<(), String>>();
    let mut wait = Some(wait);
    let mut send = |ui: &mut Ui| {
        let (times, wait) = (times.clone(), wait.take());
        let send = move |_, cx: &mut App| {
            times.set(times.get() + 1);
            cx.background_executor().spawn(async move { wait.unwrap().await.unwrap() })
        };
        ui.with(|_, cx| draft.update(cx, |draft, cx| draft.send(send, |_, _| (), cx)))
    };
    assert_eq!((send(&mut ui), send(&mut ui)), (true, false));
    answer.send(Ok(())).unwrap();
    ui.wait(10);
    assert_eq!(times.get(), 1);
}

/// Not every server tells which comment it is.
#[gpui_kit::test]
fn what_was_sent_shows_without_a_number(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    let bare = |body: &str| gud_integrations::Comment { id: String::new(), ..comment(0, body) };
    list(&mut ui, &page, Moment::now(), vec![bare("first")]);
    for (at, text) in ["second", "third"].into_iter().enumerate() {
        say(&mut ui, text);
        page.read_with(ui.cx, |page, _| page.thing.answer(at, Ok(bare(text))));
        ui.wait(10);
    }
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "second", "third"]);
    list(&mut ui, &page, Moment::now(), ["first", "second", "third"].map(bare).into());
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "second", "third"]);
}

/// The same text can be there from before, or be sent twice.
#[gpui_kit::test]
fn what_has_no_number_is_told_apart(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    let bare = |body: &str, at: &str| gud_integrations::Comment {
        id: String::new(),
        created_at: format!("2001-09-{at}T12:00:00Z"),
        ..comment(0, body)
    };
    list(&mut ui, &page, Moment::now(), vec![bare("ok", "09")]);
    let before = Moment::now();
    say(&mut ui, "ok");
    let meanwhile = Moment::now();
    page.read_with(ui.cx, |page, _| page.thing.answer(0, Ok(bare("ok", "10"))));
    ui.wait(10);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["ok"; 2]);
    list(&mut ui, &page, before, vec![bare("ok", "09")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["ok"; 2]);
    // This one had reached the server already. It writes lines its own way.
    list(&mut ui, &page, meanwhile, vec![bare("ok", "09"), bare("ok\r\n", "10")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["ok"; 2]);
    list(&mut ui, &page, Moment::now(), vec![bare("ok", "09"), bare("ok", "10")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["ok"; 2]);
}

/// Some servers need a moment until their list has it.
#[gpui_kit::test]
fn what_was_sent_stays_until_a_list_has_it(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    say(&mut ui, "new");
    page.read_with(ui.cx, |page, _| page.thing.answer(0, Ok(comment(2, "new"))));
    ui.wait(10);
    for _ in 0..3 {
        list(&mut ui, &page, Moment::now(), vec![comment(1, "first")]);
        assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "new"]);
    }
    // Nor does the next view lose it, which has a list before it is drawn.
    ui.with(|window, cx| {
        let view = comments(&Rc::default(), "pull 1", window, cx);
        view.update(cx, |view, cx| view.set(Moment::now(), vec![comment(1, "first")], cx));
        page.update(cx, |page, _| page.thing.comments = Some(view));
    });
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "new"]);
    // After a while it is gone there: somebody has deleted it.
    ui.cx.executor().advance_clock(Duration::from_secs(61));
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "new"]);
    list(&mut ui, &page, Moment::now(), vec![comment(1, "first")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first"]);
}

#[gpui_kit::test]
fn what_was_sent_stays_until_a_later_list_is_there(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    let before = Moment::now();
    say(&mut ui, "new");
    let meanwhile = Moment::now();
    page.read_with(ui.cx, |page, _| page.thing.answer(0, Ok(comment(2, "new"))));
    ui.wait(10);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "new"]);
    list(&mut ui, &page, before, vec![comment(1, "first")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "new"], "it was asked for before");
    list(&mut ui, &page, meanwhile, vec![comment(1, "first"), comment(2, "new"), comment(3, "answer")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "new", "answer"], "once");
    // From now on the server knows best: it may be deleted there later.
    list(&mut ui, &page, Moment::now(), vec![comment(1, "first"), comment(2, "new")]);
    list(&mut ui, &page, Moment::now(), vec![comment(1, "first")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first"]);
    list(&mut ui, &page, meanwhile, vec![comment(1, "first"), comment(2, "new")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first"], "an old answer that comes late");
}

#[gpui_kit::test]
fn a_screen_reader_hears_who_wrote_a_comment_and_what_went_wrong(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    let heads = labels(&mut ui, Role::Label);
    assert!(heads.len() == 1 && heads[0].starts_with("ada · "), "{heads:?}");
    list(&mut ui, &page, Moment::now(), Vec::new());
    assert_eq!(labels(&mut ui, Role::Label), ["None"]);
    let view = page.read_with(ui.cx, |page, _| page.thing.comments.clone().unwrap());
    view.update(ui.cx, |view, cx| view.fail("The server is asleep.", cx));
    ui.wait(10);
    assert_eq!(labels(&mut ui, Role::Label), ["The server is asleep.", "None"]);
}

#[gpui_kit::test]
#[ignore = "only prints how long it takes"]
fn a_picture_of_many_comments_takes(cx: &mut TestAppContext) {
    for count in [10, 100, 500] {
        let scroll = gpui_kit::ScrollHandle::new();
        let (mut ui, page) = long_talk(count, &scroll, cx);
        for far in [0., 0.5, 1.] {
            let mut took = Vec::new();
            for step in 0..30 {
                let down = scroll.max_offset().y * far - px(step as f32 * 3.);
                scroll.set_offset(point(px(0.), -down.max(px(0.))));
                let start = std::time::Instant::now();
                ui.with(|window, _| window.refresh());
                took.push(start.elapsed().as_micros());
            }
            took.sort_unstable();
            println!("{count} comments, {far} down: half {} us, most {} us", took[15], took[29]);
        }
        drop(page);
    }
}

/// As many as are read at most would take too long.
#[gpui_kit::test]
fn only_the_comments_in_view_are_drawn(cx: &mut TestAppContext) {
    let scroll = gpui_kit::ScrollHandle::new();
    let (mut ui, page) = long_talk(500, &scroll, cx);
    let shown = |ui: &mut Ui| -> Vec<u32> {
        let texts = labels(ui, Role::Paragraph).into_iter();
        texts.filter_map(|text| text.strip_prefix("number ")?.split(' ').next()?.parse().ok()).collect()
    };
    let begin = shown(&mut ui);
    assert!(begin.starts_with(&[1, 2]) && begin.len() < 12, "{begin:?}");
    let far = |ui: &mut Ui, part: f32| {
        for _ in 0..3 {
            // The first picture there may know better how high they are.
            scroll.set_offset(point(px(0.), -scroll.max_offset().y * part));
            ui.with(|window, _| window.refresh());
        }
    };
    far(&mut ui, 0.5);
    let middle = shown(&mut ui);
    assert!(middle.len() < 12 && middle.iter().any(|id| (200..300).contains(id)), "{middle:?}");
    assert!(middle.windows(2).all(|two| two[0] + 1 == two[1]), "none is missing: {middle:?}");
    far(&mut ui, 1.);
    assert_eq!(shown(&mut ui).last(), Some(&500));
    assert!(ui.has("Say it"), "the field is below the last one");
    let field = ui.find("Say it").bounds();
    let frame = page.read_with(ui.cx, |page, _| page.thing.1.bounds());
    assert!(field.bottom() <= frame.bottom() + px(1.) && field.top() > frame.top(), "{field:?} {frame:?}");
}

/// A long name takes two lines where there is little room.
#[gpui_kit::test]
fn comments_with_long_names_do_not_cover_the_next_one(cx: &mut TestAppContext) {
    let scroll = gpui_kit::ScrollHandle::new();
    let (mut ui, page) = long_talk(6, &scroll, cx);
    let view = page.read_with(ui.cx, |page, _| page.thing.0.clone());
    let mut all: Vec<_> = (1..=6).map(|id| comment(id, &format!("number {id}"))).collect();
    all[1].author.login = "somebody with a very long name ".repeat(4);
    all[4].author.login = "somebody with a very long name ".repeat(6);
    view.update(ui.cx, |view, cx| view.set(Moment::now(), all, cx));
    ui.wait(10);
    for _ in 0..3 {
        ui.with(|window, _| window.refresh());
    }
    let tops: Vec<_> = (1..=6).map(|id| ui.find(&format!("number {id}")).bounds().top()).collect();
    let steps: Vec<_> = tops.windows(2).map(|two| f32::from(two[1] - two[0])).collect();
    assert!((steps[2] - steps[1]).abs() < 1., "the short ones are as far from each other: {steps:?}");
    assert!(steps[0] > steps[2] + 10. && steps[3] > steps[0] + 10., "{steps:?}");
}

/// Also those far away from what is in view, in both directions.
#[gpui_kit::test]
fn tab_finds_the_links_of_comments_out_of_view(cx: &mut TestAppContext) {
    let scroll = gpui_kit::ScrollHandle::new();
    let (mut ui, page) = long_talk(500, &scroll, cx);
    let view = page.read_with(ui.cx, |page, _| page.thing.0.clone());
    let link = |id: u64| comment(id, &format!("Look [to {id}](https://one.test/{id}) here"));
    let plain = |id: u64| comment(id, "Nothing to press.\n\nNothing at all.");
    let all: Vec<_> = (1..=500).map(|id| if id % 200 == 0 { link(id) } else { plain(id) }).collect();
    view.update(ui.cx, |view, cx| view.set(Moment::now(), all, cx));
    ui.wait(10);
    let is_seen = |ui: &mut Ui, name: &str| {
        for _ in 0..3 {
            ui.with(|window, _| window.refresh());
        }
        let link = ui.find(name).bounds();
        let page = scroll.bounds();
        link.top() >= page.top() && link.bottom() <= page.bottom()
    };
    ui.press("tab");
    assert!(is_seen(&mut ui, "to 200"));
    ui.press("tab");
    assert!(is_seen(&mut ui, "to 400"));
    ui.press("tab");
    assert!(is_seen(&mut ui, "Say it"));
    ui.press("shift-tab");
    assert!(is_seen(&mut ui, "to 400"));
    // The wheel takes it out of view, and the keyboard is still there.
    scroll.set_offset(point(px(0.), px(0.)));
    ui.press("shift-tab");
    assert!(is_seen(&mut ui, "to 200"));

    // From the field it is the last one, whatever is in view.
    ui.press("tab");
    ui.press("tab");
    assert!(is_seen(&mut ui, "Say it"));
    scroll.set_offset(point(px(0.), px(0.)));
    ui.wait(10);
    ui.press("shift-tab");
    assert!(is_seen(&mut ui, "to 400"));
}

/// Comments in something that scrolls, as in the sidebar.
type LongTalk = Page<(Entity<Comments>, gpui_kit::ScrollHandle)>;

fn long_talk<'a>(
    count: u64,
    scroll: &gpui_kit::ScrollHandle,
    cx: &'a mut TestAppContext,
) -> (Ui<'a>, Entity<LongTalk>) {
    let scroll = scroll.clone();
    let text =
        |id: u64| format!("number {id} with `code`\n\n- one\n- two\n\n{}", "Some more words. ".repeat(20));
    open(
        cx,
        move |window, cx| {
            let view = comments(&Rc::default(), "pull 1", window, cx);
            let all: Vec<_> = (1..=count).map(|id| comment(id, &text(id))).collect();
            view.update(cx, |view, cx| view.set(Moment::now(), all, cx));
            ((view, scroll), Vec::new())
        },
        |(view, scroll), _, _| {
            let page = div().id("page").max_w(px(400.)).h(px(600.)).overflow_y_scroll().track_scroll(scroll);
            div().child(page.child(view.clone())).child(in_sight(scroll)).into_any_element()
        },
    )
}

/// Of what has this role and is in the middle of a view that is so high.
fn in_the_middle(ui: &mut Ui, role: Role, height: f32) -> (String, gpui_kit::Pixels) {
    let all = ui.with(|window, _| window.find_all_by_role(role));
    let one = all.iter().rfind(|one| one.bounds().top() < px(height / 2.)).unwrap();
    (one.label().unwrap().to_string(), one.bounds().top())
}

/// Somebody has written much more in one above, and others were deleted.
#[gpui_kit::test]
fn a_comment_stays_where_it_is_read(cx: &mut TestAppContext) {
    let scroll = gpui_kit::ScrollHandle::new();
    let (mut ui, page) = long_talk(80, &scroll, cx);
    scroll.set_offset(point(px(0.), scroll.max_offset().y * -0.5));
    ui.wait(10);
    let all: Vec<_> =
        (1..=80).map(|id| comment(id, &format!("number {id} {}", "words ".repeat(60)))).collect();
    let view = page.read_with(ui.cx, |page, _| page.thing.0.clone());
    let set = |ui: &mut Ui, all: Vec<gud_integrations::Comment>| {
        ui.with(|_, cx| view.update(cx, |view, cx| view.set(Moment::now(), all, cx)));
        ui.wait(10);
    };
    set(&mut ui, all.clone());
    let (read, top) = in_the_middle(&mut ui, Role::Paragraph, 600.);
    let mut longer = all.clone();
    longer[2].body = "much more\n\n".repeat(50);
    longer[5].body = "short".into();
    set(&mut ui, longer);
    assert!((ui.find(&read).bounds().top() - top).abs() < px(1.), "one above is longer");
    set(&mut ui, all[4..].to_vec());
    assert!((ui.find(&read).bounds().top() - top).abs() < px(1.), "four above are gone");
}

fn set_all(ui: &mut Ui, page: &Entity<LongTalk>, all: Vec<gud_integrations::Comment>) {
    let view = page.read_with(ui.cx, |page, _| page.thing.0.clone());
    ui.with(|_, cx| view.update(cx, |view, cx| view.set(Moment::now(), all, cx)));
    ui.wait(10);
}

/// One was deleted in the middle, and the oldest fell out of the newest ones.
#[gpui_kit::test]
fn a_comment_keeps_the_keyboard_and_what_is_selected(cx: &mut TestAppContext) {
    let scroll = gpui_kit::ScrollHandle::new();
    let (mut ui, page) = long_talk(1, &scroll, cx);
    let link =
        |id| comment(id, &format!("words before [to {id}](https://a.test/{id})\n\n{}", "more ".repeat(90)));
    let but = |gone: &[u64]| (1..=60).filter(|id| !gone.contains(id)).map(link).collect::<Vec<_>>();
    set_all(&mut ui, &page, but(&[]));
    scroll.set_offset(point(px(0.), -scroll.max_offset().y));
    ui.wait(10);
    ui.click("Say it");
    for id in (55..=60).rev() {
        ui.press("shift-tab");
        assert_eq!(ui.focused(), [format!("to {id}")]);
    }
    set_all(&mut ui, &page, but(&[1, 10, 57]));
    assert_eq!(ui.focused(), ["to 55"]);
    ui.press("shift-tab");
    assert_eq!(ui.focused(), ["to 54"]);

    let line = ui.find("words before to 54").bounds();
    let from = line.origin + point(px(1.), px(8.));
    ui.with(|window, cx| window.drag(from, from + point(px(40.), px(0.)), cx));
    ui.press("ctrl-c");
    let selected = clipboard(&mut ui).unwrap();
    assert!("words before".starts_with(&selected) && selected.len() > 2, "{selected}");
    let copies = |ui: &mut Ui| {
        ui.with(|_, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("nothing".into())));
        ui.press("ctrl-c");
        clipboard(ui).unwrap()
    };
    set_all(&mut ui, &page, but(&[1, 2, 10, 30, 57]));
    assert_eq!(copies(&mut ui), selected);
    // Nobody sees it any more.
    scroll.set_offset(point(px(0.), px(0.)));
    for _ in 0..3 {
        ui.wait(10);
    }
    assert!(!labels(&mut ui, Role::Paragraph).is_empty());
    assert_eq!(copies(&mut ui), selected);
}

/// All texts share the time for one picture, which can run out exactly between
/// two of them. The window has to come to an end by itself: nothing else asks
/// for another picture here.
#[gpui_kit::test]
fn no_comment_in_view_stays_empty(cx: &mut TestAppContext) {
    let scroll = gpui_kit::ScrollHandle::new();
    let (mut ui, page) = long_talk(1, &scroll, cx);
    let links: String = (0..60).map(|at| format!("[l{at}](https://a.test/{at}) ")).collect();
    let signs = "\u{2192}\u{2588} ".repeat(200);
    let bodies = [links.clone(), signs.clone(), [links, signs].join("\n\n").repeat(4)];
    let written = |id: u64| comment(id, &bodies[if id.is_multiple_of(10) { 2 } else { id as usize % 2 }]);
    set_all(&mut ui, &page, (1..=60).map(written).collect());

    let mut empty = Vec::new();
    // The first time teaches how high all are.
    for (round, width) in [(0, 400.), (1, 400.), (2, 300.), (3, 400.)] {
        ui.resize(width, 600.);
        let steps = (scroll.max_offset().y / px(230.)) as usize;
        for step in 0..=steps {
            // Far from the one before, so that all in view are new.
            let step = if step % 2 == 0 { step / 2 } else { steps - step / 2 };
            ui.time(|window, _| {
                scroll.set_offset(point(px(0.), px(-230.) * step as f32));
                window.refresh();
            });
            ui.cx.run_until_parked();
            let drawn = page.read_with(ui.cx, |page, _| page.pictures.get());
            ui.cx.run_until_parked();
            assert_eq!(page.read_with(ui.cx, |page, _| page.pictures.get()), drawn, "it is at rest");
            let mut texts = ui.as_drawn(|window| {
                let texts = window.find_all_by_role(Role::Paragraph);
                texts.iter().map(|text| (text.bounds().top(), text.bounds().bottom())).collect::<Vec<_>>()
            });
            texts.sort_by(|one, other| one.partial_cmp(other).unwrap());
            // Between two there is only who wrote it and when.
            let mut end = px(0.);
            let mut is_empty = false;
            for (top, bottom) in texts {
                is_empty |= top < px(600.) && top - end > px(60.);
                end = end.max(bottom);
            }
            is_empty |= end < px(540.) && step < steps;
            if is_empty {
                empty.push((round, step));
            }
        }
    }
    assert!(empty.is_empty(), "{} places: {empty:?}", empty.len());
}

/// How high the lines above are is only a guess until they were in view.
#[gpui_kit::test]
fn a_line_stays_where_it_is_read(cx: &mut TestAppContext) {
    let wide = |at: usize| format!("{at} {}\n\n", ["WWW ", "iii "][at % 2].repeat(40 + at % 7 * 30));
    let (mut ui, page) = show_text(cx, &(0..3000).map(wide).collect::<String>());
    let scroll = page.read_with(ui.cx, |page, _| page.thing.scroll.clone());
    ui.wait(10);
    scroll.set_offset(point(px(0.), scroll.max_offset().y * -0.5));
    ui.wait(10);
    for _ in 0..40 {
        let (read, top) = in_the_middle(&mut ui, Role::Paragraph, 300.);
        let before = scroll.offset();
        scroll.set_offset(before + point(px(0.), px(60.)));
        ui.wait(10);
        let moved = ui.find(&read).bounds().top() - top;
        assert!((moved - px(60.)).abs() < px(1.), "{moved}: {}", &read[..8]);
    }
}

/// More than there is time for in one picture.
#[gpui_kit::test]
fn all_lines_in_view_come_in_the_end(cx: &mut TestAppContext) {
    let written: String = (0..14).map(|at| format!("line{at} {}\n\n", "`a` *b* ".repeat(150))).collect();
    let (mut ui, page) = show_text(cx, "");
    let view = page.read_with(ui.cx, |page, _| page.thing.view.clone());
    ui.with(|_, cx| view.update(cx, |view, cx| view.set(written, cx)));
    ui.wait(10);
    let scroll = page.read_with(ui.cx, |page, _| page.thing.scroll.clone());
    let mut seen = std::collections::BTreeSet::new();
    let steps = (-scroll.max_offset().y / px(-200.)).ceil() as usize;
    for step in 0..=steps {
        scroll.set_offset(point(px(0.), px(-200.) * step as f32));
        ui.wait(10);
        let view = Bounds::new(point(px(0.), px(0.)), scroll.bounds().size);
        let lines = ui.with(|window, _| window.find_all_by_role(Role::Paragraph));
        // Nothing is left out between the first and the last one.
        let mut lines: Vec<_> = lines.iter().map(|line| (line.bounds(), line.label().unwrap())).collect();
        lines.sort_by(|(one, _), (other, _)| one.top().partial_cmp(&other.top()).unwrap());
        for pair in lines.windows(2) {
            assert!(pair[1].0.top() - pair[0].0.bottom() < px(30.));
        }
        assert!(lines.last().unwrap().0.bottom() > view.bottom() - px(30.) || step == steps);
        seen.extend(lines.iter().map(|(_, text)| text[..6].trim().to_owned()));
    }
    assert_eq!(seen.len(), 14);
}

/// The server gives the newest ones only.
#[gpui_kit::test]
fn a_long_discussion_says_that_there_is_more(cx: &mut TestAppContext) {
    const MORE: &str = "The newest 2 comments are shown. There may be older ones.";
    let (mut ui, page) = talk(cx);
    assert!(!ui.has(MORE));
    let view = page.read_with(ui.cx, |page, _| page.thing.comments.clone().unwrap());
    let set = |ui: &mut Ui, asked: Moment, ids: [u64; 2]| {
        let comments = ids.map(|id| comment(id, &format!("number {id}"))).into();
        let discussion = gud_integrations::Discussion { comments, has_more: true };
        view.update(ui.cx, |view, cx| view.set(asked, discussion, cx));
        ui.wait(10);
    };
    set(&mut ui, Moment::now(), [8, 9]);
    assert!(ui.has(MORE));
    let before = Moment::now();
    say(&mut ui, "mine");
    page.read_with(ui.cx, |page, _| page.thing.answer(0, Ok(comment(10, "mine"))));
    ui.wait(10);
    set(&mut ui, before, [8, 9]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["number 8", "number 9", "mine"], "what was sent stays");
    set(&mut ui, Moment::now(), [9, 10]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["number 9", "number 10"]);
    list(&mut ui, &page, Moment::now(), vec![comment(1, "first")]);
    assert!(!ui.has(MORE), "these are all");
    // Nobody knows more when the server has given none for a long time.
    let discussion = gud_integrations::Discussion { comments: Vec::new(), has_more: true };
    view.update(ui.cx, |view, cx| view.set(Moment::now(), discussion, cx));
    ui.wait(10);
    assert!(ui.has("There may be older comments, which are not shown here."));
    assert!(!ui.has("None"), "that would say something else");
}

/// Its answer comes when another view of the same thing is there.
#[gpui_kit::test]
fn what_was_sent_shows_in_the_next_view(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    say(&mut ui, "new");
    let again = |ui: &mut Ui| {
        ui.with(|window, cx| {
            let sent = page.read(cx).thing.sent.clone();
            let view = comments(&sent, "pull 1", window, cx);
            page.update(cx, |page, cx| {
                page.thing.comments = Some(view);
                cx.notify();
            });
        })
    };
    again(&mut ui);
    let early = Moment::now();
    page.read_with(ui.cx, |page, _| page.thing.answer(0, Ok(comment(2, "new"))));
    ui.wait(10);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["new"]);
    list(&mut ui, &page, early, vec![comment(1, "first")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "new"]);
    again(&mut ui);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["new"], "also before there is a list");
    list(&mut ui, &page, Moment::now(), vec![comment(1, "first"), comment(2, "new")]);
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first", "new"]);
    again(&mut ui);
    assert!(labels(&mut ui, Role::Paragraph).is_empty(), "the next list has it");
}

#[gpui_kit::test]
fn comments_stay_when_they_cannot_be_read_again(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    let view = page.read_with(ui.cx, |page, _| page.thing.comments.clone().unwrap());
    view.update(ui.cx, |view, cx| view.fail("The server is asleep.", cx));
    ui.wait(10);
    assert!(ui.has("The server is asleep."));
    assert_eq!(labels(&mut ui, Role::Paragraph), ["first"]);
    list(&mut ui, &page, Moment::now(), vec![comment(1, "first")]);
    assert!(!ui.has("The server is asleep."));
}

#[gpui_kit::test]
fn a_comment_survives_another_tab(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    let show = |ui: &mut Ui, about: Option<&'static str>| {
        let page = page.clone();
        ui.with(|window, cx| {
            let sent = page.read(cx).thing.sent.clone();
            let view = about.map(|about| comments(&sent, about, window, cx));
            page.update(cx, |page, cx| {
                page.thing.comments = view;
                cx.notify();
            });
        });
    };
    ui.click("Say it");
    ui.write("not done");
    show(&mut ui, None);
    show(&mut ui, Some("pull 2"));
    assert_eq!(ui.find("Say it").value(), Some(""), "another one has its own");
    show(&mut ui, Some("pull 1"));
    assert_eq!(ui.find("Say it").value(), Some("not done"));
    // It arrives also when nobody looks, and cannot be sent again meanwhile.
    ui.click("Say it");
    ui.press("ctrl-enter");
    show(&mut ui, None);
    show(&mut ui, Some("pull 1"));
    ui.click("Say it");
    ui.press("ctrl-enter");
    ui.write("x");
    assert_eq!(page.read_with(ui.cx, |page, _| page.thing.texts()), ["not done"]);
    show(&mut ui, None);
    page.read_with(ui.cx, |page, _| page.thing.answer(0, Ok(comment(2, "not done"))));
    ui.wait(10);
    show(&mut ui, Some("pull 1"));
    assert_eq!(ui.find("Say it").value(), Some(""));
}

// ---- settings and others ----

#[gpui_kit::test]
fn a_setting_is_saved_when_it_changed(cx: &mut TestAppContext) {
    type Both = (Option<Entity<SettingText>>, Entity<SettingText>);
    let (mut ui, page) = open(
        cx,
        |window, cx| {
            let of = cx.weak_entity();
            let save = move |name: &'static str| {
                let page = of.clone();
                move |text: String, cx: &mut App| {
                    let answer = if text.contains('!') { Err("not today".into()) } else { Ok(()) };
                    let _ =
                        page.update(cx, |page: &mut Page<Both>, _| page.log.push(format!("{name}={text}")));
                    Task::ready(answer)
                }
            };
            let one = cx.new(|cx| SettingText::new("One", "a", save("one"), window, cx));
            let area = cx.new(|cx| SettingText::area("Area", "", save("area"), window, cx));
            ((Some(one), area), Vec::new())
        },
        |(one, area), _, _| div().children(one.clone()).child(area.clone()).into_any_element(),
    );
    ui.tab_to("One");
    ui.press("tab");
    assert_eq!(log(&mut ui, &page), [""; 0], "it is the same");
    ui.write(" x ");
    ui.press("enter");
    assert_eq!(log(&mut ui, &page), [""; 0], "Enter is part of the text");
    ui.press("shift-tab");
    assert_eq!(log(&mut ui, &page), ["area=x"]);
    ui.write(" b ");
    ui.press("enter");
    assert_eq!(log(&mut ui, &page), ["one=b"]);
    ui.press("tab");
    assert_eq!(log(&mut ui, &page), [""; 0], "once is enough");
    // Another one comes from elsewhere.
    let one = page.read_with(ui.cx, |page, _| page.thing.0.clone().unwrap());
    ui.with(|window, cx| one.update(cx, |one, cx| one.set("c", window, cx)));
    assert_eq!(ui.find("One").value(), Some("c"));
    assert_eq!(log(&mut ui, &page), [""; 0]);
    // What cannot be saved stays, with the reason, and can be undone and changed.
    ui.press("shift-tab");
    ui.press("ctrl-a");
    ui.write("No!");
    ui.press("enter");
    assert_eq!(log(&mut ui, &page), ["one=No!"]);
    assert_eq!((ui.find("One").value(), ui.has("not today")), (Some("No!"), true));
    ui.with(|window, cx| one.update(cx, |one, cx| one.set("e", window, cx)));
    assert_eq!(ui.find("One").value(), Some("No!"), "what is stored does not take its place");
    ui.press("ctrl-z"); // each letter was typed after a while
    ui.press("ctrl-z");
    ui.press("ctrl-z");
    assert_eq!(ui.find("One").value(), Some("c"));
    ui.press("ctrl-a");
    ui.write("yes");
    ui.press("tab");
    assert_eq!(log(&mut ui, &page), ["one=yes"]);
    assert!(!ui.has("not today"));
    // The page goes while something is typed.
    ui.press("shift-tab");
    ui.write("d");
    drop(one);
    page.update(ui.cx, |page, cx| {
        page.thing.0 = None;
        cx.notify();
    });
    ui.wait(10);
    assert_eq!(log(&mut ui, &page), ["one=d"]);
}

#[gpui_kit::test]
fn the_button_for_the_ai_keeps_the_keyboard(cx: &mut TestAppContext) {
    let (mut ui, page) = open(
        cx,
        |_, _| (Writing::SetUp, Vec::new()),
        |writing, _, cx| {
            let press = cx.listener(|page: &mut Page<Writing>, press: &WritePress, _, _| {
                page.log.push(format!("{press:?}"));
            });
            let on_press = move |what, window: &mut Window, cx: &mut App| press(&what, window, cx);
            WriteButton::new("ai", *writing, "With Claude", on_press, cx).into_any_element()
        },
    );
    ui.press("tab");
    let states = [
        (Writing::SetUp, "Set up AI messages", "SetUp"),
        (Writing::Ready { can_undo: false }, "Write with AI", "Write"),
        (Writing::Running, "Stop writing", "Stop"),
        (Writing::Ready { can_undo: true }, "Write with AI", "Write"),
    ];
    for (writing, label, says) in states {
        page.update(ui.cx, |page, cx| {
            page.thing = writing;
            cx.notify();
        });
        ui.with(|_, _| ());
        assert_eq!(ui.focused(), [label]);
        ui.press("enter");
        assert_eq!(log(&mut ui, &page), [says]);
    }
    ui.press("shift-tab");
    ui.press("enter");
    assert_eq!(log(&mut ui, &page), ["Undo"]);
}

#[gpui_kit::test]
fn a_card_cuts_what_is_too_long(cx: &mut TestAppContext) {
    let (mut ui, _) = open(
        cx,
        |_, _| ((), Vec::new()),
        |(), window, cx| {
            let text = "[link](https://a.test) word\n\n".repeat(200);
            let body = DetailCard::body("card".into(), &text, window, cx);
            let label = Chip::label(&"long ".repeat(500), Some("ff0000")).into_any_element();
            let card = DetailCard {
                title: "title ".repeat(300).into(),
                number: "#1".into(),
                facts: vec![("status".into(), "Open".into_any_element()), ("labels".into(), label)],
                body,
            };
            let measure = div().id("card").test_support().role(Role::Group).aria_label("Card");
            measure.w(DetailCard::WIDTH).child(card).into_any_element()
        },
    );
    let card = ui.find("Card").bounds();
    assert!(card.size.width == DetailCard::WIDTH && card.size.height < px(690.), "{card:?}");
    assert!(labels(&mut ui, Role::Link).is_empty(), "the mouse cannot reach it");
    assert!(labels(&mut ui, Role::Paragraph).len() < 30, "only what is seen is drawn");
}

fn draw_scrolled((): &(), _: &mut Window, _: &mut Context<Page<()>>) -> AnyElement {
    let head = Button::new("head", "Head").on_click(|_, _, _| ());
    let part = |height: f32| div().flex_none().w_full().h(px(height));
    let body = part(300.).child(Button::new("below", "Below"));
    let rows = [part(50.).into_any_element(), Sticky::new(head, body).top(px(30.)).into_any_element()];
    let all = div().id("all").size_full().flex().flex_col().overflow_y_scroll();
    div().size_full().pt(px(10.)).child(all.children(rows).child(part(2000.))).into_any_element()
}

#[gpui_kit::test]
fn a_head_stays_while_its_body_is_there(cx: &mut TestAppContext) {
    let (mut ui, _) = open(cx, |_, _| ((), Vec::new()), draw_scrolled);
    let top = |ui: &mut Ui| f32::from(ui.find("Head").bounds().top());
    let height = f32::from(ui.find("Head").bounds().size.height);
    assert_eq!(top(&mut ui), 60.);
    for name in ["Head", "Below"] {
        ui.press("tab");
        assert_eq!(ui.focused(), [name]);
    }
    let mut to = |by: f32| {
        ui.wheel(point(px(500.), px(400.)), -by);
        top(&mut ui)
    };
    assert_eq!(to(15.), 45.);
    assert_eq!(to(30.), 40., "below what stays above it");
    assert_eq!(to(200.), 40.);
    // 245 so far; the body ends 300 below the head.
    assert_eq!(to(100.), 60. + 300. - 345.);
    assert!(to(200.) < 0.);
    assert_eq!(height, f32::from(ui.find("Head").bounds().size.height));
}

#[gpui_kit::test]
fn a_choice_can_get_other_options_and_have_none_chosen(cx: &mut TestAppContext) {
    let (mut ui, page) = select(cx, ["One", "Two"].map(str::to_owned), "two");
    let change = |ui: &mut Ui, names: &[&'static str], value: &str| {
        let options = names.iter().map(|name| SelectOption::new(*name, *name)).collect();
        ui.with(|_, cx| {
            let select = page.read(cx).thing.clone();
            select.update(cx, |select, cx| select.set_options(options, value, cx));
        });
    };
    let now = |ui: &mut Ui| ui.find("Number").value().unwrap().to_owned();
    change(&mut ui, &["a", "b"], "c");
    assert_eq!(now(&mut ui), "a", "without a placeholder one is always chosen");
    ui.with(|_, cx| {
        page.update(cx, |page, cx| {
            let options = vec![SelectOption::new("a", "a"), SelectOption::new("b", "b")];
            page.thing = cx.new(|cx| Select::new("Number", options, "a", cx).placeholder("Choose").fill());
            cx.notify();
        });
    });
    assert_eq!(ui.find("Number").bounds().size.width, px(200.));
    change(&mut ui, &["a", "b"], "c");
    assert_eq!(now(&mut ui), "Choose");
    ui.click("Number");
    ui.press("escape");
    assert_eq!(now(&mut ui), "Choose", "it was only looked at");
    ui.press("down");
    assert_eq!(now(&mut ui), "a");
    ui.with(|_, cx| {
        let select = page.read(cx).thing.clone();
        select.update(cx, |select, cx| select.set_disabled(true, cx));
    });
    ui.click("Number");
    assert!(!ui.is_open());
    assert!(log(&mut ui, &page).is_empty(), "nobody is told of what the program does");
}

/// What can happen while a comment is sent.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Press,
    /// The server has it, and has not answered.
    Reached,
    Answered,
    Ask(usize),
    List(usize),
}

/// Every order of these steps that can be. Of the three lists the last one is
/// asked for after the answer.
fn orders(so_far: &[Step], all: &mut Vec<Vec<Step>>) {
    use Step::*;
    const STEPS: [Step; 9] = [Press, Reached, Answered, Ask(0), Ask(1), Ask(2), List(0), List(1), List(2)];
    if so_far.len() == STEPS.len() {
        return all.push(so_far.to_vec());
    }
    let has = |step| so_far.contains(&step);
    for step in STEPS.into_iter().filter(|step| !has(*step)) {
        let can_be = match step {
            Press | Ask(0) => true,
            Reached => has(Press),
            Answered => has(Reached),
            Ask(2) => has(Answered) && has(Ask(1)),
            Ask(at) => has(Ask(at - 1)),
            List(at) => has(Ask(at)),
        };
        if can_be {
            orders(&[so_far, &[step]].concat(), all);
        }
    }
}

/// However it comes: with a number or without, in the view that sent it or in
/// the next one, and from a server that needs a moment.
#[gpui_kit::test]
fn a_comment_shows_once_in_every_order(cx: &mut TestAppContext) {
    let (mut ui, page) = talk(cx);
    let mut all = Vec::new();
    orders(&[], &mut all);
    assert!(all.len() > 200, "{}", all.len());
    let mut wrong = Vec::new();
    for (number, order) in all.iter().enumerate() {
        // All orders in all four ways take minutes.
        let ways = [("2", false, false), ("2", true, true), ("", false, true), ("", true, false)];
        let (id, is_reopened, is_slow) = ways[number % ways.len()];
        let about = format!("{number} {id} {is_reopened}");
        let show = |ui: &mut Ui| {
            ui.with(|window, cx| {
                let sent = Rc::default();
                let view = comments(&sent, &about, window, cx);
                page.update(cx, |page, cx| {
                    page.thing.comments = Some(view);
                    cx.notify();
                    std::mem::replace(&mut page.thing.sent, sent)
                })
            })
        };
        show(&mut ui);
        let sent = page.read_with(ui.cx, |page, _| page.thing.sent.clone());
        let mine = gud_integrations::Comment { id: id.into(), ..comment(2, "mine") };
        let (mut server, mut asked) = (vec![comment(1, "old")], Vec::new());
        let mut has_come = false;
        for step in order {
            match *step {
                Step::Press => say(&mut ui, "mine"),
                Step::Reached if !is_slow => server.push(mine.clone()),
                Step::Reached => {}
                Step::Answered => {
                    sent.borrow_mut()[0].1.take().unwrap().send(Ok(mine.clone())).unwrap();
                    ui.cx.run_until_parked();
                    if is_reopened {
                        show(&mut ui);
                    }
                    has_come = true;
                }
                Step::Ask(_) => asked.push((Moment::now(), server.clone())),
                Step::List(at) => {
                    let (at, comments) = asked[at].clone();
                    // Not `list`, which waits.
                    let view = page.read_with(ui.cx, |page, _| page.thing.comments.clone().unwrap());
                    view.update(ui.cx, |view, cx| view.set(at, comments, cx));
                    ui.cx.run_until_parked();
                }
            }
            let shown = labels(&mut ui, Role::Paragraph).iter().filter(|text| *text == "mine").count();
            if has_come && shown != 1 {
                wrong.push(format!(
                    "{id:?} {is_reopened} {is_slow}: {shown} times after {step:?} of {order:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{} times, such as {}", wrong.len(), wrong[0]);
}

struct Listed {
    keys: Vec<u64>,
    open: Option<u64>,
    state: RowsState,
    scroll: gpui_kit::ScrollHandle,
    drawn: Rc<Cell<usize>>,
}

fn nothing(name: &'static str) -> Button {
    Button::new(name, name).on_click(|_, _, _| ())
}

/// As the list of pull requests: rows that can be pressed, and one may be open.
fn listed<'a>(count: u64, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<Page<Listed>>) {
    let make = move |_: &mut Window, _: &mut Context<Page<Listed>>| {
        let keys = (1..=count).collect();
        let (state, scroll) = (RowsState::default(), gpui_kit::ScrollHandle::new());
        (Listed { keys, open: None, state, scroll, drawn: Rc::default() }, Vec::new())
    };
    open(cx, make, |list, _, cx| {
        list.drawn.set(0);
        let (keys, open, drawn) = (list.keys.clone(), list.open, list.drawn.clone());
        let draw = move |at: usize, _: &mut Window, _: &mut App| {
            drawn.set(drawn.get() + 1);
            let key = keys[at];
            let row = Button::new(("row", key), format!("row {key}")).on_click(|_, _, _| ());
            let detail = (open == Some(key)).then(|| div().h(px(500.)).child(nothing("inside")));
            let height = px(24. + (key % 3) as f32 * 8.);
            div().w_full().child(div().h(height).child(row)).children(detail).into_any_element()
        };
        let rows = Rows::new("rows", &list.state, list.keys.clone(), px(30.), draw, cx).open(list.open);
        let page = div().id("page").w(px(300.)).h(px(400.)).overflow_y_scroll().track_scroll(&list.scroll);
        let page = page.child(div().h(px(50.))).child(rows);
        div()
            .child(nothing("Before"))
            .child(div().relative().child(page).child(in_sight(&list.scroll)))
            .child(nothing("After"))
            .into_any_element()
    })
}

#[gpui_kit::test]
fn only_rows_in_view_are_drawn_and_the_keyboard_gets_to_all(cx: &mut TestAppContext) {
    let (mut ui, page) = listed(300, cx);
    let (scroll, drawn) =
        page.read_with(ui.cx, |page, _| (page.thing.scroll.clone(), page.thing.drawn.clone()));
    assert!((10..20).contains(&drawn.get()), "{}", drawn.get());
    ui.click("Before");
    for at in 1..=300 {
        ui.press("tab");
        assert_eq!(ui.focused(), [format!("row {at}")]);
        assert!(ui.on().visible(), "row {at}");
        assert!(drawn.get() < 25, "{}", drawn.get());
    }
    ui.press("tab");
    assert_eq!(ui.focused(), ["After"]);
    scroll.set_offset(point(px(0.), px(0.)));
    ui.wait(10);
    ui.press("shift-tab");
    assert_eq!(ui.focused(), ["row 300"]);
    assert!(ui.on().visible());
    // Out of view it keeps the keyboard, and the next key goes on from there.
    scroll.set_offset(point(px(0.), px(0.)));
    ui.wait(10);
    assert_eq!(ui.focused(), ["row 300"]);
    ui.press("shift-tab");
    assert_eq!(ui.focused(), ["row 299"]);
    assert!(ui.on().visible());
}

#[gpui_kit::test]
fn a_row_stays_where_it_is_read(cx: &mut TestAppContext) {
    let (mut ui, page) = listed(200, cx);
    let scroll = page.read_with(ui.cx, |page, _| page.thing.scroll.clone());
    let change = |ui: &mut Ui, change: &dyn Fn(&mut Listed)| {
        page.update(ui.cx, |page, cx| {
            change(&mut page.thing);
            cx.notify();
        });
        ui.wait(10);
    };
    let top = |ui: &mut Ui, name: &str| ui.find(name).bounds().top();
    scroll.set_offset(point(px(0.), px(-3000.)));
    ui.wait(10);
    let (read, before) = in_the_middle(&mut ui, Role::Button, 400.);
    let is_there = |ui: &mut Ui| (top(ui, &read) - before).abs() < px(1.);
    change(&mut ui, &|list| list.keys.splice(0..0, 1000..1050).for_each(drop));
    assert!(is_there(&mut ui), "others came above");
    change(&mut ui, &|list| list.keys.retain(|key| *key < 1000 && *key > 20));
    assert!(is_there(&mut ui), "some above are gone");
    change(&mut ui, &|list| list.open = Some(30));
    assert!(is_there(&mut ui), "one above is open");
    assert!(ui.has("inside"), "also when nobody sees it");

    // At the top the new ones are seen.
    scroll.set_offset(point(px(0.), px(0.)));
    change(&mut ui, &|list| list.keys.insert(0, 2000));
    assert!(ui.find("row 2000").visible());
}
