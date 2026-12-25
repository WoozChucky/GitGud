//! The tickets of Jira and the cards of Trello, with a server of the test.

mod common;

use common::host::Host;
use common::place::{runtime, until, wait, Place};
use common::whole::{comments_fill_their_list, count, fold, shows, start, uneven_comments};
use common::Ui;
use gitgud_native::app::{self, AppModel, DraftKey, Page};
use gitgud_native::memory;
use gpui_kit::test::{ElementSnapshot, TestWindowExt as _};
use gpui_kit::{Entity, Role, TestAppContext};
use gud_ui_core::history::SettingsTab;
use gud_ui_core::notices::Facts;
use gud_ui_core::trackers::BOARD_KEY;
use gud_ui_core::Save;
use serde_json::{json, Value};

const SEARCH: &str = "/rest/api/2/search";
const PLACEHOLDER: &str = "Write a comment…";
const MOVE_ISSUE: &str = "Move the issue to this transition's target status";
const MOVE_CARD: &str = "Move the card to this list";
const BOARD: &str = "Board (the scope)";

fn ticket(key: &str, status: &str, category: &str) -> Value {
    json!({
        "key": key,
        "fields": {
            "summary": format!("Issue {key}"),
            "description": "h1. Not *Markdown*",
            "status": { "name": status, "statusCategory": { "key": category } },
            "issuetype": { "name": "Bug" },
            "project": { "key": "GUD", "name": "GitGud" },
            "assignee": null, "creator": { "displayName": "Sam" }, "labels": ["regression"],
            "created": "2026-01-01T10:00:00.000+0000", "updated": "2026-01-02T11:00:00.000+0000",
        },
        "transitions": [
            { "id": "11", "name": "Start", "to": { "name": "Doing", "statusCategory": { "key": "indeterminate" } } },
            { "id": "12", "name": "Finish", "to": { "name": "Done", "statusCategory": { "key": "done" } } },
        ],
    })
}

fn of(key: &str, what: &str) -> String {
    format!("/rest/api/2/issue/{key}{what}")
}

fn found(keys: &[&str]) -> Value {
    json!({ "issues": keys.iter().map(|key| ticket(key, "To Do", "new")).collect::<Vec<_>>() })
}

/// Jira with these tickets, none of which has comments.
fn jira(place: &Place, keys: &[&str]) -> Host {
    let host = Host::start();
    place.connected_to(&host, "jira");
    host.answers("GET", SEARCH, 200, found(keys));
    for key in keys {
        host.answers("GET", &of(key, ""), 200, ticket(key, "To Do", "new"));
        host.answers("GET", &of(key, "/comment"), 200, json!({ "comments": [] }));
    }
    host
}

fn card(id: &str, list: &str) -> Value {
    json!({
        "id": id, "name": format!("Card {id}"), "desc": "What to *do*", "closed": false, "idBoard": "b1",
        "idList": list, "dateLastActivity": "2026-01-01T00:00:00Z", "url": "https://trello.invalid/c/x",
        "labels": [], "members": [],
    })
}

/// Trello with two boards, each with a card named like it.
fn trello(place: &Place) -> Host {
    let host = Host::start();
    place.connected_to(&host, "trello");
    let boards = json!([{ "id": "b1", "name": "One" }, { "id": "b2", "name": "Two" }]);
    host.answers("GET", "/trello/members/me/boards", 200, boards);
    for (board, name, id) in [("b1", "One", "c1"), ("b2", "Two", "c2")] {
        host.answers("GET", &format!("/trello/boards/{board}"), 200, json!({ "id": board, "name": name }));
        let lists = json!([{ "id": "l1", "name": "To do" }, { "id": "l2", "name": "Done it" }]);
        host.answers("GET", &format!("/trello/boards/{board}/lists"), 200, lists);
        host.answers("GET", &format!("/trello/boards/{board}/cards"), 200, json!([card(id, "l1")]));
        host.answers("GET", &format!("/trello/cards/{id}"), 200, card(id, "l1"));
        host.answers("GET", &format!("/trello/cards/{id}/actions"), 200, json!([]));
    }
    host
}

fn window<'a>(place: &Place, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>) {
    let path = place.repo("shop");
    let (mut ui, model) = start(place, &[&path], cx);
    ui.resize(1200., 1400.);
    (ui, model)
}

/// The section is open and its list is there.
fn listed<'a>(place: &Place, section: &str, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>) {
    let (mut ui, model) = window(place, cx);
    fold(&mut ui, section, true);
    shows(&mut ui, "the list", |ui| count(ui, section).is_some());
    (ui, model)
}

/// The line of a ticket or card.
fn line(ui: &mut Ui, start: &str) -> Option<ElementSnapshot> {
    ui.elements().into_iter().find(|element| {
        element.role() == Some(Role::Button) && element.label().is_some_and(|label| label.starts_with(start))
    })
}

fn press_line(ui: &mut Ui, start: &str) {
    let at = line(ui, start).unwrap_or_else(|| panic!("{start} is not there")).bounds().center();
    ui.click_at(at);
}

fn tree(ui: &mut Ui) -> String {
    ui.with(|window, _| window.debug_a11y_tree_json()).unwrap()
}

fn errors(ui: &mut Ui) -> Vec<String> {
    ui.with(|_, cx| {
        let store = app::notices(cx);
        let items = store.read(cx).items().iter();
        items
            .filter_map(|item| match &item.facts {
                Facts::Error { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    })
}

/// What Jira was asked to find, one after the other.
fn searches(host: &Host) -> Vec<String> {
    let requests = host.requests();
    let paths = requests.iter().filter(|request| request.path.starts_with(SEARCH));
    paths.map(|request| request.path.replace("%20", " ").replace("%22", "\"").replace("%3D", "=")).collect()
}

#[gpui_kit::test]
fn enter_applies_project_and_text(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1", "GUD-2"]);
    let (mut ui, _) = listed(&place, "jira", cx);
    assert_eq!(count(&mut ui, "jira").as_deref(), Some("2"));
    ui.click("project key (e.g. GUD)");
    ui.write(" GUD ");
    wait(ui.cx, 50);
    assert_eq!(searches(&host).len(), 1, "typing asks nothing");
    ui.press("enter");
    until(ui.cx, "it is asked", |_| searches(&host).len() == 2);
    assert!(searches(&host)[1].contains("project = \"GUD\""), "{:?}", searches(&host));
    // The same once more is a way to refresh.
    ui.press("enter");
    until(ui.cx, "it is asked again", |_| searches(&host).len() == 3);
    // A toggle takes what is typed as well.
    ui.click("text in summary…");
    ui.write("crash");
    ui.click("All states");
    until(ui.cx, "the states", |_| searches(&host).len() == 4);
    let last = searches(&host).pop().unwrap();
    assert!(last.contains("crash") && last.contains("GUD") && !last.contains("statusCategory"), "{last}");
}

#[gpui_kit::test]
fn a_slow_answer_for_an_earlier_filter_is_dropped(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    let gate = host.holds(SEARCH);
    let (mut ui, _) = window(&place, cx);
    fold(&mut ui, "jira", true);
    until(ui.cx, "the first question", |_| host.count("GET", SEARCH) == 1);
    ui.click("All");
    until(ui.cx, "the second question", |_| host.count("GET", SEARCH) == 2);
    let asked: Vec<_> = host.requests().into_iter().filter(|one| one.path.starts_with(SEARCH)).collect();
    host.answers("GET", &asked[0].path, 200, found(&["OLD-1", "OLD-2"]));
    host.answers("GET", &asked[1].path, 200, found(&["ALL-1"]));
    gate.open();
    shows(&mut ui, "the list", |ui| count(ui, "jira").is_some());
    wait(ui.cx, 100);
    assert_eq!(count(&mut ui, "jira").as_deref(), Some("1"));
    assert!(line(&mut ui, "ALL-1").is_some() && line(&mut ui, "OLD-1").is_none());
}

#[gpui_kit::test]
fn the_board_is_remembered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = trello(&place);
    let (mut ui, _) = window(&place, cx);
    fold(&mut ui, "trello", true);
    shows(&mut ui, "the first board", |ui| line(ui, "Card c1").is_some());
    ui.click(BOARD);
    ui.press("down");
    ui.press("enter");
    shows(&mut ui, "the other board", |ui| line(ui, "Card c2").is_some());
    assert!(line(&mut ui, "Card c1").is_none());
    let saved = ui.with(|_, cx| memory::get(BOARD_KEY, cx));
    assert_eq!(saved, Some("b2".into()));
    assert_eq!(host.count("GET", "/trello/boards/b2/cards"), 1);
}

#[gpui_kit::test]
fn a_board_that_is_gone_gives_way_to_the_first(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = trello(&place);
    let (mut ui, _) = window(&place, cx);
    ui.with(|_, cx| memory::set(Save { key: BOARD_KEY.into(), value: "deleted".into() }, cx));
    fold(&mut ui, "trello", true);
    shows(&mut ui, "the first board", |ui| line(ui, "Card c1").is_some());
    assert_eq!(host.count("GET", "/trello/boards/deleted/cards"), 0);
    assert_eq!(ui.find(BOARD).value(), Some("One"));
}

#[gpui_kit::test]
fn without_a_board_it_says_so(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = trello(&place);
    host.answers("GET", "/trello/members/me/boards", 200, json!([]));
    let (mut ui, _) = listed(&place, "trello", cx);
    assert_eq!(count(&mut ui, "trello").as_deref(), Some("0"));
    assert!(tree(&mut ui).contains("No boards yet."));
}

#[gpui_kit::test]
fn a_task_is_moved(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    host.answers("POST", &of("GUD-1", "/transitions"), 204, Value::Null);
    let (mut ui, _) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "where it can go", |ui| ui.has("Apply"));
    ui.click(MOVE_ISSUE);
    ui.press("down");
    ui.press("enter");
    host.answers("GET", SEARCH, 200, json!({ "issues": [ticket("GUD-1", "Done", "done")] }));
    host.answers("GET", &of("GUD-1", ""), 200, ticket("GUD-1", "Done", "done"));
    ui.click("Apply");
    shows(&mut ui, "it is moved", |ui| line(ui, "GUD-1 Issue GUD-1, Done").is_some());
    let sent: Vec<_> = host.requests().into_iter().filter(|request| request.method == "POST").collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].json(), json!({ "transition": { "id": "12" } }));
    assert!(tree(&mut ui).contains("Moved GUD-1 to Done."));
    until(ui.cx, "the ticket is read again", |_| host.count("GET", &of("GUD-1", "")) == 2);
}

/// The ticket comes again with these ways to go.
fn goes_to(host: &Host, ways: &[(&str, &str, &str)]) {
    let mut ticket = ticket("GUD-1", "Doing", "indeterminate");
    let way = |(id, name, to): &(&str, &str, &str)| json!({ "id": id, "name": name, "to": { "name": to } });
    ticket["transitions"] = ways.iter().map(way).collect();
    host.answers("GET", &of("GUD-1", ""), 200, ticket);
}

fn refreshed(ui: &mut Ui, host: &Host) {
    let before = host.count("GET", &of("GUD-1", ""));
    ui.with(|window, cx| window.within("jira").click("refresh", cx));
    until(ui.cx, "the ticket is read again", |_| host.count("GET", &of("GUD-1", "")) > before);
    wait(ui.cx, 100);
}

const GONE: &str = "What you chose is not possible any more. Choose again.";

/// Else a refresh right before the press moves it to somewhere nobody chose.
#[gpui_kit::test]
fn a_choice_that_is_gone_is_not_replaced(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    host.answers("POST", &of("GUD-1", "/transitions"), 204, Value::Null);
    let (mut ui, _) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "where it can go", |ui| ui.has("Apply"));
    assert_eq!(ui.find(MOVE_ISSUE).value(), Some("Start → Doing"), "the first one, as long as nobody chose");
    ui.click(MOVE_ISSUE);
    ui.press("down");
    ui.press("enter");
    let chosen = |ui: &mut Ui| ui.find(MOVE_ISSUE).value().unwrap_or_default().to_owned();
    // It stays, at another place of the list.
    goes_to(&host, &[("31", "Stop", "To Do"), ("12", "Finish", "Done")]);
    refreshed(&mut ui, &host);
    assert_eq!(chosen(&mut ui), "Finish → Done");
    assert!(!ui.has(GONE) && ui.find("Apply").disabled() != Some(true));

    // The same number leads to somewhere else now.
    goes_to(&host, &[("31", "Stop", "To Do"), ("12", "Drop", "Rejected")]);
    refreshed(&mut ui, &host);
    for _ in 0..2 {
        assert_eq!((chosen(&mut ui).as_str(), ui.find("Apply").disabled()), ("Choose…", Some(true)));
        assert!(tree(&mut ui).contains(GONE));
        ui.click("Apply");
        refreshed(&mut ui, &host);
    }
    assert_eq!(host.count("POST", &of("GUD-1", "/transitions")), 0);

    // The keyboard begins at the first one.
    ui.click(MOVE_ISSUE);
    ui.press("enter");
    assert_eq!(chosen(&mut ui), "Stop → To Do");
    assert!(!tree(&mut ui).contains(GONE));
    // Pressed twice, but moved once: nobody chose where it goes from there.
    ui.click("Apply");
    shows(&mut ui, "it is moved", |ui| tree(ui).contains("Moved GUD-1 to To Do."));
    ui.click("Apply");
    wait(ui.cx, 200);
    assert_eq!((chosen(&mut ui).as_str(), ui.find("Apply").disabled()), ("Choose…", Some(true)));
    assert!(!tree(&mut ui).contains(GONE));
    let sent: Vec<_> = host.requests().into_iter().filter(|request| request.method == "POST").collect();
    assert_eq!(
        sent.iter().map(|sent| sent.json()).collect::<Vec<_>>(),
        [json!({ "transition": { "id": "31" } })]
    );
}

/// What the tracker has now decides, and what is being written stays.
#[gpui_kit::test]
fn a_move_that_fails_leaves_it_where_it_was(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = trello(&place);
    host.answers("PUT", "/trello/cards/c1", 500, json!({ "message": "not now" }));
    let (mut ui, _) = listed(&place, "trello", cx);
    press_line(&mut ui, "Card c1");
    shows(&mut ui, "where it can go", |ui| ui.has("Move"));
    let gate = host.holds("/trello/cards/c1");
    let before = host.count("GET", "/trello/cards/c1");
    ui.click("Move");
    until(ui.cx, "it is tried", |_| host.count("PUT", "/trello/cards/c1") == 1);
    ui.click("Move");
    wait(ui.cx, 50);
    gate.open();
    shows(&mut ui, "it is told", |ui| errors(ui).iter().any(|text| text.contains("500")));
    assert_eq!(host.count("PUT", "/trello/cards/c1"), 1, "one press, one move");
    until(ui.cx, "the card is read again", |_| host.count("GET", "/trello/cards/c1") > before);
    wait(ui.cx, 100);
    assert!(line(&mut ui, "Card c1, To do").is_some());
    assert_eq!(ui.find(MOVE_CARD).value(), Some("Done it"));
    assert_eq!(host.count("GET", "/trello/boards/b1/cards"), 1);
}

#[gpui_kit::test]
fn descriptions_are_plain_text(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let _host = jira(&place, &["GUD-1"]);
    let (mut ui, _) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "what it says", |ui| tree(ui).contains("h1. Not *Markdown*"));
    let shown = tree(&mut ui);
    assert!(shown.contains("GitGud (GUD) · To Do · unassigned · by Sam"), "{shown}");
    assert!(ui.has("Open on Jira"));
    // The same line closes it.
    press_line(&mut ui, "GUD-1");
    assert!(!ui.has("Open on Jira"));
}

#[gpui_kit::test]
fn a_ticket_that_comes_late_does_not_replace_another(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1", "GUD-2"]);
    let gate = host.holds(&of("GUD-1", ""));
    let (mut ui, _) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    until(ui.cx, "it is asked", |_| host.count("GET", &of("GUD-1", "")) == 1);
    press_line(&mut ui, "GUD-2");
    shows(&mut ui, "the second", |ui| ui.has("Open on Jira"));
    gate.open();
    wait(ui.cx, 100);
    assert_eq!(line(&mut ui, "GUD-1").unwrap().expanded(), Some(false));
    assert_eq!(line(&mut ui, "GUD-2").unwrap().expanded(), Some(true));
}

#[gpui_kit::test]
fn a_comment_that_was_not_sent_is_there_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1", "GUD-2"]);
    host.answers("POST", &of("GUD-1", "/comment"), 500, json!({}));
    let (mut ui, _) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "the field", |ui| ui.has(PLACEHOLDER));
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    ui.click("Comment");
    until(ui.cx, "it was tried", |_| host.count("POST", &of("GUD-1", "/comment")) == 1);
    shows(&mut ui, "it is told", |ui| !errors(ui).is_empty());
    press_line(&mut ui, "GUD-2");
    shows(&mut ui, "the field of the other", |ui| ui.has(PLACEHOLDER));
    assert_eq!(ui.find(PLACEHOLDER).value().unwrap_or_default(), "");
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "the text", |ui| ui.has(PLACEHOLDER) && ui.find(PLACEHOLDER).value() == Some("Mine"));

    let mine = json!({ "id": "7", "body": "Mine", "author": { "displayName": "Me" }, "created": "" });
    host.answers("POST", &of("GUD-1", "/comment"), 201, mine.clone());
    host.answers("GET", &of("GUD-1", "/comment"), 200, json!({ "comments": [mine] }));
    ui.click("Comment");
    shows(&mut ui, "it is sent", |ui| tree(ui).contains("Commented on GUD-1."));
    assert_eq!(ui.find(PLACEHOLDER).value().unwrap_or_default(), "");
    assert_eq!(host.count("POST", &of("GUD-1", "/comment")), 2);
}

/// A server can be away for a moment.
#[gpui_kit::test]
fn a_ticket_stays_when_it_cannot_be_read_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    let (mut ui, _) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "the field", |ui| ui.has(PLACEHOLDER));
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    let is_there = |ui: &mut Ui| {
        let text = ui.has(PLACEHOLDER) && ui.find(PLACEHOLDER).value() == Some("Mine");
        text && tree(ui).contains("h1. Not *Markdown*") && ui.has("Apply")
    };
    // Only the ticket is refused.
    host.answers("GET", &of("GUD-1", ""), 500, json!({ "errorMessages": ["Asleep"], "errors": {} }));
    refreshed(&mut ui, &host);
    assert!(is_there(&mut ui));
    assert!(tree(&mut ui).contains("provider error 500: Asleep"));
    // Now the list too.
    host.answers("GET", SEARCH, 500, json!({}));
    ui.with(|window, cx| window.within("jira").click("refresh", cx));
    shows(&mut ui, "the error", |ui| ui.has("Retry"));
    assert!(is_there(&mut ui));
    host.answers("GET", &of("GUD-1", ""), 200, ticket("GUD-1", "Done", "done"));
    host.answers("GET", SEARCH, 200, found(&[]));
    ui.click("Retry");
    // It says how it is now, although it is not among the open ones any more.
    shows(&mut ui, "it is done", |ui| line(ui, "GUD-1 Issue GUD-1, Done").is_some());
    assert!(is_there(&mut ui));
    let shown = tree(&mut ui);
    assert!(shown.contains("Issue GUD-1 (closed)") && !shown.contains("Asleep"), "{shown}");
}

/// They cost requests that count against a limit.
#[gpui_kit::test]
fn nothing_is_asked_by_itself(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    let (mut ui, model) = window(&place, cx);
    shows(&mut ui, "the section", |ui| ui.has("Jira"));
    wait(ui.cx, 200);
    assert_eq!(host.requests(), [], "the section is closed");
    fold(&mut ui, "jira", true);
    shows(&mut ui, "the list", |ui| count(ui, "jira").is_some());
    ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    wait(ui.cx, 200);
    assert_eq!(host.requests().len(), 1);
}

#[gpui_kit::test]
fn an_error_can_be_tried_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    host.answers("GET", SEARCH, 500, json!({}));
    let (mut ui, _) = window(&place, cx);
    fold(&mut ui, "jira", true);
    shows(&mut ui, "the error", |ui| ui.has("Retry"));
    assert_eq!(count(&mut ui, "jira"), None);
    host.answers("GET", SEARCH, 200, found(&["GUD-1"]));
    ui.click("Retry");
    shows(&mut ui, "the list", |ui| line(ui, "GUD-1").is_some());
}

/// Its button says where it leads.
///
/// The address of the site is missing, or its login was taken away while the
/// section was open.
#[gpui_kit::test]
fn connect_a_tracker_opens_the_integrations(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    gud_store::Settings::load().unwrap().change(|settings| settings.jira.site_url = None).unwrap();
    let (mut ui, model) = window(&place, cx);
    fold(&mut ui, "jira", true);
    shows(&mut ui, "it is not connected", |ui| ui.has("Connect Jira…"));
    assert_eq!((count(&mut ui, "jira"), host.requests().len()), (None, 0));
    let at = ui.with(|window, _| window.within("jira").find("connect").bounds().center());
    // After the press that opened the section.
    ui.wait(1000);
    ui.move_to(at);
    ui.wait(1000);
    assert_eq!(ui.tooltips(), ["Open Settings → Integrations"]);
    ui.click_at(at);
    let page = model.read_with(ui.cx, |model, _| model.page());
    assert_eq!(page, Page::Settings(SettingsTab::Integrations));
}

/// Waits until this profile is the one of now.
fn is_in(ui: &mut Ui, model: &Entity<AppModel>, profile: &str) {
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.profile_id().as_str() == profile)
    });
}

/// Presses the button right before or after the profile changes: nothing runs
/// between the two.
fn comment_and_switch(is_sent_first: bool, cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    let other = place.other_profile_at(&host, "jira", cx);
    host.answers("POST", &of("GUD-1", "/comment"), 201, json!({ "id": "7", "body": "Mine" }));
    let (mut ui, model) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "the field", |ui| ui.has(PLACEHOLDER));
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    let first = model.read_with(ui.cx, |model, _| model.profile_id());
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let account = runtime().block_on(async { core.jira_status(first.clone()) }).unwrap().account.unwrap();
    let key = DraftKey::on(&account, "GUD-1");
    ui.with(|window, cx| {
        if is_sent_first {
            window.within("jira").click("send", cx);
        }
        model.update(cx, |model, cx| model.switch_profile(&other, cx));
        if !is_sent_first {
            window.within("jira").click("send", cx);
        }
    });
    is_in(&mut ui, &model, &other);
    until(ui.cx, "it is over", |cx| cx.update(|cx| !app::unsent(cx).read(cx).is_sending(&key)));
    let sent = host.requests().into_iter().filter(|request| request.method == "POST").collect::<Vec<_>>();
    for request in &sent {
        assert_eq!(request.header("authorization"), Some("Bearer the-token"), "{request:?}");
    }
    assert!(sent.len() <= 1);
    // What did not arrive is not lost.
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(first.as_str(), cx)));
    is_in(&mut ui, &model, first.as_str());
    let left = ui.with(|_, cx| app::unsent(cx).read(cx).text(&key).to_string());
    assert_eq!(left, if sent.is_empty() { "Mine" } else { "" });
}

#[gpui_kit::test]
fn a_comment_goes_to_the_account_it_was_written_with(cx: &mut TestAppContext) {
    comment_and_switch(true, cx);
}

#[gpui_kit::test]
fn a_comment_after_the_profile_changed_goes_to_the_account_it_was_written_with(cx: &mut TestAppContext) {
    comment_and_switch(false, cx);
}

/// The ticket of the account before has the same key, and its answer is late.
#[gpui_kit::test]
fn a_ticket_does_not_come_into_the_next_profile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    let other = place.other_profile_at(&host, "jira", cx);
    let (mut ui, model) = listed(&place, "jira", cx);
    let gate = host.holds(&of("GUD-1", ""));
    press_line(&mut ui, "GUD-1");
    until(ui.cx, "it is asked", |_| host.count("GET", &of("GUD-1", "")) == 1);
    let lists = host.holds(SEARCH);
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&other, cx)));
    is_in(&mut ui, &model, &other);
    let path = place.path("shop");
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&path, cx)));
    fold(&mut ui, "jira", true);
    until(ui.cx, "the other account asks", |_| host.count("GET", SEARCH) == 2);
    assert!(line(&mut ui, "GUD-1").is_none(), "nothing of the account before");
    gate.open();
    wait(ui.cx, 100);
    assert!(!ui.has("Open on Jira"));
    lists.open();
    shows(&mut ui, "its own list", |ui| line(ui, "GUD-1").is_some());
    assert_eq!(line(&mut ui, "GUD-1").unwrap().expanded(), Some(false));
}

/// Those of the ticket that was open before.
#[gpui_kit::test]
fn late_comments_do_not_get_into_another_ticket(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1", "GUD-2"]);
    let says = |text: &str| json!({ "total": 1, "comments": [{ "id": "1", "body": text }] });
    host.answers("GET", &of("GUD-1", "/comment"), 200, says("Of the first"));
    host.answers("GET", &of("GUD-2", "/comment"), 200, says("Of the second"));
    let (mut ui, _) = listed(&place, "jira", cx);
    let gate = host.holds(&of("GUD-1", "/comment"));
    press_line(&mut ui, "GUD-1");
    until(ui.cx, "they are asked for", |_| host.count("GET", &of("GUD-1", "/comment")) == 1);
    press_line(&mut ui, "GUD-2");
    shows(&mut ui, "its comments", |ui| tree(ui).contains("Of the second"));
    gate.open();
    wait(ui.cx, 100);
    assert!(!tree(&mut ui).contains("Of the first"));
}

/// What somebody chose and did not send yet is not theirs to lose.
#[gpui_kit::test]
fn a_choice_stays_when_the_ticket_is_read_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    let (mut ui, _) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "the ticket", |ui| ui.has(MOVE_ISSUE));
    let before = ui.find(MOVE_ISSUE).value().map(str::to_owned);
    ui.click(MOVE_ISSUE);
    ui.press("down");
    ui.press("enter");
    let chosen = ui.find(MOVE_ISSUE).value().map(str::to_owned);
    assert_ne!(chosen, before);
    let mut changed = ticket("GUD-1", "To Do", "new");
    changed["transitions"].as_array_mut().unwrap().reverse();
    host.answers("GET", &of("GUD-1", ""), 200, changed);
    refreshed(&mut ui, &host);
    assert_eq!(ui.find(MOVE_ISSUE).value().map(str::to_owned), chosen);
}

#[gpui_kit::test]
fn a_ticket_that_comes_twice_is_there_twice(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let _host = jira(&place, &["GUD-1", "GUD-1", "GUD-2"]);
    let (mut ui, _) = listed(&place, "jira", cx);
    let lines = |ui: &mut Ui| {
        let all = ui.elements().into_iter();
        all.filter(|one| one.label().is_some_and(|label| label.starts_with("GUD-1 "))).count()
    };
    assert_eq!(lines(&mut ui), 2);
    // Only the one that was pressed opens.
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "the ticket", |ui| ui.has(PLACEHOLDER));
    assert_eq!(tree(&mut ui).matches("Not *Markdown*").count(), 1);
}

/// The next account can have another ticket with the same key.
#[gpui_kit::test]
fn the_tickets_go_with_their_account(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    let (mut ui, model) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "the field", |ui| ui.has(PLACEHOLDER));
    let gate = host.holds(SEARCH);
    gud_store::Settings::load().unwrap().vault().set_token("jira", "new-token").unwrap();
    ui.with(|_, cx| model.update(cx, |model, cx| model.accounts_changed(cx)));
    until(ui.cx, "the new account asks", |_| host.count("GET", SEARCH) == 2);
    assert!(line(&mut ui, "GUD-1").is_none() && !ui.has(PLACEHOLDER));
    gate.open();
    shows(&mut ui, "its own list", |ui| line(ui, "GUD-1").is_some());
    assert!(!ui.has(PLACEHOLDER), "only a press opens one");
}

/// An error says nothing about who is logged in.
#[gpui_kit::test]
fn a_card_stays_when_the_boards_cannot_be_read(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = trello(&place);
    let (mut ui, _) = listed(&place, "trello", cx);
    press_line(&mut ui, "Card c1");
    shows(&mut ui, "the field", |ui| ui.has(PLACEHOLDER));
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    host.answers("GET", "/trello/members/me/boards", 500, json!({}));
    ui.with(|window, cx| window.within("trello").click("refresh", cx));
    shows(&mut ui, "the error", |ui| ui.has("Retry"));
    assert_eq!(ui.find(PLACEHOLDER).value(), Some("Mine"));
}

#[gpui_kit::test]
fn the_field_covers_no_comment_of_a_ticket(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = jira(&place, &["GUD-1"]);
    let says = |(id, body): (u64, _)| json!({ "id": id.to_string(), "body": body, "author": { "displayName": "Linus" } });
    let comments = json!({ "total": 3, "comments": uneven_comments().map(says) });
    host.answers("GET", &of("GUD-1", "/comment"), 200, comments);
    let (mut ui, _) = listed(&place, "jira", cx);
    press_line(&mut ui, "GUD-1");
    shows(&mut ui, "its comments", |ui| tree(ui).contains("The end"));
    comments_fill_their_list(700., &mut ui);
}
