//! The window around the views, as a user meets it, with a real core and real
//! repositories.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use common::place::{commit, git, runtime, soon, until, wait, write, Place};
use common::whole::{is_read, shows, start, start_with};
use common::Ui;
use gitgud_native::app::{self, AppModel, Page, RepoEvent};
use gitgud_native::overlay::ConfirmDialog;
use gitgud_native::settings::SettingsView;
use gitgud_native::shell::Shell;
use gitgud_native::terminal::TerminalView;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, AppContext as _, ElementId, Entity, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, Role, TestAppContext, VisualTestContext, Window,
};
use gud_app::editor::MessageInfo;
use gud_app::Event;
use gud_ipc::protocol::{
    AskPassRequest, PromptKind, Response, SeqEditorRequest, DOMAIN_ASK_PASS, DOMAIN_EDITOR, DOMAIN_SEQ_EDITOR,
};
use gud_ipc::server::DomainHandler as _;
use gud_store::{ProfileDraft, Session, SessionTab};
use gud_ui_core::history::SettingsTab;
use gud_ui_core::hosting::Jump;
use serde_json::Value;

fn active(ui: &mut Ui, model: &Entity<AppModel>) -> Option<String> {
    model.read_with(ui.cx, |model, _| model.tabs().active().map(str::to_owned))
}

fn labels(ui: &mut Ui) -> Vec<String> {
    ui.elements().iter().filter_map(|element| element.label().map(str::to_owned)).collect()
}

/// Does something and waits until the window has heard of the event that follows.
fn hears<R>(ui: &mut Ui, model: &Entity<AppModel>, event: &'static str, act: impl FnOnce(&mut Ui) -> R) -> R {
    let heard = Rc::new(Cell::new(false));
    let of = heard.clone();
    let _listening = ui
        .cx
        .update(|cx| cx.subscribe(model, move |_, now: &Event, _| of.set(of.get() || now.name() == event)));
    let result = act(ui);
    until(ui.cx, event, |_| heard.get());
    ui.with(|_, _| ());
    result
}

fn send(ui: &mut Ui, model: &Entity<AppModel>, event: Event) {
    let events = model.read_with(ui.cx, |model, _| model.bridge().core().events().clone());
    hears(ui, model, event.name(), |_| events.send(event));
}

#[gpui_kit::test]
fn the_start_page_finds_a_repository(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (place.repo("one"), place.repo("two"));
    let (mut ui, model) = start(&place, &[], cx);
    assert!(ui.has("Clone…") && ui.has("Open folder…"));
    ui.with(|_, cx| {
        model.update(cx, |model, cx| {
            model.set_favorite(&one, true, cx);
            model.set_favorite(&two, true, cx);
        });
    });
    until(ui.cx, "both are listed", |cx| {
        model.read_with(cx, |model, _| model.library().favorites.len() == 2)
    });
    assert!(ui.has("one") && ui.has("two"));

    ui.click("Search repositories");
    ui.write("TWO");
    assert!(!ui.has("one"), "only what fits");
    ui.press("escape");
    assert!(ui.has("one"), "Escape clears it");
    ui.write("o");
    ui.press("down");
    ui.press("enter");
    let second = model.read_with(ui.cx, |model, _| model.library().favorites[1].clone());
    until(ui.cx, "it is open", |cx| model.read_with(cx, |model, _| model.active().is_some()));
    is_read(&mut ui, &model);
    assert_eq!(active(&mut ui, &model), Some(second));
    assert!(ui.has("Fetch") && !ui.has("Search repositories"));

    // What was typed there is gone the next time.
    ui.click("Repositories");
    assert!(ui.has("one") && ui.has("two"));
    assert_eq!(active(&mut ui, &model), None);
}

/// Rows are made of the same parts, so what has the keyboard has to be found by
/// where it is and not only by what it is.
#[gpui_kit::test]
fn the_keyboard_opens_the_repository_that_it_is_on(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths = [place.repo("one"), place.repo("two"), place.repo("three")];
    let (mut ui, model) = start(&place, &[], cx);
    for path in &paths {
        ui.with(|_, cx| model.update(cx, |model, cx| model.set_favorite(path, true, cx)));
        until(ui.cx, "it is a favourite", |cx| {
            model.read_with(cx, |model, _| model.library().favorites.contains(path))
        });
    }
    let listed = model.read_with(ui.cx, |model, _| model.library().favorites.clone());
    let names: Vec<_> = listed.iter().map(|path| path.rsplit(['/', '\\']).next().unwrap()).collect();
    ui.tab_to(names[0]);
    // Its star, and then the next one.
    ui.press("tab");
    assert_eq!(ui.focused().len(), 1);
    ui.press("tab");
    assert_eq!(ui.focused(), [names[1]]);
    ui.press("enter");
    until(ui.cx, "it is open", |cx| model.read_with(cx, |model, _| model.active().is_some()));
    is_read(&mut ui, &model);
    assert_eq!(active(&mut ui, &model).as_ref(), listed.get(1));
}

/// A star is only seen under the mouse otherwise. Its row goes to the top when
/// it is pressed, which is not drawn while the end of a long list is in view.
#[gpui_kit::test]
fn the_keyboard_stays_on_a_repository_that_it_stars(cx: &mut TestAppContext) {
    const MANY: usize = 40;
    let [starred, not_yet] = ["Remove from favorites", "Add to favorites"];
    let place = Place::new(cx);
    let paths: Vec<_> = (0..MANY).map(|at| place.empty_repo(&format!("repo{at:02}"))).collect();
    let (mut ui, model) = start(&place, &[], cx);
    let has_starred = |ui: &mut Ui, count: usize| {
        until(ui.cx, "the favourites are saved", |cx| {
            model.read_with(cx, |model, _| model.library().favorites.len() == count)
        });
    };
    ui.with(|_, cx| model.update(cx, |model, cx| model.set_favorite(&paths[0], true, cx)));
    has_starred(&mut ui, 1);
    ui.with(|_, cx| model.update(cx, |model, cx| model.find_repos(cx)));
    until(ui.cx, "the others are found", |cx| {
        model.read_with(cx, |model, _| model.library().discovered.iter().flatten().count() >= MANY - 1)
    });

    ui.tab_to("Search repositories");
    for path in &paths {
        ui.press("tab");
        assert_eq!(ui.on().label(), path.rsplit(['/', '\\']).next());
        ui.press("tab");
    }
    assert_eq!(ui.on().label(), Some(not_yet), "of the last, and it can be seen");
    ui.press("enter");
    has_starred(&mut ui, 2);
    assert_eq!(ui.on().label(), Some(starred));
    ui.press("shift-tab");
    assert_eq!(ui.on().label(), Some("repo39"));

    // One that is starred no longer and not known otherwise is gone.
    let gone = paths[MANY - 1].clone();
    ui.with(|_, cx| {
        model.update(cx, |model, cx| model.set_favorite(&paths[0], false, cx));
    });
    has_starred(&mut ui, 1);
    std::fs::remove_dir_all(&gone).unwrap();
    ui.with(|_, cx| model.update(cx, |model, cx| model.find_repos(cx)));
    until(ui.cx, "it is not found any longer", |cx| {
        model.read_with(cx, |model, _| {
            model.library().discovered.iter().flatten().all(|repo| repo.name != "repo39")
        })
    });
    ui.press("tab");
    ui.press("enter");
    has_starred(&mut ui, 0);
    ui.press("tab");
    assert_eq!(ui.on().label(), Some("repo00"), "and the keyboard is where it was");
}

#[gpui_kit::test]
fn tabs_open_and_close(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths = [place.repo("a"), place.repo("b"), place.repo("c")];
    let [a, b, c] = paths.each_ref().map(String::as_str);
    let (mut ui, model) = start(&place, &[a, b, c], cx);
    ui.click("a");
    assert_eq!(active(&mut ui, &model).as_deref(), Some(a));

    // The middle button closes one without showing it.
    let at = ui.find("b").bounds().center();
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Middle, cx));
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Middle, cx));
    assert!(!ui.has("b"));
    assert_eq!(active(&mut ui, &model).as_deref(), Some(a));

    ui.press("ctrl-tab");
    assert_eq!(active(&mut ui, &model).as_deref(), Some(c));
    ui.tab_to("a");
    ui.press("right");
    assert_eq!(ui.focused(), ["c"]);
    ui.press("delete");
    assert!(!ui.has("c"));
    assert_eq!(active(&mut ui, &model).as_deref(), Some(a));

    let at = ui.find("a").bounds().center();
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Right, cx));
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Right, cx));
    assert!(ui.has("Copy path") && !ui.has("Close other tabs"));
    ui.press("up"); // to the last one
    ui.press("enter");
    assert_eq!(active(&mut ui, &model), None);
    assert!(ui.has("Search repositories"), "without a tab there is the start page");
}

/// The names of the tabs, as the model has them.
fn order(ui: &mut Ui, model: &Entity<AppModel>) -> String {
    model.read_with(ui.cx, |model, _| {
        let names = model.tabs().tabs().iter().map(|tab| gud_ui_core::tabs::repo_name(&tab.path).to_owned());
        names.collect::<Vec<_>>().join(" ")
    })
}

/// The same in what is saved for the next start.
fn saved(ui: &mut Ui, model: &Entity<AppModel>) -> String {
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let tabs = core.get_settings().unwrap().session.unwrap_or_default().tabs;
    let names = tabs.iter().map(|tab| gud_ui_core::tabs::repo_name(&tab.path).to_owned());
    names.collect::<Vec<_>>().join(" ")
}

/// So far from the left edge of a tab, as a part of its width.
fn on_tab(ui: &mut Ui, name: &str, part: f32) -> Point<Pixels> {
    let bounds = ui.find(name).bounds();
    point(bounds.left() + bounds.size.width * part, bounds.center().y)
}

fn drag_to(ui: &mut Ui, at: Point<Pixels>) {
    ui.with(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
}

/// Presses a tab and takes it somewhere.
fn take(ui: &mut Ui, name: &str, to: Point<Pixels>) {
    let from = on_tab(ui, name, 0.4);
    ui.move_to(from);
    ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    drag_to(ui, from + point(px(3.), px(4.)));
    drag_to(ui, to);
}

fn let_go(ui: &mut Ui, at: Point<Pixels>) {
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
}

fn is_dragged(ui: &mut Ui) -> bool {
    ui.with(|window, _| window.try_find("tab-ghost").is_some())
}

/// The tab that the line is in front of, or the last one with a line behind.
fn line(ui: &mut Ui, names: &[&str]) -> Option<String> {
    let line = ui.with(|window, _| window.try_find("drop-line"))?.bounds();
    assert_eq!(line.size.width, px(2.));
    let last = ui.find(names.last().unwrap()).bounds();
    if (line.right() - last.right()).abs() <= px(1.) {
        return Some(format!("{}|", names.last().unwrap()));
    }
    let is_there = |ui: &mut Ui, name: &str| (ui.find(name).bounds().left() - line.left()).abs() <= px(1.);
    let name = names.iter().find(|name| is_there(ui, name));
    Some(format!("|{}", name.expect("a line that is not between two tabs")))
}

#[gpui_kit::test]
fn a_dragged_tab_lands_where_the_line_is(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths = [place.repo("a"), place.repo("b"), place.repo("c")];
    let (mut ui, model) = start(&place, &paths.each_ref().map(String::as_str), cx);
    let ui = &mut ui;
    let entities = |ui: &mut Ui| {
        model.read_with(ui.cx, |model, _| paths.each_ref().map(|path| model.repo(path).unwrap().entity_id()))
    };
    let before = entities(ui);

    // A little is no drag but a press.
    let at = on_tab(ui, "b", 0.4);
    ui.move_to(at);
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
    drag_to(ui, at + point(px(2.), px(2.)));
    assert!(!is_dragged(ui));
    let_go(ui, at + point(px(2.), px(2.)));
    assert_eq!(active(ui, &model).as_ref(), Some(&paths[1]));
    is_read(ui, &model);

    let (front, behind) = (on_tab(ui, "b", 0.4), on_tab(ui, "b", 0.6));
    take(ui, "a", front);
    assert!(is_dragged(ui));
    assert_eq!(line(ui, &["a", "b", "c"]), None, "it is there already");
    drag_to(ui, behind);
    assert_eq!(line(ui, &["a", "b", "c"]).as_deref(), Some("|c"));
    // Beside the tabs is the end, as far as the window goes.
    let end = point(px(700.), behind.y);
    drag_to(ui, end);
    assert_eq!(line(ui, &["a", "b", "c"]).as_deref(), Some("c|"));
    let_go(ui, end);
    assert!(!is_dragged(ui));
    assert_eq!(line(ui, &["b", "c", "a"]), None);
    assert_eq!(order(ui, &model), "b c a");

    // The right neighbour is passed too, which was not possible once.
    let behind = on_tab(ui, "c", 0.6);
    take(ui, "b", behind);
    let_go(ui, behind);
    assert_eq!(order(ui, &model), "c b a");
    let start = point(px(3.), behind.y);
    take(ui, "a", start);
    assert_eq!(line(ui, &["c", "b", "a"]).as_deref(), Some("|c"));
    let_go(ui, start);
    assert_eq!(order(ui, &model), "a c b");

    assert_eq!(active(ui, &model).as_ref(), Some(&paths[1]), "another one did not come to the front");
    assert_eq!(entities(ui), before, "and they are the same");
    shows(ui, "it is remembered", |ui| saved(ui, &model) == "a c b");
    ui.click("a");
    assert_eq!(active(ui, &model).as_ref(), Some(&paths[0]));
}

#[gpui_kit::test]
fn dragging_a_tab_can_be_given_up(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths = ["a", "b", "c", "d"].map(|name| place.path(name));
    let (mut ui, model) = start(&place, &paths.each_ref().map(String::as_str), cx);
    let ui = &mut ui;
    let names = ["a", "b", "c", "d"];
    let to = on_tab(ui, "b", 0.7);
    let in_front = active(ui, &model);
    type End<'a> = Box<dyn Fn(&mut Ui) + 'a>;
    let ends: [(&str, End); 5] = [
        ("Escape", Box::new(|ui| ui.press("escape"))),
        ("letting go below the bar", Box::new(|ui| let_go(ui, to + point(px(0.), px(60.))))),
        ("letting go outside of the window", Box::new(|ui| let_go(ui, point(px(-9.), to.y)))),
        ("a button that is up", Box::new(|ui| ui.move_to(to + point(px(1.), px(0.))))),
        ("another window", {
            Box::new(|ui| {
                let window = ui.with(|window, _| window.window_handle());
                VisualTestContext::from_window(window, ui.cx).deactivate_window();
                ui.with(|_, _| ());
                assert!(!is_dragged(ui));
                ui.with(|window, _| window.activate_window());
            })
        }),
    ];
    for (what, end) in &ends {
        take(ui, "a", to);
        assert_eq!(line(ui, &names).as_deref(), Some("|c"), "{what}");
        end(ui);
        assert!(!is_dragged(ui), "{what}");
        drag_to(ui, to);
        assert_eq!((is_dragged(ui), line(ui, &names)), (false, None), "{what}");
        let_go(ui, to);
        assert_eq!(order(ui, &model), "a b c d", "{what}");
        assert_eq!(active(ui, &model), in_front, "{what}");
    }

    // Below the bar it still can come back.
    take(ui, "a", to + point(px(0.), px(60.)));
    assert_eq!((is_dragged(ui), line(ui, &names)), (true, None));
    drag_to(ui, to);
    assert_eq!(line(ui, &names).as_deref(), Some("|c"));

    // Any of them is closed, such as by its repository, or all with the profile.
    ui.with(|_, cx| model.update(cx, |model, cx| model.close(&paths[3], cx)));
    assert!(!is_dragged(ui));
    let_go(ui, to);
    assert_eq!(order(ui, &model), "a b c");
    take(ui, "a", to);
    assert!(is_dragged(ui));
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let other = core.create_profile(ProfileDraft { name: "Other".into(), ..Default::default() }).unwrap();
    let other = &other.profiles.iter().find(|profile| profile.name == "Other").unwrap().id;
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(other, cx)));
    assert!(!is_dragged(ui));
    until(ui.cx, "the other one is there", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    let_go(ui, to);
    assert_eq!(order(ui, &model), "");
}

#[gpui_kit::test]
fn a_tab_keeps_its_buttons_while_it_can_be_dragged(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths = ["a", "b", "c"].map(|name| place.path(name));
    let (mut ui, model) = start(&place, &paths.each_ref().map(String::as_str), cx);
    let ui = &mut ui;
    let to = on_tab(ui, "c", 0.7);
    let close = |ui: &mut Ui| {
        let tab = ElementId::from(gpui_kit::SharedString::from(paths[0].clone()));
        ui.with(|window, _| window.within(tab).find("close").bounds().center())
    };
    let at = close(ui);
    ui.move_to(at);
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
    drag_to(ui, to);
    assert!(!is_dragged(ui), "the button was pressed, and not the tab");
    let_go(ui, to);
    assert_eq!(order(ui, &model), "a b c");
    ui.click_at(at);
    assert_eq!(order(ui, &model), "b c");

    for button in [MouseButton::Middle, MouseButton::Right] {
        let from = on_tab(ui, "b", 0.4);
        ui.with(|window, cx| window.pointer_down(from, button, cx));
        ui.with(|window, cx| window.pointer_move(from + point(px(30.), px(0.)), Some(button), cx));
        assert!(!is_dragged(ui));
        ui.with(|window, cx| window.pointer_up(point(px(500.), px(300.)), button, cx));
    }
    assert_eq!(order(ui, &model), "b c");
}

#[gpui_kit::test]
fn a_dragged_submodule_stays_with_its_repository(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let tab = |name: &str, parent: Option<&str>| SessionTab {
        path: place.path(name),
        alias: None,
        parent: parent.map(|parent| place.path(parent)),
    };
    let tabs = vec![tab("a", None), tab("b", None), tab("x", Some("b")), tab("y", Some("b")), tab("c", None)];
    let (mut ui, model) = start_with(&place, tabs, cx);
    let ui = &mut ui;
    let names = ["a", "b", "x", "y", "c"];
    assert_eq!(order(ui, &model), names.join(" "));
    // Between a repository and its submodule there is no room for another one.
    let to = on_tab(ui, "b", 0.7);
    take(ui, "a", to);
    assert_eq!(line(ui, &names).as_deref(), Some("|c"));
    let_go(ui, to);
    assert_eq!(order(ui, &model), "b x y a c");
    // And a submodule goes no further than its repository.
    let to = on_tab(ui, "c", 0.7);
    take(ui, "x", to);
    assert_eq!(line(ui, &["b", "x", "y", "a", "c"]).as_deref(), Some("|a"));
    let_go(ui, to);
    assert_eq!(order(ui, &model), "b y x a c");
}

#[gpui_kit::test]
fn the_tabs_scroll_while_one_is_at_an_edge(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let names: Vec<String> = (10..25).map(|at| format!("repository-{at}")).collect();
    let paths: Vec<String> = names.iter().map(|name| place.path(name)).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let (mut ui, model) = start(&place, &paths, cx);
    let ui = &mut ui;
    let known: Vec<&str> = names.iter().map(String::as_str).collect();
    let strip = ui.with(|window, _| window.find("tab-strip")).bounds();
    let last = |ui: &mut Ui| ui.find("repository-24").bounds();
    assert_eq!(last(ui).right(), strip.right(), "the one in front is in sight");

    let edge = point(strip.left() + px(1.), strip.center().y);
    take(ui, "repository-24", strip.center());
    ui.wait(200);
    assert_eq!(last(ui).right(), strip.right(), "in the middle nothing pulls");
    drag_to(ui, edge);
    ui.wait(48);
    let first = last(ui).right();
    assert!(first > strip.right() && first < strip.right() + px(200.), "{first:?}");
    // Also while the border where it lands is out of sight.
    for _ in 0..300 {
        ui.wait(16);
        let line = ui.with(|window, _| window.try_find("drop-line")).expect("a line").bounds();
        assert!(line.left() >= strip.left() && line.right() <= strip.right(), "{line:?}");
    }
    assert_eq!(ui.find("repository-10").bounds().left(), strip.left());
    assert_eq!(line(ui, &known).as_deref(), Some("|repository-10"));
    let_go(ui, edge);
    let mut now = known.clone();
    now.rotate_right(1);
    assert_eq!(order(ui, &model), now.join(" "));
    let left = ui.find("repository-24").bounds().left();
    ui.wait(100);
    assert_eq!((ui.find("repository-24").bounds().left(), left), (strip.left(), strip.left()));

    // The wheel moves them below the mouse too.
    let to = on_tab(ui, "repository-11", 0.6);
    take(ui, "repository-24", to);
    assert_eq!(line(ui, &now).as_deref(), Some("|repository-12"));
}

#[gpui_kit::test]
fn the_keyboard_and_the_menu_move_a_tab(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let names: Vec<String> = (10..25).map(|at| format!("repository-{at}")).collect();
    let paths: Vec<String> = names.iter().map(|name| place.path(name)).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let (mut ui, model) = start(&place, &paths, cx);
    let ui = &mut ui;
    let place_of = |ui: &mut Ui, name: &str| order(ui, &model).split(' ').position(|other| other == name);
    let in_front = active(ui, &model);
    ui.press("ctrl-shift-pagedown");
    assert_eq!(place_of(ui, "repository-24"), Some(14), "it is the last one");
    for _ in 0..12 {
        ui.press("ctrl-shift-pageup");
    }
    assert_eq!(place_of(ui, "repository-24"), Some(2));
    let strip = ui.with(|window, _| window.find("tab-strip")).bounds();
    assert!(ui.find("repository-24").bounds().left() >= strip.left(), "it stays in sight");
    ui.press("ctrl-shift-pagedown");
    assert_eq!(place_of(ui, "repository-24"), Some(3));

    // The one that shows the keyboard goes first, and keeps it.
    ui.tab_to("repository-10");
    ui.press("ctrl-shift-pagedown");
    assert_eq!(place_of(ui, "repository-10"), Some(1));
    assert_eq!(ui.focused(), ["repository-10"]);
    // After the mouse it is the one in front.
    ui.click("repository-10");
    ui.press("ctrl-tab");
    let now = active(ui, &model).unwrap();
    let now = gud_ui_core::tabs::repo_name(&now).to_owned();
    let at = place_of(ui, &now);
    ui.press("ctrl-shift-pagedown");
    assert_eq!(place_of(ui, &now), at.map(|at| at + 1));
    assert_eq!(place_of(ui, "repository-10"), Some(1));

    ui.press("?");
    assert!(ui.is_open());
    ui.press("ctrl-shift-pagedown");
    assert_eq!(place_of(ui, &now), at.map(|at| at + 1), "nothing behind a dialog moves");
    ui.press("escape");

    ui.click(&now); // the ring was on the other one again
    for _ in 0..names.len() {
        ui.press("ctrl-shift-pageup");
    }
    let front = now;
    assert_eq!(place_of(ui, &front), Some(0));
    let open_menu = |ui: &mut Ui| {
        let at = on_tab(ui, &front, 0.4);
        ui.with(|window, cx| window.pointer_down(at, MouseButton::Right, cx));
        ui.with(|window, cx| window.pointer_up(at, MouseButton::Right, cx));
    };
    open_menu(ui);
    assert_eq!(ui.find("Move left").disabled(), Some(true));
    ui.click("Move right");
    assert_eq!(place_of(ui, &front), Some(1));
    open_menu(ui);
    ui.click("Move left");
    assert_eq!(place_of(ui, &front), Some(0));
    assert_ne!(active(ui, &model), in_front, "only Ctrl+Tab changed what is in front");
}

#[gpui_kit::test]
fn shortcuts_work_where_nothing_else_wants_them(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    let (mut ui, model) = start(&place, &[&a, &b], cx);
    ui.with(|_, cx| model.update(cx, |model, cx| model.set_favorite(&a, true, cx)));
    until(ui.cx, "it is a favourite", |cx| {
        model.read_with(cx, |model, _| !model.library().favorites.is_empty())
    });
    ui.press("alt-1");
    assert_eq!(active(&mut ui, &model), Some(a.clone()));
    ui.press("alt-left");
    assert_eq!(active(&mut ui, &model), Some(b.clone()));
    // AltGr is both of them, and AltGr+2 writes @ on many keyboards.
    ui.press("ctrl-alt-1");
    assert_eq!(active(&mut ui, &model), Some(b.clone()));
    ui.press("alt-right");
    assert_eq!(active(&mut ui, &model), Some(a.clone()));
    // Those that some keyboards have for the browser.
    ui.press("back");
    assert_eq!(active(&mut ui, &model), Some(b.clone()));
    ui.press("forward");
    assert_eq!(active(&mut ui, &model), Some(a.clone()));

    // For the views of the repository in front.
    let heard = Rc::new(RefCell::new(Vec::new()));
    let _hearing = ui.cx.update(|cx| {
        let repos = [&a, &b].map(|path| model.read(cx).repo(path).unwrap().clone());
        repos.map(|repo| {
            let heard = heard.clone();
            cx.subscribe(&repo, move |repo, event: &RepoEvent, cx| {
                // They may be read again at any time.
                if *event != RepoEvent::Refreshed {
                    heard.borrow_mut().push((repo.read(cx).name().to_owned(), event.clone()));
                }
            })
        })
    });
    let heard = || heard.take();
    ui.press("ctrl-f");
    assert_eq!(heard(), [("a".to_owned(), RepoEvent::Find)]);
    ui.press("ctrl-alt-f");
    assert_eq!(heard(), [("a".to_owned(), RepoEvent::Filter)]);
    ui.press("ctrl-shift-f");
    assert_eq!(heard(), []);

    ui.press("ctrl-`");
    assert!(model.read_with(ui.cx, |model, _| model.is_terminal_open()));
    ui.press("ctrl-`");
    assert!(!model.read_with(ui.cx, |model, _| model.is_terminal_open()));

    ui.press("?");
    assert!(ui.is_open());
    ui.press("alt-left");
    assert_eq!(active(&mut ui, &model), Some(a.clone()), "nothing behind a dialog moves");
    ui.press("ctrl-f");
    ui.press("ctrl-alt-f");
    assert_eq!(heard(), []);
    ui.press("escape");
    assert!(!ui.is_open());

    ui.press("ctrl-o");
    assert!(ui.is_open());
    assert_eq!(ui.focused(), ["Search repositories"]);
    ui.press("?");
    ui.press("escape");
    ui.press("escape");
    assert!(!ui.is_open());

    let at = ui.find("Fetch").bounds().center();
    let back = MouseButton::Navigate(gpui_kit::NavigationDirection::Back);
    ui.with(|window, cx| window.pointer_down(at, back, cx));
    assert_eq!(active(&mut ui, &model), Some(b));
}

#[gpui_kit::test]
fn every_kind_of_repository_has_a_screen(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (empty, detached) = (place.empty_repo("empty"), place.repo("detached"));
    git(&detached, &["checkout", "-q", "--detach"]);
    let gone = place.path("gone");
    let (mut ui, model) = start(&place, &[&empty, &detached, &gone], cx);
    assert!(ui.has("Refresh"), "it can be tried again");
    ui.click("detached");
    is_read(&mut ui, &model);
    model.read_with(ui.cx, |model, cx| assert_eq!(model.active().unwrap().read(cx).error(), None));
    assert!(!ui.has("Refresh"));
    ui.click("empty");
    is_read(&mut ui, &model);
    assert!(!ui.has("Refresh"));

    // Deleted while it is open.
    ui.click("detached");
    is_read(&mut ui, &model);
    let error = |cx: &mut TestAppContext| {
        model.read_with(cx, |model, cx| model.active().unwrap().read(cx).error().is_some())
    };
    let moved = place.path("moved");
    // Something may still read it.
    while std::fs::rename(&detached, &moved).is_err() {
        wait(ui.cx, 20);
    }
    ui.with(|_, cx| model.update(cx, |model, cx| model.refresh_active(cx)));
    until(ui.cx, "that is told", error);
    std::fs::rename(&moved, &detached).unwrap();
    ui.with(|_, cx| model.update(cx, |model, cx| model.refresh_active(cx)));
    until(ui.cx, "and it recovers", |cx| !error(cx));
}

#[gpui_kit::test]
fn the_toolbar_offers_what_is_possible(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (there, here) = (place.repo("there"), place.path("here"));
    git(&there, &["clone", "-q", ".", &here]);
    git(&here, &["config", "user.name", "Test"]);
    git(&here, &["config", "user.email", "test@example.com"]);
    commit(&here, "b.txt", "b\n", "Second");
    git(&there, &["checkout", "-q", "--detach"]);
    let lonely = place.repo("lonely");
    let (mut ui, model) = start(&place, &[&lonely, &here], cx);
    let is_disabled = |ui: &mut Ui, label: &str| ui.find(label).disabled() == Some(true);
    assert!(!is_disabled(&mut ui, "Push") && is_disabled(&mut ui, "Stash"));
    ui.click("Push");
    until(ui.cx, "it is pushed", |cx| {
        model.read_with(cx, |model, cx| {
            let repo = model.active().unwrap().read(cx);
            repo.data().status.as_ref().is_some_and(|status| status.ahead == 0) && !repo.operations().is_any()
        })
    });
    assert_eq!(git(&there, &["log", "-1", "--format=%s", "main"]), "Second");

    ui.click("lonely");
    is_read(&mut ui, &model);
    assert!(is_disabled(&mut ui, "Fetch") && is_disabled(&mut ui, "Pull") && is_disabled(&mut ui, "Push"));
    write(&lonely, "a.txt", "changed\n");
    ui.with(|_, cx| model.update(cx, |model, cx| model.refresh_active(cx)));
    until(ui.cx, "the change is seen", |cx| model.read_with(cx, |model, _| model.changes(&lonely) == 1));
    assert!(!is_disabled(&mut ui, "Stash"));
}

#[gpui_kit::test]
fn a_stopped_rebase_has_a_way_on_and_a_way_back(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["checkout", "-q", "-b", "side"]);
    commit(&path, "a.txt", "side\n", "Side");
    git(&path, &["checkout", "-q", "main"]);
    commit(&path, "a.txt", "main\n", "Main");
    git(&path, &["checkout", "-q", "side"]);
    let run = std::process::Command::new("git").args(["rebase", "main"]).current_dir(&path).output().unwrap();
    assert!(!run.status.success());
    let (mut ui, model) = start(&place, &[&path], cx);
    let is_stopped = |cx: &mut TestAppContext| {
        model.read_with(cx, |model, cx| {
            let repo = model.active().unwrap().read(cx);
            repo.data().stopped().is_some()
        })
    };
    until(ui.cx, "it is seen", is_stopped);
    assert_eq!(ui.find("Continue").disabled(), Some(true), "one file is in conflict");
    ui.click("Abort rebase");
    shows(&mut ui, "it asks", |ui| ui.has("Abort the rebase?"));
    ui.press("enter");
    until(ui.cx, "it is over", |cx| !is_stopped(cx));
    assert_eq!(git(&path, &["log", "-1", "--format=%s"]), "Side");
}

fn message(session: &str, content: &str) -> Event {
    Event::EditorMessage(MessageInfo {
        session_id: session.into(),
        file_path: String::new(),
        command_id: None,
        content: content.into(),
    })
}

#[gpui_kit::test]
fn git_is_answered_above_everything_else(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.with(|window, cx| drop(overlay_confirm().ask(window, cx)));
    assert!(ui.has("Delete it?"));

    send(&mut ui, &model, message("1", "first"));
    assert_eq!(ui.focused(), ["Commit message"]);
    // A dialog that opens below it does not get the keyboard.
    ui.with(|window, cx| drop(overlay_confirm().ask(window, cx)));
    assert_eq!(ui.focused(), ["Commit message"]);
    // Another process asks: it has to wait.
    send(&mut ui, &model, message("2", "second"));
    ui.press("ctrl-enter");
    // Nobody waits for the first one any more, which is told; now the second.
    shows(&mut ui, "the first is over", |ui| ui.has(GONE));
    assert_eq!(ui.focused(), ["Commit message"]);
    ui.press("escape");
    shows(&mut ui, "the second is over", |ui| !ui.has("Commit message"));
    assert_eq!(ui.focused(), ["Delete"], "the dialog that was opened last");
    ui.press("escape");
    ui.press("escape");
    assert!(!ui.is_open());
}

fn overlay_confirm() -> ConfirmDialog {
    ConfirmDialog::new("Delete it?").confirm_label("Delete")
}

/// Asks for a login like the program that Git starts for it. The answer is what
/// Git gets.
fn ask(
    ui: &mut Ui,
    model: &Entity<AppModel>,
    session: &str,
    kind: PromptKind,
    target: Option<&str>,
) -> tokio::task::JoinHandle<Response> {
    let request = AskPassRequest {
        session_id: session.into(),
        ppid: 0,
        kind,
        url_or_key: target.map(str::to_owned),
        command_id: None, // so nothing is looked up or kept on this computer
    };
    wait_for(ui, model, DOMAIN_ASK_PASS, serde_json::to_value(request).unwrap())
}

/// Gives Git's file to GitGud, for its steps or its message.
fn edit(
    ui: &mut Ui,
    model: &Entity<AppModel>,
    domain: &'static str,
    session: &str,
    file: &str,
) -> tokio::task::JoinHandle<Response> {
    let request = SeqEditorRequest { file_path: file.into(), session_id: session.into(), command_id: None };
    wait_for(ui, model, domain, serde_json::to_value(request).unwrap())
}

fn wait_for(
    ui: &mut Ui,
    model: &Entity<AppModel>,
    domain: &'static str,
    request: serde_json::Value,
) -> tokio::task::JoinHandle<Response> {
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let event = match domain {
        DOMAIN_ASK_PASS => "gud://prompt",
        DOMAIN_EDITOR => "gud://editor-message",
        _ => "gud://rebase-todo",
    };
    hears(ui, model, event, |_| runtime().spawn(async move { core.handler().handle(domain, request).await }))
}

fn answered(asked: tokio::task::JoinHandle<Response>) -> Response {
    soon(asked).unwrap()
}

fn answer(asked: tokio::task::JoinHandle<Response>) -> Option<String> {
    answered(asked).result.and_then(|result| result.as_str().map(str::to_owned))
}

const LOGIN: Option<&str> = Some("https://example.com");
const REMEMBER: &str = "Remember in the OS credential store";

#[gpui_kit::test]
fn a_name_and_a_password_are_asked_for_one_after_the_other(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.with(|window, cx| drop(overlay_confirm().ask(window, cx)));
    send(&mut ui, &model, message("m", "a message"));
    let name = ask(&mut ui, &model, "1", PromptKind::Username, LOGIN);
    assert_eq!(ui.focused(), ["Username required"], "above a message and a dialog");
    assert!(ui.has(REMEMBER));
    let old = ask(&mut ui, &model, "2", PromptKind::Password, LOGIN);
    assert_eq!(ui.focused(), ["Username required"], "the second waits");

    ui.write("me");
    // The second press comes before the core has the answer of the first.
    ui.with(|window, cx| {
        window.press("enter", cx);
        window.press("enter", cx);
    });
    assert_eq!(answer(name).as_deref(), Some("me"));
    shows(&mut ui, "the next", |ui| ui.focused() == ["Password required"]);
    assert!(!old.is_finished(), "nobody answered it");
    let told = |ui: &mut Ui| ui.with(|_, cx| app::notices(cx).read(cx).items().len());
    assert_eq!(told(&mut ui), 0, "the first was answered once");

    ui.write("wrong");
    let secret = |ui: &mut Ui| ui.with(|window, _| window.find_all_by_role(Role::PasswordInput).pop());
    let field = secret(&mut ui).expect("dots instead of letters");
    assert!(field.value().is_none_or(|value| !value.contains("wrong")), "{:?}", field.value());
    // The same session starts over: what was typed must not be its answer.
    let new = ask(&mut ui, &model, "2", PromptKind::Password, LOGIN);
    assert_eq!(answer(old), None);
    ui.write("right");
    ui.press("enter");
    assert_eq!(answer(new).as_deref(), Some("right"));

    let key = ask(&mut ui, &model, "3", PromptKind::Passphrase, None);
    assert_eq!(ui.focused(), ["Passphrase required"]);
    assert!(secret(&mut ui).is_some());
    assert!(!ui.has(REMEMBER), "there is nothing to find it again by");
    ui.press("escape");
    assert_eq!(answer(key), None);
    shows(&mut ui, "the message below", |ui| ui.focused() == ["Commit message"]);
    ui.press("escape");
    shows(&mut ui, "the dialog below", |ui| ui.focused() == ["Delete"]);
}

const GONE: &str = "Git no longer waits for an answer, so its question was closed.";

#[gpui_kit::test]
fn a_question_goes_when_git_does_not_wait_any_more(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    let first = ask(&mut ui, &model, "1", PromptKind::Password, LOGIN);
    let second = ask(&mut ui, &model, "2", PromptKind::Username, LOGIN);
    ui.write("typed");
    let hang_up = |ui: &mut Ui, asked: tokio::task::JoinHandle<Response>| {
        hears(ui, &model, "gud://prompt-gone", |_| asked.abort());
    };
    // One that is not seen goes without a word.
    hang_up(&mut ui, second);
    assert!(!ui.has(GONE));
    assert_eq!(ui.focused(), ["Password required"]);
    hang_up(&mut ui, first);
    assert!(ui.has(GONE) && !ui.is_open());

    // A message somebody was writing is kept, to be copied.
    let gone = |ui: &mut Ui, session: &str| {
        send(ui, &model, Event::PromptGone { session_id: session.into() });
    };
    send(&mut ui, &model, message("3", "as it came"));
    gone(&mut ui, "3");
    assert!(!ui.is_open(), "nothing is lost");
    send(&mut ui, &model, message("4", "subject"));
    ui.press("ctrl-a");
    ui.write("long text");
    gone(&mut ui, "4");
    assert!(ui.has("Copy") && !ui.has("Apply"));
    ui.press("escape");
    assert!(ui.is_open(), "that would lose it");
    ui.write("more");
    // The commit box behind it is empty.
    let kept = |ui: &mut Ui| {
        let elements = ui.elements();
        let values = elements.iter().filter_map(|element| element.value());
        values.filter(|value| !value.is_empty()).map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(kept(&mut ui), ["long text"], "it cannot be changed any more");
    // The next question is above it.
    send(&mut ui, &model, message("5", "another"));
    assert!(ui.has("Apply"));
    ui.write("not wanted");
    ui.press("escape");
    shows(&mut ui, "it is cancelled", |ui| !ui.has("Apply"));
    assert!(ui.is_open());
    assert_eq!(kept(&mut ui), ["long text"], "the one that was cancelled is not kept");
    ui.tab_to("Close");
    ui.press("enter");
    assert!(!ui.is_open());

    // Sent, but too late.
    send(&mut ui, &model, message("6", "subject"));
    ui.press("ctrl-a");
    ui.write("too late");
    ui.press("ctrl-enter");
    shows(&mut ui, "it is kept", |ui| ui.has("Copy") && ui.has(GONE));
    assert_eq!(kept(&mut ui), ["too late"]);
}

#[gpui_kit::test]
fn a_message_goes_to_git_or_is_cancelled(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, file) = (place.repo("a"), place.path("MERGE_MSG"));
    let (mut ui, model) = start(&place, &[&path], cx);
    std::fs::write(&file, "Merge it\n").unwrap();
    for (key, code, text) in [("escape", 1, "Merge it\n"), ("ctrl-enter", 0, "Mine")] {
        let asked = edit(&mut ui, &model, DOMAIN_EDITOR, key, &file);
        ui.press("ctrl-a");
        ui.write("Mine");
        ui.press(key);
        assert_eq!(answered(asked).exit_code, Some(code));
        // Git has its answer, so nothing is left to copy.
        shows(&mut ui, "it closes", |ui| !ui.is_open());
        assert_eq!(std::fs::read_to_string(&file).unwrap().trim_end(), text.trim_end());
    }
}

#[gpui_kit::test]
fn the_steps_of_a_rebase_can_be_put_in_another_order(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, file) = (place.repo("a"), place.path("git-rebase-todo"));
    let (mut ui, model) = start(&place, &[&path], cx);
    let steps = "pick aaaaaaa One\npick bbbbbbb Two\npick ccccccc Three\n\n# A comment\n";
    std::fs::write(&file, steps).unwrap();
    let written = || std::fs::read_to_string(&file).unwrap();
    let tops = |ui: &mut Ui| [ui.find("One").bounds().top(), ui.find("Two").bounds().top()];
    let move_first_down = |ui: &mut Ui| {
        let down = ui.with(|window, _| window.find_all_by_label("Move down")[0].bounds().center());
        ui.click_at(down);
    };

    let asked = edit(&mut ui, &model, DOMAIN_SEQ_EDITOR, "1", &file);
    assert_eq!(ui.focused(), ["Move down"], "Enter must not apply what nobody has seen");
    let [one, two] = tops(&mut ui);
    assert!(one < two);
    move_first_down(&mut ui);
    let [one, two] = tops(&mut ui);
    assert!(one > two);
    ui.press("escape");
    assert!(ui.is_open(), "that would lose the order");
    ui.click("Cancel");
    assert_eq!(answered(asked).exit_code, Some(1));
    assert_eq!(written(), steps);
    shows(&mut ui, "it closes", |ui| !ui.is_open());

    let asked = edit(&mut ui, &model, DOMAIN_SEQ_EDITOR, "2", &file);
    move_first_down(&mut ui);
    ui.click("Three");
    ui.click("fixup");
    ui.click("Apply");
    assert_eq!(answered(asked).exit_code, Some(0));
    assert_eq!(written(), "pick bbbbbbb Two\npick aaaaaaa One\nfixup ccccccc Three\n\n# A comment\n");
    shows(&mut ui, "it closes", |ui| !ui.is_open());
}

#[gpui_kit::test]
fn the_keyboard_moves_the_step_that_it_is_on(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, file) = (place.repo("a"), place.path("git-rebase-todo"));
    let (mut ui, model) = start(&place, &[&path], cx);
    std::fs::write(&file, "pick aaaaaaa One\npick bbbbbbb Two\npick ccccccc Three\n").unwrap();
    let asked = edit(&mut ui, &model, DOMAIN_SEQ_EDITOR, "1", &file);
    ui.tab_to("Move down"); // of the first
    ui.press("enter");
    // Another step stands there now, and the second press is not for that.
    ui.press("enter");
    ui.press("enter"); // it cannot go on
    ui.press("tab");
    assert_eq!(ui.focused(), ["Move up"]);
    ui.click("Apply");
    assert_eq!(answered(asked).exit_code, Some(0));
    let written = std::fs::read_to_string(&file).unwrap();
    assert_eq!(written, "pick bbbbbbb Two\npick ccccccc Three\npick aaaaaaa One\n");
    shows(&mut ui, "it closes", |ui| !ui.is_open());
}

#[gpui_kit::test]
fn the_keyboard_brings_a_button_of_a_dialog_into_view(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, file) = (place.repo("a"), place.path("git-rebase-todo"));
    let (mut ui, model) = start(&place, &[&path], cx);
    std::fs::write(&file, "pick aaaaaaa One\npick bbbbbbb Two\n").unwrap();
    let asked = edit(&mut ui, &model, DOMAIN_SEQ_EDITOR, "1", &file);
    ui.resize(900., 130.);
    assert!(!ui.find("Cancel").visible());
    while ui.focused() != ["Cancel"] {
        ui.press("tab");
    }
    assert_eq!(ui.on().label(), Some("Cancel"));
    ui.press("enter");
    assert_ne!(answered(asked).exit_code, Some(0));
}

/// The lines are in the order of the web page also where they are not drawn yet.
#[gpui_kit::test]
fn every_step_of_a_long_rebase_is_reached(cx: &mut TestAppContext) {
    const STEPS: usize = 80;
    let place = Place::new(cx);
    let (path, file) = (place.repo("a"), place.path("git-rebase-todo"));
    let (mut ui, model) = start(&place, &[&path], cx);
    let step = |at: usize| format!("pick {:07x} Step {at}\n", at + 1);
    std::fs::write(&file, (0..STEPS).map(step).collect::<String>()).unwrap();
    let asked = edit(&mut ui, &model, DOMAIN_SEQ_EDITOR, "1", &file);

    // Of the first step to those of the last: up, down and what to do.
    let mut way = vec!["Move down".to_owned(), "Step 0".to_owned()];
    for at in 1..STEPS {
        way.extend(["Move up".to_owned(), "Move down".to_owned(), format!("Step {at}")]);
    }
    way.remove(way.len() - 2); // there is nothing below the last
    for stop in &way {
        assert_eq!(ui.on().label(), Some(stop.as_str()));
        ui.press("tab");
    }
    assert_eq!(ui.on().label(), Some("Cancel"));
    for stop in way.iter().rev() {
        ui.press("shift-tab");
        assert_eq!(ui.on().label(), Some(stop.as_str()));
    }

    // It goes all the way with the step, and stays with it when it is there.
    for _ in 0..STEPS - 1 {
        assert_eq!(ui.on().label(), Some("Move down"));
        ui.press("enter");
    }
    ui.press("enter");
    ui.press("tab");
    assert_eq!(ui.on().label(), Some("Move up"));
    ui.press("enter");
    ui.press("tab");
    ui.press("tab");
    assert_eq!(ui.on().label(), Some("Step 0"));

    // Whoever has turned the wheel meanwhile goes on where the keyboard is.
    let at = ui.on().bounds().center();
    ui.wheel(at, 5000.);
    assert!(ui.find("Step 1").visible());
    ui.press("shift-tab");
    assert_eq!(ui.on().label(), Some("Move down"));

    ui.click("Apply");
    assert_eq!(answered(asked).exit_code, Some(0));
    let order: Vec<_> = (1..STEPS - 1).chain([0, STEPS - 1]).map(step).collect();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), order.concat());
    shows(&mut ui, "it closes", |ui| !ui.is_open());
}

#[gpui_kit::test]
fn a_clone_opens_when_it_is_done(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (from, parent) = (place.repo("from"), place.path("clones"));
    std::fs::create_dir(&parent).unwrap();
    let (mut ui, model) = start(&place, &[], cx);
    ui.click("Clone…");
    assert_eq!(ui.focused(), ["Repository URL"]);
    ui.write(&from);
    ui.click("Clone into");
    ui.press("ctrl-a");
    ui.write(&parent);
    ui.press("enter");
    until(ui.cx, "it is open", |cx| model.read_with(cx, |model, _| model.active().is_some()));
    is_read(&mut ui, &model);
    assert_eq!(active(&mut ui, &model), Some(format!(r"{parent}\from")));
    assert!(!ui.is_open(), "the dialog has done its work");
}

/// Another profile, and waits until it is there.
fn switch(ui: &mut Ui, model: &Entity<AppModel>, name: &str) {
    let draft = ProfileDraft { name: name.into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(draft, cx).detach());
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| {
            !model.is_switching() && model.profile().is_some_and(|one| one.name == name)
        })
    });
    ui.with(|_, _| ());
}

#[gpui_kit::test]
fn how_a_clone_ended_is_told_in_the_next_profile_too(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (from, parent) = (place.repo("from"), place.path("clones"));
    std::fs::create_dir(&parent).unwrap();
    let (mut ui, model) = start(&place, &[], cx);
    let missing = place.path("missing");
    for (from, profile, told) in
        [(&from, "Work", "Cloned from."), (&missing, "Home", "does not appear to be")]
    {
        ui.click("Clone…");
        ui.write(from);
        ui.click("Clone into");
        ui.press("ctrl-a");
        ui.write(&parent);
        ui.press("enter");
        ui.press("escape");
        assert!(!ui.is_open());
        switch(&mut ui, &model, profile);
        shows(&mut ui, told, |ui| labels(ui).iter().any(|label| label.contains(told)));
        assert_eq!(active(&mut ui, &model), None, "it opens only in its own profile");
    }
    assert!(std::path::Path::new(&parent).join("from").exists());
}

#[gpui_kit::test]
fn the_dialog_closes_when_a_repository_shows(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths = [place.repo("a"), place.repo("b"), place.repo("c")];
    let [a, b, c] = paths.each_ref().map(String::as_str);
    let (mut ui, model) = start(&place, &[a], cx);
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    // From outside; from the button for a folder; and one that is open already.
    type Ask<'a> = &'a dyn Fn(&mut Ui);
    let asks: [(&str, Ask); 3] = [
        (b, &|_| core.open(vec![b.to_owned()])),
        (c, &|ui| ui.with(|_, cx| model.update(cx, |model, cx| model.open(c, cx)))),
        (a, &|ui| ui.with(|_, cx| model.update(cx, |model, cx| model.open(a, cx)))),
    ];
    for (path, ask) in asks {
        ui.press("ctrl-o");
        assert!(ui.is_open());
        ask(&mut ui);
        until(ui.cx, "it shows", |cx| model.read_with(cx, |model, _| model.tabs().active() == Some(path)));
        ui.with(|_, _| ());
        assert!(!ui.is_open(), "{path}");
    }

    // One that cannot be opened leaves it, a submodule has nothing to do with it.
    ui.press("ctrl-o");
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&place.path("missing"), cx)));
    wait(ui.cx, 500);
    assert!(ui.is_open());
    ui.with(|_, cx| model.update(cx, |model, cx| model.open_submodule(b, a, cx)));
    assert!(ui.is_open());
    // The next profile has other repositories.
    switch(&mut ui, &model, "Work");
    assert!(!ui.is_open());
}

#[gpui_kit::test]
fn a_press_beside_the_dialog_only_loses_what_was_not_typed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _) = start(&place, &[], cx);
    let beside = point(px(20.), px(400.));
    ui.press("ctrl-o");
    ui.click("Clone");
    ui.write("https://example.com/some/project.git");
    ui.click_at(beside);
    assert!(ui.is_open(), "what was typed would be gone");
    assert_eq!(ui.find("Repository URL").value(), Some("https://example.com/some/project.git"));
    ui.click("Find");
    ui.click_at(beside);
    assert!(!ui.is_open());

    ui.click("Clone…");
    ui.click_at(beside);
    assert!(ui.is_open());
    ui.click("Find");
    ui.click_at(beside);
    assert!(!ui.is_open());
}

#[gpui_kit::test]
fn only_what_is_in_front_gets_a_terminal(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths = [place.repo("a"), place.repo("b"), place.repo("c")];
    let (mut ui, model) = start(&place, &paths.each_ref().map(String::as_str), cx);
    for name in ["b", "a"] {
        ui.click(name);
        is_read(&mut ui, &model);
    }
    let made = Rc::new(Cell::new(0));
    let of = made.clone();
    let _watching = ui.cx.update(|cx| cx.observe_new::<TerminalView>(move |_, _, _| of.set(of.get() + 1)));
    ui.press("ctrl-`");
    assert_eq!(made.get(), 1, "each starts a program");
    ui.click("b");
    assert_eq!(made.get(), 2, "it comes to the front while the terminal is open");
    ui.click("a");
    ui.press("ctrl-`");
    ui.click("c");
    ui.press("ctrl-`");
    ui.press("ctrl-`");
    assert_eq!(made.get(), 3, "and stays");
}

#[gpui_kit::test]
fn the_bell_keeps_what_went_wrong(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, _) = start(&place, &[&path], cx);
    ui.with(|_, cx| gitgud_native::app::tell_error("It did not work.", cx));
    ui.click("Notifications");
    assert!(ui.has("Delete all") && ui.has("Delete"));
    ui.press("ctrl-o");
    assert!(!ui.is_open(), "shortcuts wait until it is closed");
    ui.click("Delete");
    assert!(!ui.has("Delete"));
    ui.press("escape");
    assert_eq!(ui.focused(), ["Notifications"]);
}

fn copied(ui: &mut Ui, from: Point<Pixels>, to: Point<Pixels>) -> Option<String> {
    ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    ui.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    ui.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    ui.press("ctrl-c");
    ui.cx.read_from_clipboard().and_then(|item| item.text())
}

#[gpui_kit::test]
fn an_error_behind_the_bell_can_be_copied(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, _) = start(&place, &[&path], cx);
    ui.with(|_, cx| gitgud_native::app::tell_error("It did not work.", cx));
    ui.click("Notifications");
    let text = ui.with(|window, _| window.find("text").bounds());
    let (from, to) = (text.origin + point(px(1.), px(5.)), text.top_right() + point(px(-1.), px(5.)));
    assert_eq!(copied(&mut ui, from, to).as_deref(), Some("It did not work."));
    ui.press("escape");
    assert_eq!(ui.focused(), ["Notifications"], "it closes as before");
}

#[gpui_kit::test]
fn the_version_can_be_copied(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    until(ui.cx, "it is known", |cx| model.read_with(cx, |model, _| model.about().is_some()));
    let about = model.read_with(ui.cx, |model, _| model.about().cloned()).unwrap();
    ui.click(&format!("v{}", about.version));
    let version = ui.with(|window, _| window.find("version").bounds());
    let from = version.origin + point(px(1.), px(5.));
    let to = version.bottom_right() - point(px(1.), px(5.));
    let text = copied(&mut ui, from, to).unwrap();
    assert_eq!(text.lines().collect::<Vec<_>>(), [&format!("GitGud {}", about.version), &about.system]);
}

#[gpui_kit::test]
fn the_width_of_a_pane_is_remembered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.tab_to("Resize the left panel");
    ui.press("right");
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    until(ui.cx, "it is saved", |_| {
        core.ui_state_all().is_ok_and(|state| state.values.contains_key("gg.split.l"))
    });
}

const NONE: [&str; 0] = [];

/// Goes there, presses at once, and stays.
fn press_quickly(ui: &mut Ui, label: &str, button: MouseButton) {
    let at = ui.find(label).bounds().center();
    ui.move_to(at);
    ui.wait(100);
    ui.with(|window, cx| window.pointer_down(at, button, cx));
    ui.with(|window, cx| window.pointer_up(at, button, cx));
    ui.wait(1000);
}

/// What the tooltips say after the mouse has come to something and rests.
fn tooltips_of(ui: &mut Ui, label: &str) -> Vec<String> {
    let at = ui.find(label).bounds().center();
    ui.move_to(point(px(500.), px(400.)));
    ui.move_to(at);
    ui.wait(600);
    ui.tooltips()
}

#[gpui_kit::test]
fn no_tooltip_lies_on_what_a_press_has_opened(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    let (mut ui, model) = start(&place, &[&a, &b], cx);
    for label in ["Branch", "More actions"] {
        press_quickly(&mut ui, label, MouseButton::Left);
        assert!(ui.is_open(), "{label}");
        assert_eq!(ui.tooltips(), NONE, "{label}");
        ui.press("escape");
    }
    press_quickly(&mut ui, "a", MouseButton::Right);
    assert!(ui.is_open());
    assert_eq!(ui.tooltips(), NONE, "the menu of a tab");
    ui.press("escape");
    press_quickly(&mut ui, "a", MouseButton::Left);
    is_read(&mut ui, &model);
    assert_eq!(active(&mut ui, &model), Some(a.clone()));
    assert_eq!(ui.tooltips(), NONE, "a tab");
    for _ in 0..2 {
        assert_eq!(tooltips_of(&mut ui, "More actions"), ["More actions"]);
        assert_eq!(tooltips_of(&mut ui, "a"), [a.as_str()]);
    }
}

#[gpui_kit::test]
fn the_list_of_the_bell_has_tooltips_and_what_is_beside_it_has_none(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, _) = start(&place, &[&path], cx);
    ui.with(|_, cx| gitgud_native::app::tell_error("It did not work.", cx));
    press_quickly(&mut ui, "Notifications", MouseButton::Left);
    assert!(ui.has("Delete all"));
    assert_eq!(ui.tooltips(), NONE);
    assert_eq!(tooltips_of(&mut ui, "Fetch"), NONE, "it would lie on the list");
    assert_eq!(tooltips_of(&mut ui, "Delete all"), ["Delete all"]);
    ui.press("escape");
    assert_eq!(tooltips_of(&mut ui, "Fetch").len(), 1);
}

#[gpui_kit::test]
fn the_shortcuts_are_as_far_apart_as_on_the_web_page(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, _) = start(&place, &[&path], cx);
    ui.press("?");
    // What the browser makes of them on this screen, in its pixels.
    for (scale, row) in [(1., 26.), (1.25, 32.), (1.5, 38.), (1.75, 45.), (2., 52.)] {
        ui.scale(scale);
        let tops: Vec<f32> = ui
            .elements()
            .iter()
            .filter(|element| matches!(element.path().last(), Some(ElementId::NamedInteger(of, _)) if of == "shortcut"))
            .map(|element| f32::from(element.bounds().top()) * scale)
            .collect();
        assert_eq!(tops.len(), 13);
        // The letters of a test are so wide that some lines break.
        let apart = tops.windows(2).map(|two| two[1] - two[0]).fold(f32::MAX, f32::min);
        assert!((apart - row).abs() < 0.01, "at {scale}: {tops:?}");
    }
}

// ---- pages ----

fn show(ui: &mut Ui, model: &Entity<AppModel>, page: Page) {
    ui.with(|_, cx| model.update(cx, |model, cx| model.show_page(page, cx)));
}

fn page(ui: &mut Ui, model: &Entity<AppModel>) -> Page {
    model.read_with(ui.cx, |model, _| model.page())
}

const SETTINGS: Page = Page::Settings(SettingsTab::General);

#[gpui_kit::test]
fn settings_and_focus_come_back_with_back_and_forward(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    for next in [Page::Focus, SETTINGS, Page::Settings(SettingsTab::Ai)] {
        wait(ui.cx, 500); // places right after each other are one
        show(&mut ui, &model, next);
        assert_eq!(page(&mut ui, &model), next);
    }
    assert!(ui.has("Settings") && !ui.has("Branches"));
    wait(ui.cx, 500);
    // In the settings it works too.
    for before in [SETTINGS, Page::Focus, Page::Repositories] {
        ui.press("alt-left");
        assert_eq!(page(&mut ui, &model), before);
    }
    assert!(ui.has("Branches"));
    for after in [Page::Focus, SETTINGS, Page::Settings(SettingsTab::Ai)] {
        ui.press("alt-right");
        assert_eq!(page(&mut ui, &model), after);
    }
    // Whatever shows a repository takes the page away.
    ui.click("a");
    assert_eq!(page(&mut ui, &model), Page::Repositories);
    show(&mut ui, &model, SETTINGS);
    let home = ui.with(|window, _| window.find("home")).bounds().center();
    ui.click_at(home);
    assert_eq!((page(&mut ui, &model), active(&mut ui, &model)), (Page::Repositories, None));
}

/// Its lists and its pull requests are those of the other accounts.
#[gpui_kit::test]
fn the_next_profile_begins_with_its_repositories(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    show(&mut ui, &model, Page::Focus);
    let pull = serde_json::from_value(serde_json::json!({
        "number": 7, "title": "Seven", "state": "open", "draft": false, "body": "",
        "author": { "login": "ann", "avatar_url": null }, "source_branch": "x", "target_branch": "main",
        "url": "", "created_at": "", "updated_at": "", "labels": [],
    }));
    // It waits for a repository that is not in front, or the list would take it.
    let elsewhere = place.repo("b");
    let host = serde_json::from_value(serde_json::json!({
        "profile": "default", "provider": "github", "server": null,
        "repo": { "owner": "example", "name": "shop" }, "login": "ann",
    }));
    let jump = Jump { path: elsewhere.clone(), host: host.unwrap(), pull: pull.unwrap() };
    // It has the same repository open.
    let core = ui.with(|_, cx| model.read(cx).bridge().core().clone());
    let draft = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    let work = core.create_profile(draft).unwrap().profiles.pop().unwrap().id;
    let tabs = vec![SessionTab { path: path.clone(), alias: None, parent: None }];
    core.set_session(Session { tabs, active: Some(path.clone()) }, work.clone()).unwrap();
    ui.with(|_, cx| {
        model.update(cx, |model, cx| {
            model.show_new_pull(jump, cx);
            model.switch_profile(&work, cx);
        })
    });
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.profile_id().as_str() == work)
    });
    assert_eq!(page(&mut ui, &model), Page::Repositories);
    assert!(ui.with(|_, cx| model.update(cx, |model, _| model.take_jump(&elsewhere))).is_none());
}

#[gpui_kit::test]
fn no_tab_is_marked_on_a_page(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    let marked = |ui: &mut Ui| ui.find("a").selected();
    assert_eq!(marked(&mut ui), Some(true));
    assert!(ui.has("Fetch"));
    for page in [Page::Focus, SETTINGS] {
        show(&mut ui, &model, page);
        assert_eq!(marked(&mut ui), Some(false), "{page:?}");
        assert!(ui.with(|window, _| window.try_find("path").is_none()), "it is not seen");
    }
    show(&mut ui, &model, Page::Repositories);
    assert_eq!(marked(&mut ui), Some(true));
    assert!(ui.with(|window, _| window.try_find("path").is_some()));
}

#[gpui_kit::test]
fn ctrl_tab_does_nothing_in_the_settings(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    let (mut ui, model) = start(&place, &[&a, &b], cx);
    show(&mut ui, &model, SETTINGS);
    for key in ["ctrl-tab", "ctrl-shift-tab", "ctrl-`", "ctrl-f", "ctrl-alt-f", "alt-1", "?"] {
        ui.press(key);
        assert_eq!(page(&mut ui, &model), SETTINGS, "{key}");
        assert!(!ui.is_open(), "{key}");
    }
    assert!(!model.read_with(ui.cx, |model, _| model.is_terminal_open()));
    assert_eq!(active(&mut ui, &model), Some(b), "the one behind it");
    // On the page with the pull requests it leads to the next one.
    ui.press("escape");
    show(&mut ui, &model, Page::Focus);
    ui.press("ctrl-tab");
    assert_eq!((page(&mut ui, &model), active(&mut ui, &model)), (Page::Repositories, Some(a)));
}

#[gpui_kit::test]
fn escape_closes_the_settings(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.tab_to("a");
    show(&mut ui, &model, SETTINGS);
    assert_eq!(ui.focused(), ["Exit settings"]);
    // First what lies above it.
    ui.press("ctrl-o");
    assert!(ui.is_open());
    ui.press("escape");
    assert!(!ui.is_open());
    assert_eq!((page(&mut ui, &model), ui.focused()), (SETTINGS, vec!["Exit settings".to_owned()]));
    ui.press("escape");
    assert_eq!(page(&mut ui, &model), Page::Repositories);
    assert_eq!(ui.focused(), ["a"], "the keyboard is where it was");

    // They lie above the other page.
    show(&mut ui, &model, Page::Focus);
    show(&mut ui, &model, SETTINGS);
    ui.press("enter");
    assert_eq!(page(&mut ui, &model), Page::Focus);
    ui.press("escape");
    assert_eq!(page(&mut ui, &model), Page::Focus);
}

/// What is behind a dialog can change while it is open.
#[gpui_kit::test]
fn the_keyboard_finds_the_page_that_came_behind_a_dialog(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    let (mut ui, model) = start(&place, &[&a, &b], cx);
    ui.tab_to("a");
    let through_dialog = |ui: &mut Ui, change: &dyn Fn(&mut Ui)| {
        ui.press("ctrl-o");
        assert!(ui.is_open());
        change(ui);
        assert!(ui.is_open());
        ui.press("escape");
        assert!(!ui.is_open());
        ui.with(|_, _| ());
    };
    through_dialog(&mut ui, &|ui| show(ui, &model, SETTINGS));
    assert_eq!(ui.focused(), ["Exit settings"]);
    through_dialog(&mut ui, &|ui| ui.with(|_, cx| model.update(cx, |model, cx| model.close_settings(cx))));
    assert_eq!(ui.focused(), ["a"], "as if there had been no dialog");

    // The page that it was opened from is gone, and so is the tab before.
    show(&mut ui, &model, SETTINGS);
    through_dialog(&mut ui, &|ui| {
        ui.with(|_, cx| {
            model.update(cx, |model, cx| {
                model.close_settings(cx);
                model.close(&a, cx);
            });
        });
    });
    show(&mut ui, &model, SETTINGS);
    ui.press("escape");
    assert_eq!(page(&mut ui, &model), Page::Repositories, "keys still arrive");
}

/// With Shift it is another key, which some programs of Windows use.
#[gpui_kit::test]
fn only_escape_alone_closes_the_settings(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    show(&mut ui, &model, SETTINGS);
    for key in ["shift-escape", "ctrl-escape", "alt-escape"] {
        ui.press(key);
        assert_eq!(page(&mut ui, &model), SETTINGS, "{key}");
    }
    ui.press("escape");
    assert_eq!(page(&mut ui, &model), Page::Repositories);
}

#[gpui_kit::test]
fn focus_is_not_offered_without_repositories(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[], cx);
    show(&mut ui, &model, Page::Focus);
    assert_eq!(page(&mut ui, &model), Page::Repositories);
    assert_eq!(ui.find("Focus").disabled(), Some(true));

    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&path, cx)));
    is_read(&mut ui, &model);
    show(&mut ui, &model, Page::Focus);
    assert_eq!(page(&mut ui, &model), Page::Focus);
    ui.with(|_, cx| model.update(cx, |model, cx| model.close(&path, cx)));
    assert_eq!(page(&mut ui, &model), Page::Repositories);
    assert!(ui.has("Search repositories"));
}

#[gpui_kit::test]
fn a_repository_that_opens_slowly_does_not_take_a_page_away(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    let (mut ui, model) = start(&place, &[&a], cx);
    ui.with(|_, cx| {
        model.update(cx, |model, cx| {
            model.open(&b, cx);
            model.show_page(SETTINGS, cx);
        });
    });
    until(ui.cx, "it is open", |cx| model.read_with(cx, |model, _| model.repo(&b).is_some()));
    assert_eq!((page(&mut ui, &model), active(&mut ui, &model)), (SETTINGS, Some(a)));
}

#[gpui_kit::test]
fn the_settings_of_the_next_profile_take_the_place_of_these(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    let made = Rc::new(Cell::new(0));
    let of = made.clone();
    let _watching = ui.cx.update(|cx| cx.observe_new::<SettingsView>(move |_, _, _| of.set(of.get() + 1)));
    show(&mut ui, &model, SETTINGS);
    show(&mut ui, &model, Page::Settings(SettingsTab::Ai));
    assert_eq!(made.get(), 1);
    let before = model.read_with(ui.cx, |model, _| model.revision());
    switch(&mut ui, &model, "Work");
    assert_eq!(page(&mut ui, &model), Page::Settings(SettingsTab::Ai));
    assert_eq!(made.get(), 2, "nothing typed for one profile is saved in another");
    assert!(model.read_with(ui.cx, |model, _| model.revision()) > before);
}

#[gpui_kit::test]
fn the_wheel_moves_tabs_that_do_not_fit(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths: Vec<String> = (10..25).map(|at| place.path(&format!("repository-{at}"))).collect();
    let (mut ui, _) = start(&place, &paths.iter().map(String::as_str).collect::<Vec<_>>(), cx);
    let strip = ui.with(|window, _| window.find("tab-strip")).bounds();
    assert_eq!(ui.find("repository-24").bounds().right(), strip.right());
    ui.wheel(strip.center(), 90.);
    assert_eq!(ui.find("repository-24").bounds().right(), strip.right() + px(90.));
    ui.wheel(strip.center(), 9000.);
    assert_eq!(ui.find("repository-10").bounds().left(), strip.left());
    ui.wheel(strip.center(), -60.);
    assert_eq!(ui.find("repository-10").bounds().left(), strip.left() - px(60.));
}

/// The window gets the focus when it is first shown. Then its repository is
/// being read already; later anything can have happened elsewhere.
#[gpui_kit::test]
fn the_first_focus_does_not_read_again_what_is_being_read(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let model = place.model(cx);
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let tabs = vec![SessionTab { path: path.clone(), alias: None, parent: None }];
    core.set_session(Session { active: Some(path.clone()), tabs }, core.list_profiles().unwrap().active)
        .unwrap();
    for is_late in [false, true] {
        let of = model.clone();
        let (mut ui, _) = Ui::open_behind(cx, |window, cx| Shell::new(&of, window, cx));
        let reads = Rc::new(Cell::new(0));
        let repo = |ui: &mut Ui| model.read_with(ui.cx, |model, _| model.active().cloned());
        if is_late {
            wait(ui.cx, 1500);
        } else {
            ui.with(|_, cx| model.update(cx, |model, cx| model.start(cx)));
            until(ui.cx, "it is being read", |cx| {
                model.read_with(cx, |model, cx| {
                    model.active().is_some_and(|repo| repo.read(cx).data().status.is_some())
                })
            });
        }
        let (repo, of) = (repo(&mut ui).unwrap(), reads.clone());
        assert_eq!(repo.read_with(ui.cx, |repo, _| repo.data().graph.is_some()), is_late);
        let _hearing = ui.cx.update(|cx| {
            cx.subscribe(&repo, move |_, event: &RepoEvent, _| {
                if *event == RepoEvent::Refreshed {
                    of.set(of.get() + 1);
                }
            })
        });
        ui.with(|window, _| window.activate_window());
        until(ui.cx, "it is read", |_| reads.get() > 0);
        wait(ui.cx, 300); // so that the second one follows soon
        assert_eq!(reads.take(), 1, "the first focus, late: {is_late}");
        let window = ui.with(|window, _| window.window_handle());
        VisualTestContext::from_window(window, ui.cx).deactivate_window();
        ui.with(|window, _| window.activate_window());
        until(ui.cx, "it is read again", |_| reads.get() > 0);
        wait(ui.cx, 1000);
        assert_eq!(reads.take(), 1, "the second focus");
        ui.cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    }
}

/// Also of what did not change with the last picture.
#[gpui_kit::test]
fn a_screen_reader_keeps_the_whole_window(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, _) = start(&place, &[&path], cx);
    ui.resize(1400., 900.);
    fn names(window: &mut Window) -> Vec<String> {
        let tree: Value = serde_json::from_str(&window.debug_a11y_tree_json().unwrap()).unwrap();
        let nodes = tree["nodes"].as_object().unwrap().values();
        let mut names: Vec<_> = nodes.map(|node| node["aria"]["label"].to_string()).collect();
        names.sort();
        names
    }
    let is_whole = |ui: &mut Ui| {
        wait(ui.cx, 200);
        let told = ui.as_drawn(names);
        // With this everything is drawn again.
        ui.with(|_, _| ());
        assert_eq!(told, ui.as_drawn(names));
        assert!(["Settings", "Shortcuts", "shop"].iter().all(|name| told.contains(&format!("{name:?}"))));
    };
    let click = |ui: &mut Ui, position| {
        let (button, click_count) = (MouseButton::Left, 1);
        let down = MouseDownEvent { position, button, click_count, ..Default::default() };
        ui.send(PlatformInput::MouseDown(down), 50);
        let up = MouseUpEvent { position, button, click_count, ..Default::default() };
        ui.send(PlatformInput::MouseUp(up), 50);
    };
    click(&mut ui, point(px(700.), px(128.)));
    is_whole(&mut ui);
    let menu = ui.find("Default").bounds().center();
    click(&mut ui, menu);
    is_whole(&mut ui);
    let keystroke = Keystroke::parse("escape").unwrap();
    let down = KeyDownEvent { keystroke, is_held: false, prefer_character_input: false };
    ui.send(PlatformInput::KeyDown(down), 50);
    is_whole(&mut ui);
}
