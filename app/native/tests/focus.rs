//! The pull requests of all open repositories.

mod common;

use common::host::Host;
use common::place::{git, until, wait, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::app::{AppModel, Page};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext};
use serde_json::{json, Value};

fn pull(number: u64, title: &str, day: u8) -> Value {
    let time = format!("2026-01-{day:02}T00:00:00Z");
    json!({
        "number": number, "title": title, "state": "open", "draft": number == 2, "body": "",
        "user": { "login": "ana", "avatar_url": "" },
        "head": { "ref": "topic" }, "base": { "ref": "main" },
        "html_url": "https://github.invalid/1", "created_at": time, "updated_at": time,
    })
}

fn list(name: &str) -> String {
    format!("/api/v3/repos/example/{name}/pulls")
}

/// Two repositories at the host, each with one pull request.
fn two(place: &Place, host: &Host) -> [String; 2] {
    place.connected_to(host, "github");
    let [shop, tools] = ["shop", "tools"].map(|name| {
        let path = place.repo(name);
        git(&path, &["remote", "add", "origin", &host.url(&format!("/example/{name}.git"))]);
        path
    });
    host.answers("GET", &list("shop"), 200, json!([pull(1, "In the shop", 1)]));
    host.answers("GET", &list("tools"), 200, json!([pull(2, "Of the tools", 2)]));
    [shop, tools]
}

fn show(ui: &mut Ui, model: &Entity<AppModel>, page: Page) {
    ui.with(|_, cx| model.update(cx, |model, cx| model.show_page(page, cx)));
}

/// The names of the rows, from the top.
fn rows(ui: &mut Ui) -> Vec<String> {
    let names = ui.elements().into_iter().filter(|one| one.role() == Some(gpui_kit::Role::Button));
    names.filter_map(|one| one.label().filter(|name| name.contains(" #")).map(str::to_owned)).collect()
}

fn poll(ui: &mut Ui, model: &Entity<AppModel>) {
    ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
}

const SHOP: &str = "shop #1 In the shop";
const TOOLS: &str = "tools #2 Of the tools";

#[gpui_kit::test]
fn all_open_repositories_are_asked(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, tools] = two(&place, &host);
    let (mut ui, model) = start(&place, &[&shop, &tools], cx);
    ui.click("Focus");
    shows(&mut ui, "both", |ui| rows(ui).len() == 2);
    assert_eq!(rows(&mut ui), [TOOLS, SHOP], "the latest first");
    assert!(host.requests().iter().all(|one| one.path.contains("per_page=25")), "{:?}", host.requests());
    // Something else that changes is no reason to ask again.
    let asked = host.requests().len();
    ui.with(|_, cx| model.update(cx, |_, cx| cx.notify()));
    wait(ui.cx, 100);
    assert_eq!(host.requests().len(), asked);

    // None is no error.
    host.answers("GET", &list("shop"), 200, json!([]));
    host.answers("GET", &list("tools"), 200, json!([]));
    let refresh = ui.with(|window, _| window.find("refresh").bounds().center());
    ui.click_at(refresh);
    shows(&mut ui, "there is none", |ui| ui.has("No Open pull requests in your open repositories."));
}

#[gpui_kit::test]
fn what_could_not_be_read_is_said_above_the_list(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, _] = two(&place, &host);
    let nowhere = place.repo("nowhere");
    let (mut ui, model) = start(&place, &[&shop, &nowhere], cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "the one that can be read", |ui| rows(ui) == [SHOP]);
    let note = "nowhere: origin is not on a supported host or a configured self-hosted server";
    let (note, row) = (ui.find(note).bounds(), ui.find(SHOP).bounds());
    assert!(note.bottom() <= row.top(), "{note:?} {row:?}");
}

#[gpui_kit::test]
fn a_quiet_look_that_fails_keeps_the_list(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, tools] = two(&place, &host);
    let (mut ui, model) = start(&place, &[&shop, &tools], cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "both", |ui| rows(ui).len() == 2);
    host.answers("GET", &list("shop"), 500, json!({ "message": "not now" }));
    host.answers("GET", &list("tools"), 200, json!([pull(3, "New", 3)]));
    let gate = host.holds(&list("tools"));
    poll(&mut ui, &model);
    until(ui.cx, "it is asked", |_| host.count("GET", &list("tools")) == 2);
    assert_eq!(rows(&mut ui), [TOOLS, SHOP], "it stays meanwhile");
    gate.open();
    shows(&mut ui, "the new one", |ui| ui.has("tools #3 New"));
    assert_eq!(rows(&mut ui), ["tools #3 New", SHOP], "nobody knows better");

    // Nobody asks while the page is not there. It shows the same at once when
    // it comes back, and looks again.
    show(&mut ui, &model, Page::Repositories);
    let asked = host.count("GET", &list("tools"));
    poll(&mut ui, &model);
    wait(ui.cx, 100);
    assert_eq!(host.count("GET", &list("tools")), asked);
    show(&mut ui, &model, Page::Focus);
    assert_eq!(rows(&mut ui), ["tools #3 New", SHOP]);
    until(ui.cx, "it is asked", |_| host.count("GET", &list("tools")) == asked + 1);
}

#[gpui_kit::test]
fn what_another_account_had_is_not_shown(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, tools] = two(&place, &host);
    let (mut ui, model) = start(&place, &[&shop, &tools], cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "both", |ui| rows(ui).len() == 2);
    let gate = host.holds(&list("shop"));
    ui.with(|_, cx| model.update(cx, |model, cx| model.accounts_changed(cx)));
    assert_eq!(rows(&mut ui), [""; 0]);
    gate.open();
    shows(&mut ui, "both again", |ui| rows(ui).len() == 2);
}

#[gpui_kit::test]
fn a_click_opens_the_repository_and_the_pull_request(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, tools] = two(&place, &host);
    let (mut ui, model) = start(&place, &[&shop, &tools], cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "both", |ui| rows(ui).len() == 2);
    ui.click(SHOP);
    shows(&mut ui, "it is open there", |ui| ui.has("#1 In the shop"));
    assert_eq!(ui.find("#1 In the shop").expanded(), Some(true));
    model.read_with(ui.cx, |model, cx| {
        assert_eq!(model.page(), Page::Repositories);
        assert_eq!(model.active().unwrap().read(cx).path(), shop);
    });
}

#[gpui_kit::test]
fn a_tab_that_is_closed_takes_its_pull_requests_along(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, tools] = two(&place, &host);
    let (mut ui, model) = start(&place, &[&shop, &tools], cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "both", |ui| rows(ui).len() == 2);
    let gate = host.holds(&list("tools"));
    ui.with(|_, cx| model.update(cx, |model, cx| model.close(&shop, cx)));
    show(&mut ui, &model, Page::Focus);
    assert_eq!(rows(&mut ui), [TOOLS], "without waiting for anybody");
    gate.open();
    wait(ui.cx, 200);
    assert_eq!(rows(&mut ui), [TOOLS]);
}

#[gpui_kit::test]
fn only_the_rows_in_view_are_drawn(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    place.connected_to(&host, "github");
    let paths = (0..8).map(|at| {
        let path = place.repo(&format!("r{at}"));
        git(&path, &["remote", "add", "origin", &host.url(&format!("/example/r{at}.git"))]);
        let pulls: Vec<_> = (1..=25).map(|number| pull(number, "One of many", 1)).collect();
        host.answers("GET", &list(&format!("r{at}")), 200, json!(pulls));
        path
    });
    let paths: Vec<_> = paths.collect();
    let (mut ui, model) = start(&place, &paths.iter().map(String::as_str).collect::<Vec<_>>(), cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "the first", |ui| ui.has("r0 #25 One of many"));
    let drawn = rows(&mut ui).len();
    assert!(drawn < 60, "{drawn} of 200");
    let at = ui.with(|window, _| window.find("focus-view").bounds());
    ui.wheel(at.center(), -100_000.);
    assert!(ui.has("r7 #1 One of many"), "{:?}", rows(&mut ui));
}

#[gpui_kit::test]
fn a_repository_whose_folder_is_gone_is_not_asked(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, _] = two(&place, &host);
    let (mut ui, model) = start(&place, &[&shop, "C:/not/there"], cx);
    until(ui.cx, "it is missed", |cx| {
        model.read_with(cx, |model, _| model.tabs().is_missing("C:/not/there"))
    });
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "the other one", |ui| ui.has(SHOP));
    let said = ui.elements().into_iter().filter_map(|one| one.label().map(str::to_owned));
    assert_eq!(said.filter(|text| text.starts_with("there:")).collect::<Vec<_>>(), Vec::<String>::new());
}

#[gpui_kit::test]
fn an_answer_can_have_the_same_twice(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, tools] = two(&place, &host);
    host.answers("GET", &list("tools"), 200, json!([pull(2, "Of the tools", 2), pull(2, "Of the tools", 2)]));
    let (mut ui, model) = start(&place, &[&shop, &tools], cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "all", |ui| rows(ui) == [TOOLS, TOOLS, SHOP]);
}

/// A look that nobody waits for moves nothing away from who reads it.
#[gpui_kit::test]
fn what_is_read_stays_where_it_is(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, _] = two(&place, &host);
    let mut many: Vec<_> = (1..=25).map(|number| pull(number, "One of many", 1)).collect();
    host.answers("GET", &list("shop"), 200, json!(many));
    let (mut ui, model) = start(&place, &[&shop], cx);
    ui.resize(1000., 400.);
    show(&mut ui, &model, Page::Focus);
    // The core puts the highest number first.
    shows(&mut ui, "all", |ui| ui.has("shop #25 One of many"));
    assert!(ui.find("shop #25 One of many").visible(), "it begins at the top");
    let at = ui.find("shop #25 One of many").bounds().center();
    ui.wheel(at, -100.);
    ui.with(|_, _| ());
    let (before, name) = (rows(&mut ui), "shop #15 One of many");
    let place = ui.find(name).bounds();
    let asked = host.count("GET", &list("shop"));
    many.extend([pull(30, "New", 2), pull(31, "New", 2), pull(24, "Changed", 3)]);
    many.retain(|one| one["title"] == "Changed" || one["number"] != 24);
    host.answers("GET", &list("shop"), 200, json!(many));
    poll(&mut ui, &model);
    until(ui.cx, "it is asked", |_| host.count("GET", &list("shop")) > asked);
    shows(&mut ui, "the new list", |ui| rows(ui) != before || ui.has("shop #24 Changed"));
    assert_eq!(ui.find(name).bounds(), place);
}

#[gpui_kit::test]
fn folders_with_the_same_name_are_told_apart(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    place.connected_to(&host, "github");
    let [one, two] = ["one/shop", "two/shop"].map(|name| place.repo(name));
    let (mut ui, model) = start(&place, &[&one, &two], cx);
    show(&mut ui, &model, Page::Focus);
    let notes = |ui: &mut Ui| {
        let all = ui.elements().into_iter().filter_map(|one| one.label().map(str::to_owned));
        all.filter_map(|text| text.split_once("shop: ").map(|(folder, _)| folder.to_owned()))
            .collect::<Vec<_>>()
    };
    shows(&mut ui, "why there is none", |ui| notes(ui) == ["one/", "two/"]);

    // One of them has an answer, and later the other one.
    for (path, name) in [(&one, "shop"), (&two, "tools")] {
        git(path, &["remote", "add", "origin", &host.url(&format!("/example/{name}.git"))]);
    }
    host.answers("GET", &list("shop"), 200, json!([pull(1, "First", 1)]));
    host.answers("GET", &list("tools"), 200, json!([pull(2, "Second", 2)]));
    poll(&mut ui, &model);
    let both = ["two/shop #2 Second", "one/shop #1 First"];
    shows(&mut ui, "both", |ui| rows(ui) == both);
    host.answers("GET", &list("shop"), 200, json!([]));
    host.answers("GET", &list("tools"), 500, json!({ "message": "not now" }));
    poll(&mut ui, &model);
    shows(&mut ui, "what is known of the other", |ui| rows(ui) == ["two/shop #2 Second"]);
}

#[gpui_kit::test]
fn another_state_begins_without_the_last_rows(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, tools] = two(&place, &host);
    let (mut ui, model) = start(&place, &[&shop, &tools], cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "both", |ui| rows(ui).len() == 2);
    let mut closed = pull(3, "Over", 3);
    closed["state"] = "CLOSED".into();
    (closed["head_name"], closed["base_name"]) = ("topic".into(), "main".into());
    closed["labels"] = json!({ "nodes": [] });
    let answer = json!({ "data": { "repository": { "list": { "nodes": [closed] } } } });
    host.answers("POST", "/api/graphql", 200, answer);
    let gate = host.holds("/api/graphql");
    ui.click("Closed");
    assert_eq!(rows(&mut ui), [""; 0], "those are open");
    gate.open();
    shows(&mut ui, "the others", |ui| rows(ui).len() == 2);
}

#[gpui_kit::test]
fn nobody_is_told_that_a_quiet_look_failed(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, tools] = two(&place, &host);
    let other = place.other_profile_at(&host, "github", cx);
    let (mut ui, model) = start(&place, &[&shop, &tools], cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "both", |ui| rows(ui).len() == 2);
    let labels = |ui: &mut Ui| {
        ui.elements().iter().filter_map(|one| one.label().map(str::to_owned)).collect::<Vec<_>>()
    };
    let before = labels(&mut ui);
    // The core refuses all of it.
    model.read_with(ui.cx, |model, _| model.bridge().core().clone()).switch_profile(other).unwrap();
    poll(&mut ui, &model);
    wait(ui.cx, 300);
    assert_eq!(labels(&mut ui), before);
}

#[gpui_kit::test]
fn coming_back_looks_again(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let [shop, tools] = two(&place, &host);
    let (mut ui, model) = start(&place, &[&shop, &tools], cx);
    show(&mut ui, &model, Page::Focus);
    shows(&mut ui, "both", |ui| rows(ui).len() == 2);
    let asked = host.count("GET", &list("tools"));
    show(&mut ui, &model, Page::Repositories);
    wait(ui.cx, 50);
    show(&mut ui, &model, Page::Focus);
    until(ui.cx, "it is asked", |_| host.count("GET", &list("tools")) > asked);
    // One of them is a draft.
    let said = [TOOLS, SHOP].map(|name| ui.described(name).unwrap());
    assert!(said[0].starts_with("draft · ana · ") && said[1].starts_with("ana · "), "{said:?}");
}
