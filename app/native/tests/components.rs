//! Controls, as a user meets them.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::Ui;
use gitgud_native::soon;
use gitgud_native::ui::{
    Button, Checkbox, FieldEvent, FileTree, HoverCard, IconButton, IconName, PaneSize, PaneSizeEvent, Press,
    Segment, Select, SelectEvent, SelectOption, Side, SortedFiles, Splitter, TextArea, TextField, ToggleRow,
};
use gpui_kit::test::{TestInput, TestQueryExt};
use gpui_kit::{
    div, point, prelude::*, px, AnyElement, App, Bounds, Context, ElementInputHandler, Entity,
    EntityInputHandler as _, FocusHandle, Focusable, KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput,
    Render, Role, Subscription, TestAppContext, UniformListScrollHandle, Window,
};

type Draw<T> = fn(&T, &mut Window, &mut Context<Page<T>>) -> AnyElement;

/// Shows one thing and writes down what it says.
struct Page<T: 'static> {
    focus: FocusHandle,
    log: Vec<String>,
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
        Page { focus: cx.focus_handle(), log: Vec::new(), thing, draw, _events: events }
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
                    use gpui_kit::test::TestSupportExt as _;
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
