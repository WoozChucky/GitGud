//! The issues of a repository, in the sidebar and in their dialog, with a
//! server of the test.

mod common;

use common::host::Host;
use common::place::{git, runtime, until, wait, Place};
use common::whole::{comments_fill_their_list, count, fold, shows, start, uneven_comments};
use common::Ui;
use gitgud_native::app::{self, AppModel, DraftKey};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Entity, Role, TestAppContext};
use gud_ui_core::notices::Facts;
use serde_json::{json, Value};

/// Lists are read there, and all else below the repository.
const LIST: &str = "/api/graphql";
const SEARCH: &str = "Search issues";
const PLACEHOLDER: &str = "Write a comment…";

fn issue(number: u64, title: &str) -> Value {
    json!({
        "number": number, "title": title, "state": "OPEN", "body": "It **fails**.",
        "user": { "__typename": "User", "login": "ana", "avatar_url": "" },
        "labels": { "nodes": [] }, "assignees": { "nodes": [] },
        "html_url": format!("https://github.invalid/example/shop/issues/{number}"),
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
    })
}

fn lists(host: &Host, issues: &[Value]) {
    host.answers("POST", LIST, 200, json!({ "data": { "repository": { "list": { "nodes": issues } } } }));
}

fn comments_of(number: u64) -> String {
    format!("/api/v3/repos/example/shop/issues/{number}/comments")
}

fn comment(id: u64, body: &str) -> Value {
    json!({ "id": id, "body": body, "created_at": "2026-01-02T00:00:00Z", "user": { "login": "bob", "avatar_url": "" } })
}

/// The section is open and its list is there.
fn listed<'a>(place: &Place, path: &str, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>) {
    let (mut ui, model) = start(place, &[path], cx);
    ui.resize(1000., 1400.);
    fold(&mut ui, "issues", true);
    shows(&mut ui, "the issues", |ui| count(ui, "issues").is_some());
    (ui, model)
}

fn has(ui: &mut Ui, number: u64) -> bool {
    let start = format!("#{number} ");
    ui.elements().iter().any(|element| {
        element.role() == Some(Role::Button) && element.label().is_some_and(|label| label.starts_with(&start))
    })
}

fn dialogs(ui: &mut Ui) -> usize {
    ui.with(|window, _| window.find_all_by_role(Role::Dialog).len())
}

fn tree(ui: &mut Ui) -> String {
    ui.with(|window, _| window.debug_a11y_tree_json()).unwrap()
}

fn errors(ui: &mut Ui) -> Vec<String> {
    ui.with(|_, cx| {
        let store = app::notices(cx);
        let items = store.read(cx).items().iter();
        items
            .filter_map(
                |item| if let Facts::Error { text } = &item.facts { Some(text.clone()) } else { None },
            )
            .collect()
    })
}

#[gpui_kit::test]
fn issues_are_found_by_all_that_is_shown(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let mut labelled = issue(12, "Crash when opening");
    labelled["labels"] = json!({ "nodes": [{ "name": "needs help", "color": "ff0000" }] });
    let mut assigned = issue(30, "Slow list");
    assigned["assignees"] = json!({ "nodes": [{ "login": "carla", "avatar_url": "" }] });
    assigned["user"]["login"] = json!("dora");
    lists(&host, &[labelled, assigned]);
    let (mut ui, _) = listed(&place, &path, cx);
    assert!(has(&mut ui, 12) && has(&mut ui, 30));
    let mut search = |text: &str, found: [bool; 2]| {
        ui.click(SEARCH);
        ui.press("ctrl-a");
        ui.write(text);
        assert_eq!([has(&mut ui, 12), has(&mut ui, 30)], found, "{text}");
    };
    search("#12", [true, false]);
    search("opening", [true, false]);
    search("help", [true, false]);
    search("carla", [false, true]);
    search("DORA", [false, true]);
    search("nobody", [false, false]);
    assert!(tree(&mut ui).contains("No matches"));

    // The text stays when others are listed.
    let mut closed = issue(7, "Nobody saw it");
    closed["state"] = json!("CLOSED");
    lists(&host, &[closed]);
    ui.click("Closed");
    shows(&mut ui, "the closed one", |ui| has(ui, 7));
    assert_eq!(ui.find(SEARCH).value(), Some("nobody"));
    let asked = host.requests().pop().unwrap().json();
    assert!(asked["query"].as_str().unwrap().contains("CLOSED"));
}

#[gpui_kit::test]
fn the_list_says_when_there_are_more_than_100(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let many: Vec<_> = (1..=100).map(|number| issue(number, "One of many")).collect();
    lists(&host, &many);
    let (mut ui, _) = listed(&place, &path, cx);
    assert_eq!(count(&mut ui, "issues").as_deref(), Some("100"));
    let limited = "Only the 100 most recently updated are listed.";
    assert!(tree(&mut ui).contains(limited));
    lists(&host, &many[..99]);
    ui.click("Refresh the list");
    shows(&mut ui, "one less", |ui| count(ui, "issues").as_deref() == Some("99"));
    assert!(!tree(&mut ui).contains(limited));
}

#[gpui_kit::test]
fn bitbucket_has_no_issues(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "bitbucket");
    let (mut ui, _) = start(&place, &[&path], cx);
    fold(&mut ui, "pulls", true);
    wait(ui.cx, 200);
    assert!(ui.with(|window, _| window.try_find("head:issues")).is_none());
}

#[gpui_kit::test]
fn azure_has_work_items(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "azure-devops");
    let below = |what: &str| format!("/azure/example/project/_apis/wit/{what}");
    let types = json!({ "value": [{
        "name": "Bug", "states": [{ "name": "Active", "category": "InProgress" }], "fields": [],
    }] });
    host.answers("GET", &below("workitemtypes"), 200, types);
    host.answers("POST", &below("wiql"), 200, json!({ "workItems": [{ "id": 41 }] }));
    let fields = json!({
        "System.Title": "A bug", "System.State": "Active", "System.WorkItemType": "Bug",
        "System.CreatedBy": { "displayName": "Ana" }, "System.CreatedDate": "2026-01-01T00:00:00Z",
        "System.ChangedDate": "2026-01-01T00:00:00Z", "System.Description": "<p>It fails</p>",
    });
    host.answers("POST", &below("workitemsbatch"), 200, json!({ "value": [{ "id": 41, "fields": fields }] }));
    let (mut ui, _) = listed(&place, &path, cx);
    assert!(has(&mut ui, 41), "{:?}", host.requests());
    ui.click("#41 A bug");
    let shown = tree(&mut ui);
    assert!(shown.contains("Bug · Active") && ui.has("Open on Azure DevOps"), "{shown}");
}

#[gpui_kit::test]
fn a_comment_that_was_not_sent_is_there_again(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    lists(&host, &[issue(12, "One"), issue(13, "Two")]);
    host.answers("GET", &comments_of(12), 200, json!([comment(1, "First")]));
    host.answers("GET", &comments_of(13), 200, json!([]));
    host.answers("POST", &comments_of(12), 500, json!({ "message": "not now" }));
    let (mut ui, _) = listed(&place, &path, cx);
    ui.click("#12 One");
    shows(&mut ui, "the comments", |ui| tree(ui).contains("First"));
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    ui.press("escape");
    assert_eq!(dialogs(&mut ui), 0);
    ui.click("#13 Two");
    assert_eq!(ui.find(PLACEHOLDER).value().unwrap_or_default(), "", "that is about another one");
    ui.press("escape");
    ui.click("#12 One");
    assert_eq!(ui.find(PLACEHOLDER).value(), Some("Mine"));
    ui.click("Comment");
    until(ui.cx, "it was tried", |_| host.count("POST", &comments_of(12)) == 1);
    shows(&mut ui, "it is told", |ui| errors(ui).iter().any(|text| text.contains("not now")));
    assert_eq!(ui.find(PLACEHOLDER).value(), Some("Mine"));

    host.answers("POST", &comments_of(12), 201, comment(2, "Mine"));
    host.answers("GET", &comments_of(12), 200, json!([comment(1, "First"), comment(2, "Mine")]));
    ui.click("Comment");
    shows(&mut ui, "it is sent", |ui| ui.find(PLACEHOLDER).value().unwrap_or_default().is_empty());
    until(ui.cx, "the comments are read again", |_| host.count("GET", &comments_of(12)) >= 3);
    assert_eq!(host.count("POST", &comments_of(12)), 2);
}

/// The dialog opens with the keyboard on its text.
#[gpui_kit::test]
fn an_issue_scrolls_by_keyboard(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let mut long = issue(12, "One");
    long["body"] = json!("A line.\n\n".repeat(100));
    lists(&host, &[long]);
    host.answers("GET", &comments_of(12), 200, json!([]));
    let (mut ui, _) = listed(&place, &path, cx);
    ui.resize(1000., 700.);
    ui.click("#12 One");
    until(ui.cx, "the comments", |_| host.count("GET", &comments_of(12)) == 1);
    wait(ui.cx, 100);
    let top = |ui: &mut Ui| f32::from(ui.find(PLACEHOLDER).bounds().top());
    let mut moves = |key: &str| {
        let before = top(&mut ui);
        ui.press(key);
        before - top(&mut ui)
    };
    assert_eq!((moves("down"), moves("down"), moves("up")), (40., 40., -40.));
    let page = moves("pagedown");
    assert!(page > 200., "{page}");
    assert_eq!((moves("space"), moves("shift-space"), moves("pageup")), (page, -page, -page));
    let end = moves("end");
    assert!(end > page, "{end}");
    assert_eq!(moves("home"), -40. - end);
    // Whoever writes moves the cursor with them.
    moves("end");
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    let before = top(&mut ui);
    for key in ["home", "up", "pageup", "shift-space"] {
        ui.press(key);
        assert_eq!(top(&mut ui), before, "{key}");
    }
}

#[gpui_kit::test]
fn an_issue_becomes_a_branch(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    lists(&host, &[issue(12, "Größe is *wrong*")]);
    host.answers("GET", &comments_of(12), 200, json!([]));
    let (mut ui, _) = listed(&place, &path, cx);
    ui.click("#12 Größe is *wrong*");
    ui.with(|window, cx| window.within("dialog").click("branch", cx));
    shows(&mut ui, "the form", |ui| ui.has("Create"));
    assert_eq!(dialogs(&mut ui), 1, "the issue is out of the way");
    ui.click("Create");
    until(ui.cx, "the branch", |_| git(&path, &["branch", "--show-current"]).trim() == "12-große-is-wrong");
}

#[gpui_kit::test]
fn news_reach_the_dialog_and_leave_what_is_written(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    lists(&host, &[issue(12, "One")]);
    host.answers("GET", &comments_of(12), 200, json!([]));
    let (mut ui, model) = listed(&place, &path, cx);
    ui.click("#12 One");
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    let mut changed = issue(12, "One");
    changed["body"] = json!("Now it works");
    lists(&host, &[changed]);
    host.answers("GET", &comments_of(12), 200, json!([comment(1, "Late")]));
    let poll = |ui: &mut Ui| ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    poll(&mut ui);
    shows(&mut ui, "the news", |ui| {
        let tree = tree(ui);
        tree.contains("Now it works") && tree.contains("Late")
    });
    assert_eq!(ui.find(PLACEHOLDER).value(), Some("Mine"));

    // Without an answer everything stays.
    host.answers("POST", LIST, 500, json!({}));
    let asked = host.count("POST", LIST);
    poll(&mut ui);
    until(ui.cx, "it is asked", |_| host.count("POST", LIST) > asked);
    wait(ui.cx, 100);
    assert_eq!((dialogs(&mut ui), count(&mut ui, "issues").as_deref()), (1, Some("1")));
}

/// Waits until the other profile is there and what was sent from the first is over.
fn switches(ui: &mut Ui, model: &Entity<AppModel>, to: &str) {
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.profile_id().as_str() == to)
    });
}

/// Presses the button right before or after the profile changes: nothing runs
/// between the two.
fn send_and_switch(is_sent_first: bool, cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let other = place.other_profile_at(&host, "github", cx);
    lists(&host, &[issue(12, "One")]);
    host.answers("GET", &comments_of(12), 200, json!([]));
    host.answers("POST", &comments_of(12), 201, comment(2, "Mine"));
    let (mut ui, model) = listed(&place, &path, cx);
    let first = model.read_with(ui.cx, |model, _| model.profile_id());
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let status = runtime().block_on(core.integrations_status(first.clone(), path)).unwrap();
    let key = DraftKey::at(&status.host.unwrap(), "issue 12");
    ui.click("#12 One");
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    ui.with(|window, cx| {
        if is_sent_first {
            window.within("dialog").click("send", cx);
        }
        model.update(cx, |model, cx| model.switch_profile(&other, cx));
        if !is_sent_first {
            window.within("dialog").click("send", cx);
        }
    });
    switches(&mut ui, &model, &other);
    until(ui.cx, "it is over", |cx| cx.update(|cx| !app::unsent(cx).read(cx).is_sending(&key)));
    let sent =
        host.requests().into_iter().filter(|one| one.method == "POST" && one.path.contains("comments"));
    let sent: Vec<_> = sent.collect();
    assert!(sent.len() <= 1, "{sent:?}");
    assert!(sent.iter().all(|one| one.header("authorization") == Some("Bearer the-token")), "{sent:?}");
    shows(&mut ui, "the dialog belongs to the other profile", |ui| dialogs(ui) == 0);

    // What did not arrive is there again in its own profile.
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(first.as_str(), cx)));
    switches(&mut ui, &model, first.as_str());
    let left = ui.with(|_, cx| app::unsent(cx).read(cx).text(&key).to_string());
    assert_eq!(left, if sent.is_empty() { "Mine" } else { "" });
}

#[gpui_kit::test]
fn sending_and_switching_the_account_does_not_send_to_the_other(cx: &mut TestAppContext) {
    send_and_switch(true, cx);
}

#[gpui_kit::test]
fn switching_the_account_and_sending_does_not_send_to_the_other(cx: &mut TestAppContext) {
    send_and_switch(false, cx);
}

/// It arrives although its dialog is gone, and is not offered again.
#[gpui_kit::test]
fn a_comment_on_its_way_survives_another_profile(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let other = place.other_profile_at(&host, "github", cx);
    lists(&host, &[issue(12, "One")]);
    host.answers("GET", &comments_of(12), 200, json!([]));
    host.answers("POST", &comments_of(12), 201, comment(2, "Mine"));
    let (mut ui, model) = listed(&place, &path, cx);
    let first = model.read_with(ui.cx, |model, _| model.profile_id());
    ui.click("#12 One");
    shows(&mut ui, "the comments", |ui| host.count("GET", &comments_of(12)) == 1 && ui.has("Comment"));
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    let gate = host.holds(&comments_of(12));
    ui.click("Comment");
    until(ui.cx, "it is on its way", |_| host.count("POST", &comments_of(12)) == 1);
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&other, cx)));
    switches(&mut ui, &model, &other);
    shows(&mut ui, "the dialog is gone", |ui| dialogs(ui) == 0);
    gate.open();
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(first.as_str(), cx)));
    switches(&mut ui, &model, first.as_str());
    fold(&mut ui, "issues", true);
    shows(&mut ui, "the issues", |ui| has(ui, 12));
    ui.click("#12 One");
    shows(&mut ui, "nothing is left to send", |ui| {
        ui.find(PLACEHOLDER).value().unwrap_or_default().is_empty()
    });
    assert_eq!(host.count("POST", &comments_of(12)), 1);
}

/// Another repository, whose issue has the same number.
#[gpui_kit::test]
fn the_dialog_closes_when_origin_is_another_repository(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    lists(&host, &[issue(12, "One")]);
    host.answers("GET", &comments_of(12), 200, json!([]));
    let (mut ui, model) = listed(&place, &path, cx);
    let poll = |ui: &mut Ui| ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    ui.click("#12 One");
    poll(&mut ui);
    until(ui.cx, "it was asked again", |_| host.count("POST", LIST) == 2);
    wait(ui.cx, 50);
    assert_eq!(dialogs(&mut ui), 1);
    let origin = git(&path, &["remote", "get-url", "origin"]);
    git(&path, &["remote", "set-url", "origin", &origin.replace("shop", "other")]);
    poll(&mut ui);
    shows(&mut ui, "it is closed", |ui| dialogs(ui) == 0);
    assert!(!host.requests().iter().any(|one| one.path.contains("other/issues/12")));
}

/// Codeberg asks for open and closed ones at different addresses.
fn cb_list(state: &str) -> String {
    format!("/codeberg/repos/example/shop/issues?type=issues&state={state}&sort=recentupdate&limit=50&page=1")
}

fn cb_issue(number: u64, title: &str, state: &str) -> Value {
    json!({
        "number": number, "title": title, "state": state, "body": "", "user": { "login": "ana" },
        "labels": [], "assignees": [], "html_url": format!("https://codeberg.invalid/{number}"),
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
    })
}

/// The list has only open ones, so it vanishes from there.
#[gpui_kit::test]
fn an_issue_that_somebody_closes_says_so(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "codeberg");
    host.answers(
        "GET",
        &cb_list("open"),
        200,
        json!([cb_issue(12, "One", "open"), cb_issue(13, "Two", "open")]),
    );
    host.answers("GET", "/codeberg/repos/example/shop/issues/12/comments", 200, json!([]));
    let (mut ui, model) = listed(&place, &path, cx);
    assert!(has(&mut ui, 12), "{:?}", host.requests());
    let poll = |ui: &mut Ui| ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    let is_closed = |ui: &mut Ui| tree(ui).contains("Status: Closed");
    ui.click("#12 One");
    ui.click(PLACEHOLDER);
    ui.write("Mine");
    assert!(tree(&mut ui).contains("Status: Open"));

    // Only not listed any more: nobody can say why.
    host.answers("GET", &cb_list("open"), 200, json!([cb_issue(13, "Two", "open")]));
    host.answers("GET", &cb_list("closed"), 200, json!([]));
    poll(&mut ui);
    until(ui.cx, "it is looked for", |_| host.count("GET", &cb_list("closed")) == 1);
    wait(ui.cx, 50);
    assert!(!is_closed(&mut ui) && dialogs(&mut ui) == 1);

    host.answers("GET", &cb_list("closed"), 200, json!([cb_issue(12, "One", "closed")]));
    poll(&mut ui);
    shows(&mut ui, "it is closed", is_closed);
    shows(&mut ui, "it is told", |ui| tree(ui).contains("#12 was closed meanwhile."));
    assert_eq!(ui.find(PLACEHOLDER).value(), Some("Mine"));
    // It is known now, and not asked for again.
    let asked = host.count("GET", &cb_list("closed"));
    poll(&mut ui);
    until(ui.cx, "it is asked again", |_| host.count("GET", &cb_list("open")) >= 4);
    wait(ui.cx, 50);
    assert_eq!(host.count("GET", &cb_list("closed")), asked);
    assert!(is_closed(&mut ui));

    host.answers("GET", &cb_list("open"), 200, json!([cb_issue(12, "One", "open")]));
    poll(&mut ui);
    shows(&mut ui, "it is open again", |ui| !is_closed(ui));
}

/// The answer about what became of it can be older than the next list.
#[gpui_kit::test]
fn an_old_search_does_not_close_an_issue(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "codeberg");
    host.answers("GET", &cb_list("open"), 200, json!([cb_issue(12, "One", "open")]));
    host.answers("GET", "/codeberg/repos/example/shop/issues/12/comments", 200, json!([]));
    let (mut ui, model) = listed(&place, &path, cx);
    let poll = |ui: &mut Ui| ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    ui.click("#12 One");
    let gate = host.holds(&cb_list("closed"));
    host.answers("GET", &cb_list("closed"), 200, json!([cb_issue(12, "One", "closed")]));
    host.answers("GET", &cb_list("open"), 200, json!([]));
    poll(&mut ui);
    until(ui.cx, "it is looked for", |_| host.count("GET", &cb_list("closed")) == 1);
    host.answers("GET", &cb_list("open"), 200, json!([cb_issue(12, "Open again", "open")]));
    poll(&mut ui);
    shows(&mut ui, "the next list", |ui| tree(ui).contains("Open again"));
    gate.open();
    wait(ui.cx, 100);
    assert!(tree(&mut ui).contains("Status: Open"));
}

/// The same the other way round.
#[gpui_kit::test]
fn an_issue_that_somebody_opens_again_says_so(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "codeberg");
    host.answers("GET", &cb_list("open"), 200, json!([]));
    host.answers("GET", &cb_list("closed"), 200, json!([cb_issue(7, "Old", "closed")]));
    host.answers("GET", "/codeberg/repos/example/shop/issues/7/comments", 200, json!([]));
    let (mut ui, model) = listed(&place, &path, cx);
    ui.click("Closed");
    shows(&mut ui, "the closed ones", |ui| has(ui, 7));
    ui.click("#7 Old");
    assert!(tree(&mut ui).contains("Status: Closed"));
    host.answers("GET", &cb_list("open"), 200, json!([cb_issue(7, "Old", "open")]));
    host.answers("GET", &cb_list("closed"), 200, json!([]));
    ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    shows(&mut ui, "it is told", |ui| tree(ui).contains("#7 was opened again meanwhile."));
    assert!(tree(&mut ui).contains("Status: Open"));
}

/// The comments of the one that was open before come late.
#[gpui_kit::test]
fn late_comments_do_not_get_into_another_issue(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    lists(&host, &[issue(12, "One"), issue(13, "Two")]);
    host.answers("GET", &comments_of(12), 200, json!([comment(1, "Of the first")]));
    host.answers("GET", &comments_of(13), 200, json!([comment(2, "Of the second")]));
    let (mut ui, _) = listed(&place, &path, cx);
    let gate = host.holds(&comments_of(12));
    ui.click("#12 One");
    until(ui.cx, "it is asked", |_| host.count("GET", &comments_of(12)) == 1);
    ui.press("escape");
    ui.click("#13 Two");
    shows(&mut ui, "its comments", |ui| tree(ui).contains("Of the second"));
    gate.open();
    wait(ui.cx, 100);
    assert!(!tree(&mut ui).contains("Of the first"));
}

#[gpui_kit::test]
fn the_field_covers_no_comment_of_an_issue(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    lists(&host, &[issue(12, "One")]);
    host.answers("GET", &comments_of(12), 200, json!(uneven_comments().map(|(id, body)| comment(id, &body))));
    let (mut ui, _) = listed(&place, &path, cx);
    ui.click("#12 One");
    shows(&mut ui, "the comments", |ui| tree(ui).contains("The end"));
    comments_fill_their_list(1400., &mut ui);
}

/// An answer to the choice before the last one.
#[gpui_kit::test]
fn a_late_list_does_not_replace_the_one_that_was_chosen(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "codeberg");
    host.answers("GET", &cb_list("open"), 200, json!([cb_issue(12, "One", "open")]));
    host.answers("GET", &cb_list("closed"), 200, json!([cb_issue(7, "Old", "closed")]));
    let (mut ui, _) = listed(&place, &path, cx);
    let gate = host.holds(&cb_list("closed"));
    ui.click("Closed");
    until(ui.cx, "it is asked", |_| host.count("GET", &cb_list("closed")) == 1);
    ui.click("Open");
    shows(&mut ui, "the open ones", |ui| has(ui, 12));
    gate.open();
    wait(ui.cx, 100);
    assert!(has(&mut ui, 12) && !has(&mut ui, 7));
}

/// Nothing of the account before stays, not even while the new list is read.
#[gpui_kit::test]
fn the_list_is_empty_after_the_account_changed(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let other = place.other_profile_at(&host, "github", cx);
    lists(&host, &[issue(12, "Secret")]);
    let (mut ui, model) = listed(&place, &path, cx);
    let gate = host.holds(LIST);
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&other, cx)));
    switches(&mut ui, &model, &other);
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&path, cx)));
    fold(&mut ui, "issues", true);
    until(ui.cx, "the other account asks", |_| {
        host.requests()
            .iter()
            .any(|one| one.path == LIST && one.header("authorization") != Some("Bearer the-token"))
    });
    assert!(!has(&mut ui, 12) && !tree(&mut ui).contains("Secret"));
    lists(&host, &[issue(13, "Of the other")]);
    gate.open();
    shows(&mut ui, "the new list", |ui| has(ui, 13));
}

#[gpui_kit::test]
fn an_issue_that_comes_twice_is_there_twice(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    lists(&host, &[issue(12, "One"), issue(12, "One"), issue(13, "Two")]);
    let (mut ui, _) = listed(&place, &path, cx);
    let all = ui.elements().into_iter();
    assert_eq!(all.filter(|one| one.label().is_some_and(|label| label.starts_with("#12 "))).count(), 2);
}
