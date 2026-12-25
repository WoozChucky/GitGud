//! The pull requests of a repository, in the sidebar.

mod common;

use common::host::Host;
use common::place::{git, runtime, until, wait, Place};
use common::whole::{comments_fill_their_list, count, fold, is_read, shows, start, uneven_comments};
use common::Ui;
use gitgud_native::app::{self, unsent, AppModel, DraftKey};
use gitgud_native::settings;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use gud_integrations::{PrState, PullRequest, UserRef};
use gud_store::{Session, SessionTab, Settings};
use gud_ui_core::hosting::Jump;
use gud_ui_core::notices::Facts;
use gud_ui_core::repo::Scope;
use serde_json::{json, Value};

const PULLS: &str = "/api/v3/repos/example/shop/pulls";
const ONE: &str = "/api/v3/repos/example/shop/pulls/1";
const SEARCH: &str = "Search pull requests";

/// As GitHub writes one.
fn pull(number: u64, title: &str) -> Value {
    json!({
        "number": number, "title": title, "state": "open", "draft": false, "body": "",
        "user": { "login": "ana", "avatar_url": "" },
        "head": { "ref": "topic", "sha": "aaa" }, "base": { "ref": "main" },
        "html_url": format!("https://github.invalid/example/shop/pull/{number}"),
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
    })
}

/// The same as GitGud keeps it.
fn known(number: u64, title: &str) -> PullRequest {
    PullRequest {
        number,
        title: title.into(),
        state: PrState::Open,
        author: UserRef { login: "ana".into(), avatar_url: None },
        source_branch: "topic".into(),
        target_branch: "main".into(),
        draft: false,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        url: format!("https://github.invalid/example/shop/pull/{number}"),
        labels: Vec::new(),
        body: String::new(),
        head_commit: Some("aaa".into()),
    }
}

/// The names of the lines, from the top.
fn rows(ui: &mut Ui) -> Vec<String> {
    let names = ui.elements().into_iter().filter(|one| one.expanded().is_some());
    names.filter_map(|one| one.label().filter(|name| name.starts_with('#')).map(str::to_owned)).collect()
}

fn is_open(ui: &mut Ui, row: &str) -> bool {
    ui.find(row).expanded() == Some(true)
}

/// A window with the section open and this list in it.
fn listed<'a>(
    place: &Place,
    host: &Host,
    list: Value,
    cx: &'a mut TestAppContext,
) -> (Ui<'a>, Entity<AppModel>, String) {
    let path = place.repo_at(host, "github");
    let number = list.as_array().map_or(0, Vec::len).to_string();
    host.answers("GET", PULLS, 200, list);
    let (mut ui, model) = start(place, &[&path], cx);
    fold(&mut ui, "pulls", true);
    shows(&mut ui, "the list", |ui| count(ui, "pulls") == Some(number.clone()));
    (ui, model, path)
}

#[gpui_kit::test]
fn pull_requests_are_listed_by_state(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "gitlab");
    let list = "/api/v4/projects/example%2Fshop/merge_requests";
    let answer = |state: &str, number: u64, title: &str| {
        let request = json!([{
            "iid": number, "title": title, "state": state, "author": { "username": "ana", "avatar_url": "" },
            "source_branch": "topic", "target_branch": "main", "web_url": "https://gitlab.invalid/1",
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
        }]);
        let query = "per_page=50&order_by=updated_at&sort=desc";
        host.answers("GET", &format!("{list}?state={state}&{query}"), 200, request);
    };
    answer("opened", 1, "Open one");
    answer("merged", 2, "Merged one");
    answer("closed", 3, "Closed one");
    let (mut ui, _) = start(&place, &[&path], cx);
    fold(&mut ui, "pulls", true);
    shows(&mut ui, "those that are open", |ui| ui.has("#1 Open one"));
    ui.click("#1 Open one");
    assert!(is_open(&mut ui, "#1 Open one"));
    ui.click("Merged");
    assert!(!ui.has("#1 Open one"), "it is not one of these");
    shows(&mut ui, "those that are merged", |ui| ui.has("#2 Merged one"));
    assert_eq!(rows(&mut ui), ["#2 Merged one"]);
    ui.click("Closed");
    shows(&mut ui, "those that are closed", |ui| ui.has("#3 Closed one"));
    assert_eq!(rows(&mut ui), ["#3 Closed one"]);
}

#[gpui_kit::test]
fn they_are_found_by_number_title_and_author(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut other = pull(27, "Second thing");
    other["user"]["login"] = "Bruno".into();
    let (mut ui, ..) = listed(&place, &host, json!([pull(12, "First thing"), other]), cx);
    let (first, second) = ("#12 First thing", "#27 Second thing");
    let look = |ui: &mut Ui, words: &str| {
        ui.click(SEARCH);
        ui.press("ctrl-a");
        ui.write(words);
        rows(ui)
    };
    assert_eq!(look(&mut ui, "#12"), [first]);
    assert_eq!(look(&mut ui, "SECOND"), [second]);
    assert_eq!(look(&mut ui, "bruno"), [second]);
    assert_eq!(look(&mut ui, "thing"), [first, second]);
    // The open one stays, with what may be written in it.
    ui.click(first);
    assert_eq!(look(&mut ui, "second"), [first, second]);
    ui.click(first);
    assert_eq!(rows(&mut ui), [second]);
    assert_eq!(look(&mut ui, "nothing"), Vec::<String>::new());
    assert!(ui.has("No matches"));
}

#[gpui_kit::test]
fn each_state_without_a_list_says_what_to_do(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let connected = place.repo_at(&host, "github");
    host.answers("GET", PULLS, 500, json!({ "message": "not now" }));
    let nowhere = place.repo("nowhere");
    let unknown = place.repo("unknown");
    git(&unknown, &["remote", "add", "origin", "https://codeberg.org/example/shop.git"]);
    let (mut ui, model) = start(&place, &[&nowhere, &unknown, &connected], cx);

    fold(&mut ui, "pulls", true);
    shows(&mut ui, "what went wrong", |ui| ui.has("Couldn't load"));
    host.answers("GET", PULLS, 200, json!([]));
    ui.click("Retry");
    shows(&mut ui, "there is none", |ui| ui.has("No Open pull requests."));

    let show = |ui: &mut Ui, path: &str| {
        ui.with(|_, cx| model.update(cx, |model, cx| model.open(path, cx)));
        fold(ui, "pulls", true);
    };
    show(&mut ui, &nowhere);
    shows(&mut ui, "no host", |ui| ui.has("No hosting remote"));
    show(&mut ui, &unknown);
    shows(&mut ui, "no account", |ui| ui.has("Connect Codeberg"));
    assert_eq!(ui.has("Connect Codeberg…"), settings::IS_THERE);
}

#[gpui_kit::test]
fn an_answer_of_the_last_state_does_not_count(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    host.answers("GET", PULLS, 200, json!([pull(1, "Open one")]));
    let gate = host.holds(PULLS);
    let (mut ui, _) = start(&place, &[&path], cx);
    fold(&mut ui, "pulls", true);
    until(ui.cx, "it is asked", |_| host.count("GET", PULLS) == 1);
    // GitHub is asked for these at another address, which has no answer here.
    ui.click("Merged");
    shows(&mut ui, "that has failed", |ui| ui.has("Couldn't load"));
    gate.open();
    wait(ui.cx, 200);
    assert_eq!(rows(&mut ui), Vec::<String>::new());
    assert!(ui.has("Couldn't load"));
}

#[gpui_kit::test]
fn the_card_comes_after_300_ms_and_goes_with_the_list(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut one = pull(1, "One");
    one["body"] = "What it is about".into();
    let (mut ui, model, _) = listed(&place, &host, json!([one]), cx);
    let hover = |ui: &mut Ui| {
        let at = ui.find("#1 One").bounds().center();
        ui.move_to(at);
    };
    // It is named after the pull request alone, its row after the number too.
    let is_there = |ui: &mut Ui| ui.has("One");
    hover(&mut ui);
    ui.wait(290);
    assert!(!is_there(&mut ui), "too early");
    ui.wait(20);
    assert!(is_there(&mut ui));
    host.answers("GET", PULLS, 200, json!([]));
    ui.with(|_, cx| model.update(cx, |model, cx| model.accounts_changed(cx)));
    shows(&mut ui, "another list", |ui| count(ui, "pulls").as_deref() == Some("0"));
    assert!(!is_there(&mut ui));
}

/// What the core says about the host of a repository now.
fn origin(ui: &mut Ui, model: &Entity<AppModel>, path: &str) -> gud_app::hosting::Host {
    let (core, profile) =
        model.read_with(ui.cx, |model, _| (model.bridge().core().clone(), model.profile_id()));
    runtime().block_on(core.integrations_status(profile, path.into())).unwrap().host.unwrap()
}

#[gpui_kit::test]
fn a_jump_opens_the_pull_request_once_also_when_it_is_not_in_the_list(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let list: Vec<_> = (1..=50).map(|number| pull(number, "In the list")).collect();
    let (mut ui, model, path) = listed(&place, &host, json!(list), cx);
    let there = origin(&mut ui, &model, &path);
    let jump = |ui: &mut Ui, pull: PullRequest| {
        let jump = Jump { path: path.clone(), host: there.clone(), pull };
        ui.with(|_, cx| model.update(cx, |model, cx| model.jump_to_pull(jump, cx)));
    };
    jump(&mut ui, known(99, "Elsewhere"));
    shows(&mut ui, "the one that is not listed", |ui| ui.has("#99 Elsewhere"));
    assert!(is_open(&mut ui, "#99 Elsewhere"));
    assert_eq!(rows(&mut ui).first().map(String::as_str), Some("#99 Elsewhere"));
    ui.click("#99 Elsewhere");
    assert!(!ui.has("#99 Elsewhere"));
    ui.with(|_, cx| model.update(cx, |_, cx| cx.notify()));
    wait(ui.cx, 50);
    assert!(!ui.has("#99 Elsewhere"), "it was led there once");

    // One far down comes into view.
    jump(&mut ui, known(48, "In the list"));
    shows(&mut ui, "it is open", |ui| is_open(ui, "#48 In the list"));
    ui.with(|window, _| window.refresh());
    let (row, height) = (ui.find("#48 In the list").bounds(), 700.);
    assert!(row.top().to_f64() > 0. && row.bottom().to_f64() < height, "{row:?}");
}

// ---- one of them ----

const MERGE: &str = "/api/v3/repos/example/shop/pulls/1/merge";
const REVIEWS: &str = "/api/v3/repos/example/shop/pulls/1/reviews";
const COMMENTS: &str = "/api/v3/repos/example/shop/issues/1/comments";
/// Where the others of its stack are.
const BELOW: &str =
    "/api/v3/repos/example/shop/pulls?state=all&head=example%3Amain&sort=updated&direction=desc&per_page=100";
const ON_TOP: &str =
    "/api/v3/repos/example/shop/pulls?state=all&base=topic&sort=created&direction=asc&per_page=100";
const REVIEW: &str = "Write a review…";
const COMMENT: &str = "Write a comment…";

fn review(state: &str, body: &str) -> Value {
    json!({
        "id": 7, "state": state, "body": body, "user": { "login": "bruno", "avatar_url": "" },
        "submitted_at": "2026-01-01T00:00:00Z",
    })
}

fn comment(id: u64, body: &str) -> Value {
    json!({
        "id": id, "body": body, "user": { "login": "bruno", "avatar_url": "" },
        "created_at": "2026-01-01T00:00:00Z",
    })
}

/// All that GitHub is asked about the first one. After its list, whose answer
/// would do for the stack too.
fn answers_parts(host: &Host) {
    host.answers("GET", "/api/v3/repos/example/shop/pulls/1", 200, pull(1, "One"));
    host.answers("GET", REVIEWS, 200, json!([]));
    host.answers("GET", COMMENTS, 200, json!([]));
    host.answers("GET", BELOW, 200, json!([]));
    host.answers("GET", ON_TOP, 200, json!([]));
}

/// The first one is open, and all of it has come.
fn detailed<'a>(
    place: &Place,
    host: &Host,
    cx: &'a mut TestAppContext,
) -> (Ui<'a>, Entity<AppModel>, String) {
    let (mut ui, model, path) = listed(place, host, json!([pull(1, "One")]), cx);
    answers_parts(host);
    ui.resize(1400., 1600.);
    ui.click("#1 One");
    shows(&mut ui, "its parts", |ui| ui.has("No reviews yet.") && ui.has(REVIEW));
    until(ui.cx, "its comments", |_| host.count("GET", COMMENTS) == 1);
    wait(ui.cx, 50);
    (ui, model, path)
}

/// Another profile with the same repository and an account of its own. The
/// window has not opened yet.
fn other_profile(place: &Place, host: &Host, path: &str, cx: &mut TestAppContext) -> String {
    let other = place.other_profile_at(host, "github", cx);
    let core = place.model(cx).read_with(cx, |model, _| model.bridge().core().clone());
    let first = core.list_profiles().unwrap().active;
    core.switch_profile(other.clone()).unwrap();
    let tab = SessionTab { path: path.into(), alias: None, parent: None };
    core.set_session(Session { active: Some(path.into()), tabs: vec![tab] }, other.clone()).unwrap();
    core.switch_profile(first).unwrap();
    other
}

fn switch(ui: &mut Ui, model: &Entity<AppModel>, to: &str) {
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(to, cx)));
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.active().is_some())
    });
    is_read(ui, model);
}

fn last_error(ui: &mut Ui) -> Option<String> {
    ui.with(|_, cx| match &app::notices(cx).read(cx).items().first()?.facts {
        Facts::Error { text } => Some(text.clone()),
        _ => None,
    })
}

fn press(ui: &mut Ui, id: &'static str) {
    let at = ui.with(|window, _| window.find(id).bounds().center());
    ui.click_at(at);
}

fn names(ui: &mut Ui) -> Vec<String> {
    ui.elements().iter().filter_map(|one| one.label().map(str::to_owned)).collect()
}

fn is_reviewed(ui: &mut Ui, state: &str) -> bool {
    names(ui).iter().any(|name| name.starts_with(&format!("{state} · bruno")))
}

fn is_disabled(ui: &mut Ui, button: &str) -> bool {
    ui.find(button).disabled() == Some(true)
}

fn value(ui: &mut Ui, field: &str) -> String {
    ui.find(field).value().unwrap_or_default().to_owned()
}

/// How often something was written there.
fn written(host: &Host) -> Vec<String> {
    let requests = host.requests().into_iter().filter(|request| request.method != "GET");
    requests.filter(|request| !request.path.contains("graphql")).map(|request| request.line()).collect()
}

#[gpui_kit::test]
fn only_what_the_host_can_do_is_offered(cx: &mut TestAppContext) {
    let time = "2026-01-01T00:00:00Z";
    let gitlab = json!([{
        "iid": 1, "title": "One", "state": "opened", "author": { "username": "ana", "avatar_url": "" },
        "source_branch": "topic", "target_branch": "main", "web_url": "https://gitlab.invalid/1",
        "created_at": time, "updated_at": time,
    }]);
    let bitbucket = json!({ "values": [{
        "id": 1, "title": "One", "state": "OPEN", "author": { "display_name": "ana", "links": {} },
        "source": { "branch": { "name": "topic" } }, "destination": { "branch": { "name": "main" } },
        "links": { "html": { "href": "https://bitbucket.org/example/shop/1" } },
        "created_on": time, "updated_on": time,
    }] });
    let azure = json!({ "value": [{
        "pullRequestId": 1, "title": "One", "status": "active",
        "createdBy": { "displayName": "ana", "uniqueName": "ana" },
        "sourceRefName": "refs/heads/topic", "targetRefName": "refs/heads/main",
        "creationDate": time,
    }] });
    for (provider, list, answer, open_on, url, can_rebase, has_reviews, has_stack) in [
        (
            "github",
            PULLS,
            json!([pull(1, "One")]),
            "Open on GitHub",
            "https://github.invalid/example/shop/pull/1",
            true,
            true,
            true,
        ),
        (
            "gitlab",
            "/api/v4/projects/example%2Fshop/merge_requests",
            gitlab,
            "Open on GitLab",
            "https://gitlab.invalid/1",
            false,
            false,
            false,
        ),
        (
            "bitbucket",
            "/bitbucket/repositories/example/shop/pullrequests",
            bitbucket,
            "Open on Bitbucket",
            "https://bitbucket.org/example/shop/1",
            true,
            false,
            false,
        ),
        (
            "azure-devops",
            "/azure/example/project/_apis/git/repositories/shop/pullrequests",
            azure,
            "Open on Azure DevOps",
            "/azure/example/project/_git/shop/pullrequest/1",
            true,
            false,
            false,
        ),
        (
            "codeberg",
            "/codeberg/repos/example/shop/pulls",
            json!([pull(1, "One")]),
            "Open on Codeberg",
            "https://github.invalid/example/shop/pull/1",
            true,
            true,
            false,
        ),
    ] {
        let (place, host) = (Place::new(cx), Host::start());
        let path = place.repo_at(&host, provider);
        host.answers("GET", list, 200, answer);
        let (mut ui, _) = start(&place, &[&path], cx);
        ui.resize(1400., 1600.);
        fold(&mut ui, "pulls", true);
        shows(&mut ui, provider, |ui| ui.has("#1 One"));
        ui.click("#1 One");
        shows(&mut ui, provider, |ui| ui.has(open_on));
        ui.click(open_on);
        let url = if url.starts_with('/') { host.url(url) } else { url.to_owned() };
        assert_eq!(ui.opened(), [url], "{provider}");
        assert!(ui.has("Merge"), "{provider}");
        assert_eq!(ui.has(REVIEW) || ui.has("Reviews"), has_reviews, "{provider}");
        assert_eq!(ui.has("Stack"), has_stack, "{provider}");
        ui.click("Merge strategy");
        assert!(ui.has("Squash"), "{provider}");
        assert_eq!(ui.has("Rebase"), can_rebase, "{provider}");
        ui.press("escape");
    }
}

#[gpui_kit::test]
fn merging_asks_and_reloads_list_and_repository(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, _, path) = detailed(&place, &host, cx);
    host.answers("PUT", MERGE, 200, json!({ "merged": true }));
    ui.click("Merge");
    assert!(ui.is_open(), "it asks");
    ui.press("escape");
    wait(ui.cx, 50);
    assert_eq!(written(&host), Vec::<String>::new());
    assert_eq!(ui.focused().last().map(String::as_str), Some("Merge"), "the keyboard is where it was");
    ui.double_click("merge");
    if ui.is_open() {
        ui.press("escape");
    }
    assert!(!ui.is_open(), "two clicks are no more than one question");
    wait(ui.cx, 50);
    assert_eq!(written(&host), Vec::<String>::new());

    ui.click("Merge strategy");
    ui.click("Squash");
    ui.click("Merge");
    assert!(ui.has("Merge PR #1 \"One\"?\nThis will squash and merge it on GitHub."), "{:?}", names(&mut ui));
    host.answers("GET", PULLS, 200, json!([]));
    let gate = host.holds(MERGE);
    ui.press("enter");
    until(ui.cx, "it is sent", |_| host.count("PUT", MERGE) == 1);
    // Once is enough.
    ui.click("Merge");
    assert!(!ui.is_open());
    // Something new in the repository, as after a fetch.
    git(&path, &["branch", "from-elsewhere"]);
    gate.open();
    shows(&mut ui, "it is not in the list any more", |ui| count(ui, "pulls").as_deref() == Some("0"));
    assert!(!ui.has("Merge"));
    shows(&mut ui, "the repository is read", |ui| ui.has("from-elsewhere"));
    ui.press("tab");
    assert_eq!(ui.focused().last().map(String::as_str), Some("Open"), "the keyboard goes on from here");
    assert_eq!(written(&host), [format!("PUT {MERGE}")]);
    let sent = host.requests().into_iter().find(|request| request.method == "PUT").unwrap();
    assert_eq!(sent.json()["merge_method"], "squash");
}

#[gpui_kit::test]
fn a_merge_that_waits_is_said_to_be_queued(cx: &mut TestAppContext) {
    const LIST: &str = "/bitbucket/repositories/example/shop/pullrequests";
    const NUMBER_ONE: &str = "/bitbucket/repositories/example/shop/pullrequests/1";
    const MERGE: &str = "/bitbucket/repositories/example/shop/pullrequests/1/merge";
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "bitbucket");
    let one = |title: &str| {
        json!({
            "id": 1, "title": title, "state": "OPEN", "author": { "display_name": "ana", "links": {} },
            "source": { "branch": { "name": "topic" }, "commit": { "hash": "aaa" } },
            "destination": { "branch": { "name": "main" } },
            "links": { "html": { "href": "https://bitbucket.org/example/shop/1" } },
            "created_on": "2026-01-01T00:00:00Z", "updated_on": "2026-01-01T00:00:00Z",
        })
    };
    host.answers("GET", LIST, 200, json!({ "values": [one("One")] }));
    host.answers("GET", NUMBER_ONE, 200, one("One"));
    host.answers("POST", MERGE, 202, json!({}));
    let (mut ui, _) = start(&place, &[&path], cx);
    ui.resize(1400., 1600.);
    fold(&mut ui, "pulls", true);
    shows(&mut ui, "the list", |ui| ui.has("#1 One"));
    ui.click("#1 One");
    shows(&mut ui, "its card", |ui| ui.has("Merge"));
    let gate = host.holds(MERGE);
    ui.click("Merge");
    ui.press("enter");
    until(ui.cx, "it is sent", |_| host.count("POST", MERGE) == 1);
    host.answers("GET", NUMBER_ONE, 200, one("One, in the queue"));
    gate.open();
    shows(&mut ui, "that it waits", |ui| ui.has("PR #1 is queued and not merged yet."));
    shows(&mut ui, "how it is now", |ui| ui.has("#1 One, in the queue"));
    assert!(is_open(&mut ui, "#1 One, in the queue") && ui.has("Merge"));
    assert_eq!(host.count("GET", LIST), 1);
}

/// Only with the keyboard, from the button to what comes after.
#[gpui_kit::test]
fn the_keyboard_goes_on_after_a_merge(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, ..) = detailed(&place, &host, cx);
    host.answers("PUT", MERGE, 405, json!({ "message": "not mergeable" }));
    ui.click("Merge strategy");
    ui.press("escape");
    let has_it = |ui: &mut Ui| ui.focused().last().cloned();
    ui.press("tab");
    assert_eq!(has_it(&mut ui).as_deref(), Some("Merge"));
    for (tries, status) in [(1, 405), (2, 200)] {
        let gate = host.holds(MERGE);
        ui.press("enter");
        assert!(ui.is_open(), "it asks");
        ui.press("enter");
        until(ui.cx, "it is sent", |_| host.count("PUT", MERGE) == tries);
        wait(ui.cx, 50);
        assert_eq!(has_it(&mut ui).as_deref(), Some("Merge"), "while it is sent");
        ui.press("enter");
        assert!(!ui.is_open(), "once is enough");
        if status == 200 {
            host.answers("GET", PULLS, 200, json!([]));
        }
        gate.open();
        if status == 405 {
            shows(&mut ui, "why not", |ui| last_error(ui).is_some());
            assert_eq!(has_it(&mut ui).as_deref(), Some("Merge"), "it can be tried again");
            host.answers("PUT", MERGE, 200, json!({ "merged": true }));
        }
    }
    shows(&mut ui, "it is not in the list any more", |ui| count(ui, "pulls").as_deref() == Some("0"));
    ui.press("tab");
    assert_eq!(has_it(&mut ui).as_deref(), Some("Open"), "the keyboard goes on from here");
}

#[gpui_kit::test]
fn the_keyboard_stays_on_what_sends_a_review_or_a_comment(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, ..) = detailed(&place, &host, cx);
    // The other button with this name is below, for a comment without a review.
    let buttons = ["approve", "request-changes", "review-comment", "send"];
    for (id, name) in buttons.into_iter().zip(["Approve", "Request changes", "Comment", "Comment"]) {
        let (field, at) = if id == "send" { (COMMENT, COMMENTS) } else { (REVIEW, REVIEWS) };
        let answer = if id == "send" { comment(3, "Text") } else { review("COMMENTED", "Text") };
        host.answers("POST", at, 200, answer);
        ui.click(field);
        ui.write("Text");
        let before = host.count("POST", at);
        let gate = host.holds(at);
        press(&mut ui, id);
        until(ui.cx, "it is sent", |_| host.count("POST", at) == before + 1);
        let state = |ui: &mut Ui| {
            let has_it = ui.with(|window, _| window.find(id).try_focused()) == Ok(Some(true));
            (has_it, ui.with(|window, _| window.find(id).disabled()) == Some(true))
        };
        assert_eq!(state(&mut ui), (true, true), "{id} while it is sent");
        ui.press("enter");
        gate.open();
        shows(&mut ui, "it has arrived", |ui| value(ui, field).is_empty());
        wait(ui.cx, 50);
        // Without a text there is nothing to change.
        assert_eq!(state(&mut ui), (true, id == "request-changes"), "{id}");
        assert_eq!(ui.focused().last().map(String::as_str), Some(name));
        assert_eq!(host.count("POST", at), before + 1, "once is enough");
    }
}

/// Many in a small window.
#[gpui_kit::test]
fn what_the_keyboard_reaches_is_in_view(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let many: Vec<_> = (1..=50).map(|number| pull(number, "One of many")).collect();
    host.answers("GET", PULLS, 200, json!(many));
    let (mut ui, _) = start(&place, &[&path], cx);
    ui.resize(1000., 500.);
    fold(&mut ui, "pulls", true);
    shows(&mut ui, "the list", |ui| ui.has("#50 One of many"));
    ui.click("Search pull requests");
    let forth = (1..=50).map(|number| ("tab", number));
    for (key, number) in forth.chain((1..50).rev().map(|number| ("shift-tab", number))) {
        ui.press(key);
        let name = format!("#{number} One of many");
        assert_eq!(ui.focused().last(), Some(&name));
        assert!(ui.find(&name).visible(), "{name} has the keyboard and is not in view");
    }
}

#[gpui_kit::test]
fn a_merge_that_fails_keeps_the_card_open_and_says_why(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, ..) = detailed(&place, &host, cx);
    host.answers("PUT", MERGE, 405, json!({ "message": "no" }));
    ui.click("Merge");
    ui.press("enter");
    shows(&mut ui, "why", |ui| last_error(ui).is_some());
    assert!(is_open(&mut ui, "#1 One"));
    assert!(!is_disabled(&mut ui, "Merge"), "it can be tried again");
    assert_eq!(host.count("GET", REVIEWS), 1, "nothing has changed");
}

#[gpui_kit::test]
fn a_merge_goes_to_the_account_and_repository_that_were_shown(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let other = other_profile(&place, &host, &path, cx);
    host.answers("GET", PULLS, 200, json!([pull(1, "One")]));
    answers_parts(&host);
    host.answers("PUT", MERGE, 200, json!({ "merged": true }));
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.resize(1400., 1600.);
    fold(&mut ui, "pulls", true);
    shows(&mut ui, "the list", |ui| ui.has("#1 One"));
    ui.click("#1 One");
    shows(&mut ui, "all of it", |ui| ui.has("Merge"));

    // `origin` becomes another repository while the question is open.
    ui.click("Merge");
    git(&path, &["remote", "set-url", "origin", &host.url("/example/other.git")]);
    ui.press("enter");
    until(ui.cx, "it is sent", |_| host.count("PUT", MERGE) == 1);
    let sent = host.requests().into_iter().find(|request| request.method == "PUT").unwrap();
    assert_eq!(sent.header("authorization"), Some("Bearer the-token"));

    // And the profile changes while one is open.
    git(&path, &["remote", "set-url", "origin", &host.url("/example/shop.git")]);
    ui.with(|_, cx| model.update(cx, |model, cx| model.accounts_changed(cx)));
    shows(&mut ui, "the list again", |ui| ui.has("#1 One"));
    if !ui.has("Merge") {
        ui.click("#1 One");
    }
    shows(&mut ui, "all of it", |ui| ui.has("Merge"));
    ui.click("Merge");
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&other, cx)));
    if ui.is_open() {
        ui.press("enter");
    }
    until(ui.cx, "it is switched", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    wait(ui.cx, 100);
    assert_eq!(host.count("PUT", MERGE), 1, "nobody has said yes to that one");
}

/// The core has another account than the one that is on the screen.
#[gpui_kit::test]
fn nothing_goes_out_with_an_account_that_was_not_seen(cx: &mut TestAppContext) {
    const PROFILE: &str = "Nothing was sent or changed, because another profile is active by now.";
    const ACCOUNT: &str = "Nothing was sent or changed, because the account is not the one this was loaded with. Refresh and try again.";
    for (change, why) in [("profile", PROFILE), ("login", ACCOUNT), ("server", ACCOUNT)] {
        let (place, host) = (Place::new(cx), Host::start());
        let path = place.repo_at(&host, "github");
        let other = place.other_profile_at(&host, "github", cx);
        host.answers("GET", PULLS, 200, json!([pull(1, "One")]));
        answers_parts(&host);
        host.answers("PUT", MERGE, 200, json!({ "merged": true }));
        host.answers("POST", REVIEWS, 200, review("APPROVED", "Well done"));
        host.answers("POST", COMMENTS, 201, comment(3, "Half"));
        let (mut ui, model) = start(&place, &[&path], cx);
        ui.resize(1400., 1600.);
        fold(&mut ui, "pulls", true);
        shows(&mut ui, "the list", |ui| ui.has("#1 One"));
        ui.click("#1 One");
        shows(&mut ui, "all of it", |ui| ui.has("Merge") && ui.has(REVIEW));
        ui.click(REVIEW);
        ui.write("Well done");
        ui.click(COMMENT);
        ui.write("Half");
        ui.click("Merge");

        let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
        match change {
            "profile" => drop(core.switch_profile(other).unwrap()),
            "login" => Settings::load().unwrap().vault().set_token("github", "a-new-token").unwrap(),
            _ => core
                .hosting_set_server(
                    model.read_with(ui.cx, |model, _| model.profile_id()),
                    "github".into(),
                    "http://127.0.0.1:1".into(),
                )
                .unwrap(),
        }
        let is_told = |ui: &mut Ui, what: &str| {
            shows(ui, &format!("{change}: why there is no {what}"), |ui| {
                last_error(ui).as_deref() == Some(why)
            });
            // The same again would be no other entry.
            ui.with(|_, cx| app::notices(cx).update(cx, |notices, cx| notices.change(cx, |all| all.clear())));
        };
        ui.press("enter");
        is_told(&mut ui, "merge");
        ui.click("Approve");
        is_told(&mut ui, "review");
        ui.click(COMMENT);
        ui.press("ctrl-enter");
        is_told(&mut ui, "comment");
        assert_eq!(written(&host), [""; 0], "{change}");
        assert_eq!((value(&mut ui, REVIEW), value(&mut ui, COMMENT)), ("Well done".into(), "Half".into()));
        assert!(!is_disabled(&mut ui, "Merge") && !is_disabled(&mut ui, "Approve"));

        // As the message says.
        if change == "login" {
            host.answers("GET", REVIEWS, 200, json!([]));
            let before = host.count("GET", REVIEWS);
            ui.with(|window, cx| window.click("refresh", cx));
            shows(&mut ui, "it is there for the new login", |ui| {
                host.count("GET", REVIEWS) > before && ui.has(REVIEW)
            });
            wait(ui.cx, 50);
            assert_eq!(host.count("GET", REVIEWS), before + 1, "it is read once");
            assert_eq!(
                (value(&mut ui, REVIEW), value(&mut ui, COMMENT)),
                ("Well done".into(), "Half".into())
            );
            ui.click("Approve");
            until(ui.cx, "it is sent", |_| host.count("POST", REVIEWS) == 1);
            let sent = host.requests().into_iter().find(|request| request.method == "POST").unwrap();
            assert_eq!(sent.header("authorization"), Some("Bearer a-new-token"));
        }
    }
}

#[gpui_kit::test]
fn a_review_that_asks_for_changes_needs_a_text(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, ..) = detailed(&place, &host, cx);
    host.answers("POST", REVIEWS, 200, review("CHANGES_REQUESTED", "Not like this"));
    assert!(is_disabled(&mut ui, "Request changes"));
    assert!(!is_disabled(&mut ui, "Approve"), "that needs none");
    ui.click(REVIEW);
    ui.write("  ");
    assert!(is_disabled(&mut ui, "Request changes"));
    ui.write("Not like this");
    host.answers("GET", REVIEWS, 200, json!([review("CHANGES_REQUESTED", "Not like this")]));
    ui.click("Request changes");
    shows(&mut ui, "it is in the list", |ui| is_reviewed(ui, "Changes requested"));
    assert_eq!(value(&mut ui, REVIEW), "");
    let sent = host.requests().into_iter().find(|request| request.method == "POST").unwrap();
    assert_eq!(sent.json()["event"], "REQUEST_CHANGES");
    assert_eq!(sent.json()["body"], "Not like this");
}

#[gpui_kit::test]
fn leaving_the_tab_while_a_review_is_sent_sends_it_once_and_loses_nothing(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let elsewhere = place.repo("elsewhere");
    let (mut ui, model, path) = detailed(&place, &host, cx);
    host.answers("POST", REVIEWS, 500, json!({ "message": "not now" }));
    ui.click(COMMENT);
    ui.write("Half a comment");
    ui.click(REVIEW);
    ui.write("Well done");
    let gate = host.holds(REVIEWS);
    ui.click("Approve");
    until(ui.cx, "it is sent", |_| host.count("POST", REVIEWS) == 1);
    let show = |ui: &mut Ui, path: &str| {
        ui.with(|_, cx| model.update(cx, |model, cx| model.open(path, cx)));
        is_read(ui, &model);
    };
    show(&mut ui, &elsewhere);
    gate.open();
    shows(&mut ui, "why it failed", |ui| last_error(ui).is_some());
    show(&mut ui, &path);
    let back = |ui: &mut Ui| {
        fold(ui, "pulls", true);
        shows(ui, "the list", |ui| ui.has("#1 One"));
        if !is_open(ui, "#1 One") {
            ui.click("#1 One");
        }
        shows(ui, "all of it", |ui| ui.has(REVIEW));
    };
    back(&mut ui);
    assert_eq!(value(&mut ui, REVIEW), "Well done");
    assert_eq!(value(&mut ui, COMMENT), "Half a comment");

    // This time it arrives while something else is in front.
    host.answers("POST", REVIEWS, 200, review("APPROVED", "Well done"));
    let gate = host.holds(REVIEWS);
    ui.click("Approve");
    until(ui.cx, "it is sent again", |_| host.count("POST", REVIEWS) == 2);
    show(&mut ui, &elsewhere);
    host.answers("GET", REVIEWS, 200, json!([review("APPROVED", "Well done")]));
    gate.open();
    wait(ui.cx, 200);
    show(&mut ui, &path);
    back(&mut ui);
    shows(&mut ui, "it is in the list", |ui| is_reviewed(ui, "Approved"));
    assert_eq!(value(&mut ui, REVIEW), "");
    assert_eq!(value(&mut ui, COMMENT), "Half a comment");
    assert_eq!(host.count("POST", REVIEWS), 2);
}

#[gpui_kit::test]
fn another_profile_never_sees_the_draft(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let other = other_profile(&place, &host, &path, cx);
    host.answers("GET", PULLS, 200, json!([pull(1, "One")]));
    answers_parts(&host);
    host.answers("POST", COMMENTS, 201, comment(3, "Between us"));
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.resize(1400., 1600.);
    let first = model.read_with(ui.cx, |model, _| model.profile().unwrap().id.clone());
    let show = |ui: &mut Ui| {
        fold(ui, "pulls", true);
        shows(ui, "the list", |ui| ui.has("#1 One"));
        if !is_open(ui, "#1 One") {
            ui.click("#1 One");
        }
        shows(ui, "all of it", |ui| ui.has(COMMENT));
    };
    show(&mut ui);
    ui.click(COMMENT);
    ui.write("Between us");
    switch(&mut ui, &model, &other);
    show(&mut ui);
    assert_eq!(value(&mut ui, COMMENT), "");
    let last = host.requests().pop().unwrap();
    assert_eq!(last.header("authorization"), Some("Bearer other-token"));
    switch(&mut ui, &model, &first);
    show(&mut ui);
    assert_eq!(value(&mut ui, COMMENT), "Between us");
    ui.click(COMMENT);
    ui.press("ctrl-enter");
    until(ui.cx, "it is sent", |_| host.count("POST", COMMENTS) == 1);
    let sent = host.requests().into_iter().find(|request| request.method == "POST").unwrap();
    assert_eq!(sent.header("authorization"), Some("Bearer the-token"));
}

#[gpui_kit::test]
fn a_part_that_does_not_load_leaves_the_others(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    host.answers("GET", COMMENTS, 200, json!([comment(3, "Between us")]));
    host.answers("GET", REVIEWS, 403, json!({ "message": "no" }));
    let mut one = pull(1, "One");
    one["body"] = "What it is about".into();
    let (mut ui, model, _) = listed(&place, &host, json!([one]), cx);
    ui.resize(1400., 1600.);
    ui.click("#1 One");
    shows(&mut ui, "the comments", |ui| ui.has("Between us"));
    assert!(ui.has("What it is about"));
    // What cannot be read cannot be written either.
    assert!(ui.has("Reviews") && !ui.has(REVIEW) && !ui.has("Approve"), "{:?}", names(&mut ui));
    assert!(ui.has("Stack") && !ui.has("Not part of a stack."));

    // Another look that nobody waits for knows no more than this one.
    let before = host.count("GET", REVIEWS);
    ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    until(ui.cx, "it looks again", |_| host.count("GET", REVIEWS) > before);
    wait(ui.cx, 100);
    assert!(!ui.has("No reviews yet.") && !ui.has(REVIEW), "{:?}", names(&mut ui));

    // They come with the next look.
    answers_parts(&host);
    host.answers("GET", COMMENTS, 500, json!({ "message": "not now" }));
    press(&mut ui, "refresh");
    shows(&mut ui, "the reviews", |ui| ui.has("No reviews yet.") && ui.has("Not part of a stack."));
    assert!(ui.has("Between us"), "what was there stays");
}

/// As with a token that has run out.
#[gpui_kit::test]
fn two_parts_can_fail_for_the_same_reason(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, ..) = listed(&place, &host, json!([pull(1, "One")]), cx);
    ui.resize(1400., 1600.);
    for path in ["/api/v3/repos/example/shop/pulls/1", REVIEWS, COMMENTS] {
        host.answers("GET", path, 401, json!({ "message": "no" }));
    }
    ui.click("#1 One");
    let why = |name: &&String| name.starts_with("authentication failed (401)");
    shows(&mut ui, "both say why", |ui| names(ui).iter().filter(why).count() >= 2);
    assert!(ui.has("Merge"));
}

/// A look that nobody waits for overtakes the first one, and fails.
#[gpui_kit::test]
fn reviews_that_were_never_read_are_not_none(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, model, _) = listed(&place, &host, json!([pull(1, "One")]), cx);
    ui.resize(1400., 1600.);
    answers_parts(&host);
    let gate = host.holds(REVIEWS);
    ui.click("#1 One");
    until(ui.cx, "the first look", |_| host.count("GET", REVIEWS) == 1);
    host.answers("GET", REVIEWS, 403, json!({ "message": "no" }));
    ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    until(ui.cx, "the second look", |_| host.count("GET", REVIEWS) == 2);
    gate.open();
    wait(ui.cx, 300);
    assert!(ui.has("Reviews") && !ui.has("No reviews yet.") && !ui.has("Approve"), "{:?}", names(&mut ui));
}

#[gpui_kit::test]
fn a_stack_leads_to_the_others(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, ..) = listed(&place, &host, json!([pull(1, "One")]), cx);
    ui.resize(1400., 1600.);
    answers_parts(&host);
    let mut below = pull(4, "Below");
    (below["state"], below["merged_at"]) = ("closed".into(), "2026-01-01T00:00:00Z".into());
    host.answers("GET", BELOW, 200, json!([below]));
    host.answers("GET", ON_TOP, 200, json!([pull(5, "On top"), pull(6, "Beside it")]));
    ui.click("#1 One");
    shows(&mut ui, "its stack", |ui| ui.has("#4 Below") && ui.has("#6 Beside it"));
    ui.click("#4 Below");
    shows(&mut ui, "that one is open", |ui| is_open(ui, "#4 Below") && !ui.has("Approve"));
    // It is merged, so there is nothing to do with it any more.
    assert!(!ui.has("Merge") && ui.has("Open on GitHub"));
    assert_eq!(rows(&mut ui), ["#4 Below", "#1 One"]);
}

/// Makes `repo` the `origin`, as in a terminal, and waits until that was seen.
fn origin_is(ui: &mut Ui, model: &Entity<AppModel>, host: &Host, path: &str, repo: &str) {
    let url = host.url(&format!("/{repo}.git"));
    git(path, &["remote", "set-url", "origin", &url]);
    ui.with(|_, cx| model.update(cx, |model, cx| model.refresh(path, Scope::All, cx)));
    until(ui.cx, "origin", |cx| {
        model.read_with(cx, |model, cx| {
            let remotes = model.active().and_then(|repo| repo.read(cx).data().remotes.clone());
            remotes.is_some_and(|remotes| remotes.iter().any(|remote| remote.url == url))
        })
    });
}

/// #1 is another pull request there.
#[gpui_kit::test]
fn a_card_closes_when_origin_is_another_repository(cx: &mut TestAppContext) {
    const OTHER: &str = "/api/v3/repos/example/other";
    for list in [json!([pull(1, "Another one")]), json!([pull(7, "Another one")])] {
        let (place, host) = (Place::new(cx), Host::start());
        let (mut ui, model, path) = detailed(&place, &host, cx);
        host.answers("PUT", MERGE, 200, json!({ "merged": true }));
        host.answers("PUT", &format!("{OTHER}/pulls/1/merge"), 200, json!({ "merged": true }));
        host.answers("GET", &format!("{OTHER}/pulls"), 200, list.clone());
        ui.click(COMMENT);
        ui.write("About the shop");
        origin_is(&mut ui, &model, &host, &path, "example/other");
        shows(&mut ui, "the other list", |ui| names(ui).iter().any(|name| name.ends_with("Another one")));
        wait(ui.cx, 100);
        assert!(!ui.has("Merge") && !ui.has(COMMENT), "{:?}", names(&mut ui));
        assert!(!ui.has("#1 One"));
        ui.press("tab");
        assert_eq!(ui.focused().last().map(String::as_str), Some("Open"), "the keyboard goes on from here");
        assert_eq!(host.count("GET", &format!("{OTHER}/issues/1/comments")), 0);
        if ui.has("#1 Another one") {
            ui.click("#1 Another one");
            shows(&mut ui, "its card", |ui| ui.has(COMMENT));
            assert_eq!(value(&mut ui, COMMENT), "", "that was about another one");
            ui.click("#1 Another one");
        }
        // What was typed is still there for the one it is about.
        origin_is(&mut ui, &model, &host, &path, "example/shop");
        shows(&mut ui, "the first list", |ui| ui.has("#1 One"));
        ui.click("#1 One");
        shows(&mut ui, "its card", |ui| ui.has(COMMENT));
        assert_eq!(value(&mut ui, COMMENT), "About the shop");
        assert_eq!(written(&host), Vec::<String>::new());
    }
}

/// Another remote is no other repository, and another login sees the same one.
#[gpui_kit::test]
fn a_card_stays_as_it_is_when_its_repository_does(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, model, path) = detailed(&place, &host, cx);
    ui.click("Merge strategy");
    ui.click("Squash");
    ui.click(COMMENT);
    ui.write("Half");
    let is_as_it_was = |ui: &mut Ui, when: &str| {
        shows(ui, when, |ui| ui.has(COMMENT));
        assert_eq!(ui.focused().last().map(String::as_str), Some(COMMENT), "{when}");
        assert_eq!(ui.find("Merge strategy").value(), Some("Squash"), "{when}");
        assert_eq!(value(ui, COMMENT), "Half", "{when}");
    };
    is_as_it_was(&mut ui, "before");

    let asked = host.count("GET", PULLS);
    git(&path, &["remote", "add", "elsewhere", "https://example.invalid/shop.git"]);
    ui.with(|_, cx| model.update(cx, |model, cx| model.refresh(&path, Scope::All, cx)));
    shows(&mut ui, "the remote", |ui| {
        ui.elements().iter().any(|one| one.label().is_some_and(|name| name.contains("elsewhere")))
    });
    wait(ui.cx, 200);
    is_as_it_was(&mut ui, "another remote");
    assert_eq!(host.count("GET", PULLS), asked, "nothing else is asked for");

    Settings::load().unwrap().vault().set_token("github", "a-new-token").unwrap();
    let (gate, read) = (host.holds(PULLS), host.count("GET", COMMENTS));
    ui.with(|_, cx| model.update(cx, |model, cx| model.accounts_changed(cx)));
    until(ui.cx, "it is asked", |_| host.count("GET", PULLS) > asked);
    is_as_it_was(&mut ui, "while it is read again");
    gate.open();
    shows(&mut ui, "the list again", |ui| count(ui, "pulls").as_deref() == Some("1"));
    until(ui.cx, "the comments too", |_| host.count("GET", COMMENTS) > read);
    wait(ui.cx, 100);
    is_as_it_was(&mut ui, "another login");
    assert_eq!(host.count("GET", COMMENTS), read + 1, "they are read once");

    // And what is sent goes out with the new one.
    host.answers("PUT", MERGE, 200, json!({ "merged": true }));
    host.answers("POST", COMMENTS, 201, comment(3, "Half"));
    ui.press("ctrl-enter");
    until(ui.cx, "it is sent", |_| host.count("POST", COMMENTS) == 1);
    ui.click("Merge");
    ui.press("enter");
    until(ui.cx, "it is merged", |_| host.count("PUT", MERGE) == 1);
    let sent: Vec<_> = host.requests().into_iter().filter(|request| request.method != "GET").collect();
    assert!(sent.iter().all(|request| request.header("authorization") == Some("Bearer a-new-token")));
    assert_eq!(sent.last().unwrap().json()["merge_method"], "squash");
}

/// What the Focus view knows can be older than `origin`, and newer than the list.
#[gpui_kit::test]
fn a_jump_shows_what_was_meant_or_nothing(cx: &mut TestAppContext) {
    const OTHER: &str = "/api/v3/repos/example/other";
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, model, path) = detailed(&place, &host, cx);
    host.answers("GET", &format!("{OTHER}/pulls"), 200, json!([pull(1, "Another one"), pull(2, "Two")]));
    host.answers("GET", &format!("{OTHER}/issues/1/comments"), 200, json!([]));
    let there = |ui: &mut Ui, repo: &str| {
        git(&path, &["remote", "set-url", "origin", &host.url(&format!("/example/{repo}.git"))]);
        origin(ui, &model, &path)
    };
    let jump = |ui: &mut Ui, host, pull| {
        let jump = Jump { path: path.clone(), host, pull };
        ui.with(|_, cx| model.update(cx, |model, cx| model.jump_to_pull(jump, cx)));
    };

    // The list is older: `origin` has changed and it was not read since. The
    // card with the same number is about something else.
    let shop = there(&mut ui, "shop");
    let other = there(&mut ui, "other");
    jump(&mut ui, other, known(1, "Another one"));
    shows(&mut ui, "the other one", |ui| ui.has("#1 Another one") && ui.has(COMMENT));
    assert!(is_open(&mut ui, "#1 Another one"));
    shows(&mut ui, "its list", |ui| rows(ui) == ["#1 Another one", "#2 Two"]);

    // The jump is older.
    jump(&mut ui, shop, known(1, "One"));
    let told = "PR #1 is in example/shop, but origin is another repository by now.";
    shows(&mut ui, "why nothing opens", |ui| ui.has(told));
    // The list was asked again, and may still be on its way.
    shows(&mut ui, "the list as it was", |ui| rows(ui) == ["#1 Another one", "#2 Two"]);
    assert!(!ui.has("Merge"));
}

/// Also in a stack. Each is a line of its own.
#[gpui_kit::test]
fn an_answer_can_have_the_same_twice(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let list = json!([pull(1, "One"), pull(2, "Two"), pull(1, "One")]);
    let (mut ui, model, _) = listed(&place, &host, list, cx);
    ui.resize(1400., 1600.);
    answers_parts(&host);
    host.answers("GET", ON_TOP, 200, json!([pull(5, "On top"), pull(5, "On top")]));
    assert_eq!(rows(&mut ui), ["#1 One", "#2 Two", "#1 One"]);
    ui.click("#2 Two");
    let first = ui.elements().into_iter().find(|one| one.label() == Some("#1 One")).unwrap();
    ui.click_at(first.bounds().center());
    shows(&mut ui, "its stack", |ui| names(ui).iter().filter(|name| *name == "#5 On top").count() == 2);
    let is_one_open = |ui: &mut Ui| {
        let open = ui.elements().into_iter().filter(|one| one.expanded() == Some(true));
        open.filter(|one| one.label() == Some("#1 One")).count() == 1
    };
    assert!(is_one_open(&mut ui));
    let read = host.count("GET", COMMENTS);
    ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    until(ui.cx, "it is read again", |_| host.count("GET", COMMENTS) > read);
    assert!(is_one_open(&mut ui));
}

/// As they are below each other.
#[gpui_kit::test]
fn tab_goes_from_a_line_into_its_card(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let list = json!([pull(1, "One"), pull(2, "Two"), pull(3, "Three")]);
    let (mut ui, ..) = listed(&place, &host, list, cx);
    ui.resize(1400., 1600.);
    ui.click("#2 Two");
    shows(&mut ui, "its card", |ui| ui.has("Merge strategy"));
    let on = |ui: &mut Ui| ui.focused().last().cloned().unwrap_or_default();
    assert_eq!(on(&mut ui), "#2 Two");
    ui.press("tab");
    assert_eq!(on(&mut ui), "Merge strategy");
    ui.press("shift-tab");
    ui.press("shift-tab");
    assert_eq!(on(&mut ui), "#1 One");
    for _ in 0..20 {
        ui.press("tab");
        if on(&mut ui) == "#3 Three" {
            return;
        }
        assert_ne!(on(&mut ui), "#1 One");
    }
    panic!("the next line is not reached");
}

/// New ones come above, and nobody has asked for them.
#[gpui_kit::test]
fn a_quiet_look_moves_nothing_away_from_who_reads(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let list = |numbers: std::ops::RangeInclusive<u64>| {
        json!(numbers.rev().map(|number| pull(number, "One of many")).collect::<Vec<_>>())
    };
    let (mut ui, model, _) = listed(&place, &host, list(1..=30), cx);
    ui.resize(1400., 700.);
    let look = |ui: &mut Ui, answer: Value| {
        let (asked, number) = (host.count("GET", PULLS), answer.as_array().unwrap().len().to_string());
        host.answers("GET", PULLS, 200, answer);
        ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
        until(ui.cx, "it is asked", |_| host.count("GET", PULLS) > asked);
        shows(ui, "the new list", |ui| count(ui, "pulls") == Some(number.clone()));
        wait(ui.cx, 100);
    };
    let y = |ui: &mut Ui, name: &str| ui.find(name).bounds().top();

    // The open one, although the list begins above it.
    let name = "#28 One of many";
    ui.click(name);
    shows(&mut ui, "its card", |ui| ui.has("Merge strategy"));
    wait(ui.cx, 200);
    let before = y(&mut ui, "Merge strategy");
    look(&mut ui, list(1..=33));
    assert_eq!(y(&mut ui, "Merge strategy"), before);
    ui.click(name);

    // The first one in view.
    let at = ui.find("#28 One of many").bounds().center();
    ui.wheel(at, -300.);
    let name = "#10 One of many";
    let before = y(&mut ui, name);
    look(&mut ui, list(1..=35));
    assert_eq!(y(&mut ui, name), before);
}

/// Also in the narrowest place, with the longest words, on a screen where
/// everything is larger.
#[gpui_kit::test]
fn the_filters_are_never_cut_off(cx: &mut TestAppContext) {
    for (language, closed) in [("en", "Closed"), ("es", "Cerrados"), ("pt-PT", "Fechados")] {
        let (place, host) = (Place::new(cx), Host::start());
        let path = place.repo_at(&host, "github");
        host.answers("GET", PULLS, 200, json!([pull(1, "One")]));
        let mut settings = Settings::load().unwrap();
        settings.ui.locale = Some(language.into());
        settings.save().unwrap();
        let (mut ui, _) = start(&place, &[&path], cx);
        ui.scale(1.25);
        let edge = ui.with(|window, _| window.find("resize-left").bounds().center());
        ui.click_at(edge);
        (0..20).for_each(|_| ui.press("left"));
        fold(&mut ui, "pulls", true);
        shows(&mut ui, "the list", |ui| ui.has("#1 One"));
        let row = ui.find("#1 One").bounds();
        let button = ui.find(closed).bounds();
        assert!(button.right() <= row.right(), "{language}: {button:?} {row:?}");
    }
}

#[gpui_kit::test]
fn a_question_is_over_with_its_profile(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let other = other_profile(&place, &host, &path, cx);
    host.answers("PUT", MERGE, 200, json!({ "merged": true }));
    host.answers("GET", PULLS, 200, json!([pull(1, "One")]));
    answers_parts(&host);
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.resize(1400., 1600.);
    fold(&mut ui, "pulls", true);
    shows(&mut ui, "the list", |ui| ui.has("#1 One"));
    ui.click("#1 One");
    shows(&mut ui, "its card", |ui| ui.has("Merge"));
    ui.click("Merge");
    switch(&mut ui, &model, &other);
    if ui.is_open() {
        ui.press("enter");
    }
    wait(ui.cx, 200);
    assert_eq!((written(&host), last_error(&mut ui)), (Vec::new(), None), "nobody asked in this one");
}

/// It was sent from somewhere else, and this picture does not show it yet.
#[gpui_kit::test]
fn what_is_being_merged_is_not_asked_about(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, model, path) = detailed(&place, &host, cx);
    let key = DraftKey::at(&origin(&mut ui, &model, &path), "merge 1");
    ui.with(|window, cx| {
        let send =
            |_, cx: &mut gpui_kit::App| cx.background_spawn(std::future::pending::<Result<(), String>>());
        unsent(cx).update(cx, |unsent, cx| unsent.send(&key, send, |(), _| (), cx));
        window.click("merge", cx);
    });
    assert!(!ui.is_open());
}

/// GitGud fetches by itself soon after the start, and then not for minutes.
fn first_look(ui: &mut Ui, model: &Entity<AppModel>, path: &str) {
    until(ui.cx, "the first look", |cx| model.read_with(cx, |model, _| model.last_look(path).is_some()));
}

/// The commit of the merge is at the host. Whether GitGud goes there by itself
/// is up to the user, but it always looks at what is here.
#[gpui_kit::test]
fn after_a_merge_the_repository_is_fetched_and_read(cx: &mut TestAppContext) {
    for minutes in [0, 60] {
        let (place, host) = (Place::new(cx), Host::start());
        let mut settings = Settings::load().unwrap();
        settings.ui.sync.minutes = minutes;
        settings.save().unwrap();
        let (mut ui, model, path) = detailed(&place, &host, cx);
        host.answers("PUT", MERGE, 200, json!({ "merged": true }));
        if minutes > 0 {
            first_look(&mut ui, &model, &path);
        }
        let mirror = place.mirror(&path);
        git(&mirror, &["branch", "from-elsewhere"]);
        let is_fetched =
            || std::path::Path::new(&path).join(".git/refs/remotes/mirror/from-elsewhere").exists();
        // Nobody watches the folder of another worktree.
        let beside = place.path("beside");
        git(&path, &["worktree", "add", "-q", "-b", "beside", &beside]);
        let has = |ui: &mut Ui, is_gone: bool| {
            let worktrees = model.read_with(ui.cx, |model, cx| {
                model.active().and_then(|repo| repo.read(cx).data().worktrees.clone())
            });
            worktrees
                .is_some_and(|all| all.iter().any(|one| !one.is_main && one.prunable.is_some() == is_gone))
        };
        shows(&mut ui, "the worktree", |ui| has(ui, false));
        std::fs::remove_dir_all(&beside).unwrap();
        wait(ui.cx, 1000);
        assert!(has(&mut ui, false), "nobody has looked");
        ui.click("Merge");
        ui.press("enter");
        shows(&mut ui, "it is read again", |ui| has(ui, true));
        if minutes > 0 {
            // What it brings is a reason to read, too.
            until(ui.cx, "it is fetched", |_| is_fetched());
        } else {
            wait(ui.cx, 300);
            assert!(!is_fetched());
        }
    }
}

/// That one has begun before the merge, and does not bring its commit.
#[gpui_kit::test]
fn a_merge_is_fetched_also_when_a_fetch_is_running(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, model, path) = detailed(&place, &host, cx);
    host.answers("PUT", MERGE, 200, json!({ "merged": true }));
    first_look(&mut ui, &model, &path);
    let mirror = place.mirror(&path);
    git(&mirror, &["branch", "merged"]);
    let commit = std::path::Path::new(&path).join(".git/refs/remotes/mirror/merged");
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let running = runtime().block_on(core.remote_turn(&path));
    ui.click("Merge");
    ui.press("enter");
    shows(&mut ui, "that it is merged", |ui| ui.has("PR #1 merged."));
    wait(ui.cx, 500);
    assert!(!commit.exists());
    drop(running);
    until(ui.cx, "its commit", |_| commit.exists());
}

/// It would take the logins of that one.
#[gpui_kit::test]
fn a_merge_is_not_fetched_for_the_next_profile(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let other = place.other_profile_at(&host, "github", cx);
    let (mut ui, model, path) = detailed(&place, &host, cx);
    host.answers("PUT", MERGE, 200, json!({ "merged": true }));
    first_look(&mut ui, &model, &path);
    let mirror = place.mirror(&path);
    git(&mirror, &["branch", "merged"]);
    let commit = std::path::Path::new(&path).join(".git/refs/remotes/mirror/merged");
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let running = runtime().block_on(core.remote_turn(&path));
    ui.click("Merge");
    ui.press("enter");
    shows(&mut ui, "that it is merged", |ui| ui.has("PR #1 merged."));
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&other, cx)));
    until(ui.cx, "the other profile", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    drop(running);
    wait(ui.cx, 2500);
    assert!(!commit.exists());
}

#[gpui_kit::test]
fn the_card_follows_the_list(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, model, _) = detailed(&place, &host, cx);
    let look = |ui: &mut Ui, pull: Value| {
        host.answers("GET", PULLS, 200, json!([pull]));
        ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    };
    let mut now = pull(1, "Renamed");
    now["body"] = "With a text".into();
    look(&mut ui, now.clone());
    shows(&mut ui, "how it is now", |ui| ui.has("#1 Renamed") && ui.has("With a text"));
    ui.click("Merge");
    assert!(names(&mut ui).iter().any(|name| name.contains("\"Renamed\"")), "{:?}", names(&mut ui));
    ui.press("escape");
    now["state"] = "closed".into();
    look(&mut ui, now);
    shows(&mut ui, "that it is closed", |ui| !ui.has("Merge"));
    assert!(is_open(&mut ui, "#1 Renamed") && ui.has("Open on GitHub") && !ui.has("Approve"));
}

#[gpui_kit::test]
fn only_comments_are_asked_for_when_it_is_closed(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, ..) = listed(&place, &host, json!([pull(2, "Open")]), cx);
    let mut closed = pull(1, "One");
    closed["state"] = "CLOSED".into();
    (closed["head_name"], closed["base_name"]) = ("topic".into(), "main".into());
    closed["labels"] = json!({ "nodes": [] });
    let answer = json!({ "data": { "repository": { "list": { "nodes": [closed] } } } });
    host.answers("POST", "/api/graphql", 200, answer);
    ui.click("Closed");
    shows(&mut ui, "the closed one", |ui| ui.has("#1 One"));
    answers_parts(&host);
    ui.click("#1 One");
    until(ui.cx, "its comments", |_| host.count("GET", COMMENTS) == 1);
    wait(ui.cx, 100);
    assert_eq!((host.count("GET", REVIEWS), host.count("GET", BELOW), host.count("GET", ON_TOP)), (0, 0, 0));
}

#[gpui_kit::test]
fn a_quiet_look_that_fails_takes_nothing_away(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, model, _) = listed(&place, &host, json!([pull(1, "One")]), cx);
    ui.resize(1400., 1600.);
    answers_parts(&host);
    host.answers("GET", REVIEWS, 200, json!([review("APPROVED", "Well done")]));
    host.answers("GET", COMMENTS, 200, json!([comment(3, "Between us")]));
    ui.click("#1 One");
    let is_all = |ui: &mut Ui| {
        ui.has("Not part of a stack.")
            && is_reviewed(ui, "Approved")
            && ui.has("Well done")
            && ui.has("Between us")
    };
    shows(&mut ui, "all parts", is_all);
    let before = names(&mut ui);
    for path in [ONE, REVIEWS, COMMENTS] {
        host.answers("GET", path, 500, json!({ "message": "not now" }));
    }
    let asked = [ONE, REVIEWS, COMMENTS].map(|path| host.count("GET", path));
    ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    until(ui.cx, "it looks again", |_| {
        [ONE, REVIEWS, COMMENTS]
            .map(|path| host.count("GET", path))
            .iter()
            .zip(&asked)
            .all(|(now, was)| now > was)
    });
    wait(ui.cx, 200);
    assert_eq!(names(&mut ui), before, "and nobody is told of it");
}

/// Somebody else has merged it.
#[gpui_kit::test]
fn who_is_refused_sees_how_it_is_now(cx: &mut TestAppContext) {
    for button in ["Merge", "Approve"] {
        let (place, host) = (Place::new(cx), Host::start());
        let (mut ui, ..) = detailed(&place, &host, cx);
        let mut now = pull(1, "One");
        (now["state"], now["merged_at"]) = ("closed".into(), "2026-01-01T00:00:00Z".into());
        host.answers("GET", ONE, 200, now);
        host.answers("PUT", MERGE, 405, json!({ "message": "not mergeable" }));
        host.answers("POST", REVIEWS, 422, json!({ "message": "it is over" }));
        ui.click(button);
        if button == "Merge" {
            ui.press("enter");
        }
        shows(&mut ui, "that it was merged", |ui| !ui.has("Merge") && !ui.has("Approve"));
        assert!(last_error(&mut ui).is_some(), "{button}");
        assert!(is_open(&mut ui, "#1 One") && ui.has("Open on GitHub"), "{button}");
        assert!(ui.described("#1 One").unwrap().starts_with("merged · "), "{button}");
        assert_eq!(written(&host).len(), 1, "{button}");
    }
}

/// Somebody has pushed since the user looked at it.
#[gpui_kit::test]
fn commits_nobody_has_seen_are_not_merged(cx: &mut TestAppContext) {
    const NEW: &str = "There are new commits since this was opened.";
    let at = |commit: &str| {
        let mut one = pull(1, "One");
        one["head"]["sha"] = commit.into();
        one
    };
    let sent = |host: &Host, what: &str| -> Vec<String> {
        let bodies = host.requests().into_iter().filter(|one| one.method != "GET");
        let bodies = bodies.map(|one| serde_json::from_str::<Value>(&one.body).unwrap_or_default());
        bodies.filter_map(|body| body[what].as_str().map(str::to_owned)).collect()
    };
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, model, _) = listed(&place, &host, json!([at("aaa")]), cx);
    answers_parts(&host);
    host.answers("GET", ONE, 200, at("bbb"));
    host.answers("PUT", MERGE, 409, json!({ "message": "Head branch was modified" }));
    let review = json!({ "id": 1, "user": null, "state": "APPROVED", "body": "", "submitted_at": null });
    host.answers("POST", REVIEWS, 200, review);
    ui.resize(1400., 1600.);
    ui.click("#1 One");
    shows(&mut ui, "its parts", |ui| ui.has(REVIEW));
    ui.click("Merge");
    ui.press("enter");
    shows(&mut ui, "that there are new ones", |ui| ui.has(NEW));
    let error = last_error(&mut ui).unwrap();
    assert!(error.starts_with("Nothing was merged, because there are new commits"), "{error}");
    assert_eq!(sent(&host, "sha"), ["aaa"]);

    // More come while the question is there: it is about those before.
    ui.click("Merge");
    host.answers("GET", PULLS, 200, json!([at("ccc")]));
    host.answers("GET", ONE, 200, at("ccc"));
    let asked = host.count("GET", PULLS);
    ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
    until(ui.cx, "the list", |_| host.count("GET", PULLS) > asked);
    wait(ui.cx, 200);
    ui.press("enter");
    until(ui.cx, "the merge", |_| host.count("PUT", MERGE) == 2);
    assert_eq!(sent(&host, "sha"), ["aaa", "bbb"]);

    ui.click("Approve");
    until(ui.cx, "the review", |_| host.count("POST", REVIEWS) == 1);
    assert_eq!(sent(&host, "commit_id"), ["ccc"]);
}

/// The host takes a review of commits that are not the newest by now.
#[gpui_kit::test]
fn a_review_of_older_commits_says_so(cx: &mut TestAppContext) {
    const OLDER: &str = "Your review is about older commits: there are new ones by now.";
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, ..) = detailed(&place, &host, cx);
    host.answers("POST", REVIEWS, 200, review("APPROVED", ""));
    let asked = host.count("GET", ONE);
    ui.click("Approve");
    shows(&mut ui, "that it is there", |ui| ui.has("Review submitted — Approved."));
    until(ui.cx, "it is looked at", |_| host.count("GET", ONE) == asked + 1);
    wait(ui.cx, 100);
    assert!(!ui.has(OLDER), "nothing has changed");

    let mut now = pull(1, "One, and more");
    now["head"]["sha"] = "bbb".into();
    host.answers("GET", ONE, 200, now);
    ui.click("Approve");
    shows(&mut ui, "that there are new ones", |ui| ui.has(OLDER));
    shows(&mut ui, "how it is now", |ui| ui.has("#1 One, and more"));
    assert!(ui.has("There are new commits since this was opened."));
}

/// Some hosts need a moment to tell it, and a list may not have it.
#[gpui_kit::test]
fn nothing_is_merged_whose_commits_are_not_known(cx: &mut TestAppContext) {
    const WHY: &str = "Nothing was merged, because the host does not say which commits are in it right now. Try again in a moment.";
    let mut unknown = pull(1, "One");
    unknown["head"].as_object_mut().unwrap().remove("sha");
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, ..) = listed(&place, &host, json!([unknown.clone()]), cx);
    answers_parts(&host);
    host.answers("GET", ONE, 200, unknown);
    host.answers("PUT", MERGE, 200, json!({ "merged": true }));
    ui.resize(1400., 1600.);
    ui.click("#1 One");
    shows(&mut ui, "its parts", |ui| ui.has(REVIEW));
    ui.click("Merge");
    shows(&mut ui, "why not", |ui| last_error(ui).as_deref() == Some(WHY));
    assert!(!ui.is_open());

    host.answers("GET", ONE, 200, pull(1, "One as it is"));
    let gate = host.holds(ONE);
    ui.click("Merge");
    ui.click("Merge");
    gate.open();
    shows(&mut ui, "the question", |ui| ui.is_open());
    assert!(ui.has("#1 One as it is"), "what is merged is what is shown");
    assert_eq!(written(&host), [""; 0]);
    ui.press("enter");
    until(ui.cx, "it is sent", |_| host.count("PUT", MERGE) == 1);
    let sent = host.requests().into_iter().find(|request| request.method == "PUT").unwrap();
    assert_eq!(sent.json()["sha"], "aaa");
}

/// The list of those that are open has it no longer.
#[gpui_kit::test]
fn an_open_one_that_leaves_the_list_is_looked_at(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, model, _) = detailed(&place, &host, cx);
    ui.click(COMMENT);
    ui.write("Half a thought");
    host.answers("GET", PULLS, 200, json!([pull(2, "Two")]));
    host.answers("GET", ONE, 500, json!({ "message": "not now" }));
    let look = |ui: &mut Ui| {
        let asked = host.count("GET", ONE);
        ui.with(|_, cx| model.update(cx, |model, cx| model.look_for_news(cx)));
        until(ui.cx, "it is asked for", |_| host.count("GET", ONE) > asked);
        wait(ui.cx, 100);
    };
    look(&mut ui);
    assert!(ui.has("#2 Two") && ui.has("Merge"), "nothing else is known of it");
    assert_eq!(last_error(&mut ui), None);
    let mut now = pull(1, "One");
    now["state"] = "closed".into();
    host.answers("GET", ONE, 200, now);
    look(&mut ui);
    shows(&mut ui, "that it is closed", |ui| !ui.has("Merge") && !ui.has("Approve"));
    assert_eq!(rows(&mut ui), ["#1 One", "#2 Two"]);
    ui.write(" more");
    assert_eq!(ui.find(COMMENT).value(), Some("Half a thought more"));
}

/// The list that comes after it pushes it down.
#[gpui_kit::test]
fn a_jump_stays_in_view_when_the_list_comes_later(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    let list: Vec<_> = (1..=50).map(|number| pull(number, "In the list")).collect();
    host.answers("GET", PULLS, 200, json!(list));
    let gate = host.holds(PULLS);
    let (mut ui, model) = start(&place, &[&path], cx);
    fold(&mut ui, "pulls", true);
    until(ui.cx, "it is asked", |_| host.count("GET", PULLS) == 1);
    let jump =
        Jump { path: path.clone(), host: origin(&mut ui, &model, &path), pull: known(48, "In the list") };
    ui.with(|_, cx| model.update(cx, |model, cx| model.jump_to_pull(jump, cx)));
    shows(&mut ui, "it is open", |ui| is_open(ui, "#48 In the list"));
    gate.open();
    shows(&mut ui, "the list", |ui| count(ui, "pulls").as_deref() == Some("50"));
    ui.with(|window, _| window.refresh());
    let row = ui.find("#48 In the list").bounds();
    assert!(row.top().to_f64() > 0. && row.bottom().to_f64() < 700., "{row:?}");
}

#[gpui_kit::test]
fn a_screen_reader_hears_what_the_look_says(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut draft = pull(2, "Two");
    draft["draft"] = true.into();
    let (mut ui, ..) = listed(&place, &host, json!([pull(1, " "), draft]), cx);
    ui.resize(1400., 1600.);
    let said = |ui: &mut Ui, name: &str| ui.described(name).unwrap_or_default();
    assert!(said(&mut ui, "#1 No title").starts_with("ana · "), "{:?}", said(&mut ui, "#1 No title"));
    assert!(said(&mut ui, "#2 Two").starts_with("draft · ana · "));
    answers_parts(&host);
    let mut merged = pull(4, "Below");
    (merged["state"], merged["merged_at"]) = ("closed".into(), "2026-01-01T00:00:00Z".into());
    host.answers("GET", BELOW, 200, json!([merged]));
    ui.click("#1 No title");
    shows(&mut ui, "its stack", |ui| ui.has("#4 Below"));
    assert!(said(&mut ui, "#4 Below").starts_with("merged · ana · "));
    assert!(ui.has("topic → main · by ana"));
}

#[gpui_kit::test]
fn the_field_covers_no_comment_of_a_pull_request(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let (mut ui, _, _) = detailed(&place, &host, cx);
    host.answers("GET", COMMENTS, 200, json!(uneven_comments().map(|(id, body)| comment(id, &body))));
    ui.click("#1 One");
    ui.click("#1 One");
    shows(&mut ui, "its comments", |ui| {
        ui.with(|window, _| window.debug_a11y_tree_json()).unwrap().contains("The end")
    });
    comments_fill_their_list(1600., &mut ui);
}
