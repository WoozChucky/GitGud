//! The form for a new pull request.

mod common;

use common::host::Host;
use common::place::{commit, git, until, wait, Place};
use common::whole::{fold, is_read, shows, start};
use common::{has_dictionary, Ui};
use gitgud_native::app::{AppModel, Page};
use gitgud_native::hosting::create_pull;
use gitgud_native::{memory, settings};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext};
use gud_store::{ai::ProviderConfig, Settings};
use gud_ui_core::history::SettingsTab;
use serde_json::{json, Value};

const REPO: &str = "/api/v3/repos/example/shop";
const PULLS: &str = "/api/v3/repos/example/shop/pulls";
const PARENT: &str = "/api/v3/repos/them/shop";
const AI: &str = "/ai/chat/completions";
const TITLE: &str = "Title";
const TEXT: &str = "Description";
/// The heading and the dialog have the name too, so the button is found by its
/// kind of name when it is for a draft, and otherwise by its place.
const DRAFT: &str = "Create as draft";

fn pull(number: u64, url: &str) -> Value {
    json!({
        "number": number, "title": "Do it", "state": "open", "draft": false, "body": "",
        "user": { "login": "ana", "avatar_url": "" },
        "head": { "ref": "topic" }, "base": { "ref": "main" }, "html_url": url,
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
    })
}

/// A repository whose branch `topic` has so many commits more than `main`, as
/// `origin` has them.
fn repo(place: &Place, host: &Host, commits: usize) -> String {
    let path = place.repo_at(host, "github");
    git(&path, &["checkout", "-q", "-b", "topic"]);
    for at in 1..=commits {
        commit(&path, "b.txt", &format!("{at}"), &format!("Change {at}\n\nBecause of {at}"));
    }
    for branch in ["main", "topic"] {
        git(&path, &["update-ref", &format!("refs/remotes/origin/{branch}"), branch]);
    }
    host.answers("GET", REPO, 200, json!({ "default_branch": "main" }));
    host.answers("GET", &format!("{REPO}/branches"), 200, json!([{ "name": "main" }, { "name": "topic" }]));
    host.answers("GET", PULLS, 200, json!([]));
    path
}

fn is_fork(host: &Host) {
    host.answers(
        "GET",
        REPO,
        200,
        json!({ "default_branch": "main", "parent": { "full_name": "them/shop" } }),
    );
    host.answers("GET", PARENT, 200, json!({ "default_branch": "develop" }));
    let branches = json!([{ "name": "develop" }, { "name": "topic" }]);
    host.answers("GET", &format!("{PARENT}/branches"), 200, branches);
}

/// The profile has a provider for texts.
fn has_ai(host: &Host) {
    let provider = ProviderConfig {
        name: "Writer".into(),
        base_url: host.url("/ai"),
        models: vec!["small".into()],
        default_model: Some("small".into()),
    };
    let set = |settings: &mut Settings| {
        settings.ai.active = Some(provider.name.clone());
        settings.ai.upsert_provider(provider.clone());
    };
    Settings::load().unwrap().change(set).unwrap();
}

fn writes(host: &Host, text: &str) {
    let answer = json!({ "choices": [{ "message": { "role": "assistant", "content": text } }] });
    host.answers("POST", AI, 200, answer);
}

fn open(ui: &mut Ui, model: &Entity<AppModel>) {
    let repo = model.read_with(ui.cx, |model, _| model.active().unwrap().clone());
    ui.with(|window, cx| create_pull::open(&repo, "origin", "topic", window, cx));
}

/// With the form open, and all of it there.
fn opened<'a>(place: &Place, path: &str, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>) {
    let (mut ui, model) = start(place, &[path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "the form", |ui| ui.has(TITLE));
    (ui, model)
}

/// The commit message behind the form has the same button.
fn has_it_written(ui: &mut Ui) {
    let at =
        ui.with(|window, _| window.within("create-pull").find_by_label("Write with AI").bounds().center());
    ui.click_at(at);
}

fn value(ui: &mut Ui, field: &str) -> String {
    ui.find(field).value().unwrap_or_default().to_owned()
}

fn is_disabled(ui: &mut Ui, button: &str) -> bool {
    ui.find(button).disabled() == Some(true)
}

fn error(ui: &mut Ui) -> Option<String> {
    let alerts = ui.elements().into_iter().filter(|one| one.role() == Some(gpui_kit::Role::Alert));
    alerts.filter_map(|one| one.label().map(str::to_owned)).next()
}

fn saved(ui: &mut Ui, path: &str) -> Option<Value> {
    ui.with(|_, cx| memory::get(&format!("gg.pull-draft.{path}.topic"), cx))
}

fn sent(host: &Host, path: &str) -> Vec<Value> {
    let posts = host.requests().into_iter().filter(|one| one.method == "POST" && one.path == path);
    posts.map(|one| one.json()).collect()
}

#[gpui_kit::test]
fn without_targets_the_website_opens(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 1);
    git(&path, &["remote", "set-url", "origin", "https://codeberg.org/example/shop.git"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "it is closed", |ui| !ui.is_open());
    assert_eq!(ui.opened(), ["https://codeberg.org/example/shop"]);
}

#[gpui_kit::test]
fn the_spelling_of_the_text_is_checked(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    has_dictionary(cx);
    let (mut ui, _) = opened(&place, &path, cx);
    let has_guesses = |ui: &mut Ui, field: &str| {
        ui.click(field);
        ui.press("ctrl-a");
        ui.write("wrogn");
        ui.press("shift-f10");
        let has_any = ui.has("Add to dictionary");
        ui.press("escape");
        has_any
    };
    assert!(has_guesses(&mut ui, TEXT));
    assert!(!has_guesses(&mut ui, TITLE), "only the text has it");
}

#[gpui_kit::test]
fn what_cannot_be_loaded_can_be_tried_again(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 1);
    host.answers("GET", REPO, 500, json!({ "message": "not now" }));
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "why not", |ui| error(ui).is_some());
    host.answers("GET", REPO, 200, json!({ "default_branch": "main" }));
    ui.click("Retry");
    shows(&mut ui, "the form", |ui| ui.has(TITLE));
    assert_eq!(ui.focused(), [TITLE]);
    ui.press("escape");
    assert!(!ui.is_open());
}

#[gpui_kit::test]
fn the_parent_of_a_fork_is_chosen_first(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 1);
    is_fork(&host);
    let (mut ui, _) = opened(&place, &path, cx);
    assert!(ui.has("example/shop"), "from where");
    assert_eq!(value(&mut ui, "Target repository"), "them/shop");
    assert_eq!(value(&mut ui, "Target branch"), "develop");
    ui.click("Target repository");
    ui.press("up");
    ui.press("enter");
    assert_eq!(value(&mut ui, "Target repository"), "example/shop");
    assert_eq!(value(&mut ui, "Target branch"), "main");
    shows(&mut ui, "what is new", |ui| ui.has("Commits not in main yet: 1"));
    // Into itself there is nothing to merge.
    ui.click("Branch to merge");
    ui.press("home");
    ui.press("down");
    ui.press("enter");
    assert_eq!(value(&mut ui, "Branch to merge"), "main");
    assert_eq!(value(&mut ui, "Target branch"), "Choose a branch…");
}

#[gpui_kit::test]
fn one_commit_fills_title_and_text(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 1);
    host.answers("POST", PULLS, 201, pull(7, "https://github.invalid/example/shop/pull/7"));
    let (mut ui, _) = opened(&place, &path, cx);
    shows(&mut ui, "what the commit says", |ui| value(ui, TITLE) == "Change 1");
    assert_eq!(value(&mut ui, TEXT), "Because of 1");
    assert_eq!(saved(&mut ui, &path), None, "nobody has typed that");
    ui.click(DRAFT);
    ui.click("Create draft");
    shows(&mut ui, "it is closed", |ui| !ui.is_open());
    let wanted = json!({
        "title": "Change 1", "body": "Because of 1", "head": "topic", "base": "main", "draft": true,
    });
    assert_eq!(sent(&host, PULLS), [wanted]);
}

#[gpui_kit::test]
fn what_was_typed_stays_until_it_is_sent(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    let (mut ui, model) = opened(&place, &path, cx);
    shows(&mut ui, "what is new", |ui| ui.has("Commits not in main yet: 2"));
    assert_eq!(value(&mut ui, TITLE), "");
    assert_eq!(ui.focused(), [TITLE]);
    ui.press("ctrl-enter");
    assert_eq!(sent(&host, PULLS), [Value::Null; 0], "it needs a title");
    ui.write("Half a ti");
    ui.press("escape");
    assert_eq!(saved(&mut ui, &path), Some(json!({ "title": "Half a ti", "body": "" })));
    open(&mut ui, &model);
    shows(&mut ui, "the form", |ui| ui.has(TITLE));
    assert_eq!(value(&mut ui, TITLE), "Half a ti");
}

#[gpui_kit::test]
fn escape_does_not_close_while_it_is_sent(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 1);
    host.answers("POST", PULLS, 201, pull(7, "https://github.invalid/example/shop/pull/7"));
    let (mut ui, _) = opened(&place, &path, cx);
    shows(&mut ui, "what the commit says", |ui| value(ui, TITLE) == "Change 1");
    let gate = host.holds(PULLS);
    ui.press("enter");
    until(ui.cx, "it is sent", |_| sent(&host, PULLS).len() == 1);
    ui.press("escape");
    assert!(ui.is_open());
    assert!(is_disabled(&mut ui, "Cancel"));
    // Neither twice nor changed on its way.
    ui.write("x");
    ui.press("enter");
    ui.press("ctrl-enter");
    assert_eq!(value(&mut ui, TITLE), "Change 1");
    gate.open();
    shows(&mut ui, "it is closed", |ui| !ui.is_open());
    assert_eq!(sent(&host, PULLS).len(), 1);
}

#[gpui_kit::test]
fn an_error_stays_in_the_form(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    host.answers("POST", PULLS, 422, json!({ "message": "There is one already" }));
    let (mut ui, _) = opened(&place, &path, cx);
    ui.write("Do it");
    ui.press("enter");
    shows(&mut ui, "why not", |ui| error(ui).is_some_and(|error| error.contains("There is one already")));
    assert_eq!(value(&mut ui, TITLE), "Do it");
    assert!(saved(&mut ui, &path).is_some());
    assert!(!is_disabled(&mut ui, "Cancel"));
}

/// The core has another account than the one that has seen the branches.
#[gpui_kit::test]
fn nothing_goes_out_with_another_account(cx: &mut TestAppContext) {
    const PROFILE: &str = "Nothing was sent or changed, because another profile is active by now.";
    const ACCOUNT: &str = "Nothing was sent or changed, because the account is not the one this was loaded with. Refresh and try again.";
    for (change, why) in [("profile", PROFILE), ("login", ACCOUNT), ("server", ACCOUNT)] {
        let (place, host) = (Place::new(cx), Host::start());
        let path = repo(&place, &host, 2);
        let other = place.other_profile_at(&host, "github", cx);
        host.answers("POST", PULLS, 201, pull(7, "https://github.invalid/example/shop/pull/7"));
        let (mut ui, model) = opened(&place, &path, cx);
        ui.write("Do it");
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
        ui.press("enter");
        shows(&mut ui, change, |ui| error(ui).as_deref() == Some(why));
        assert_eq!(sent(&host, PULLS).len(), 0, "{change}");
        assert_eq!(value(&mut ui, TITLE), "Do it");
        assert_eq!(saved(&mut ui, &path), Some(json!({ "title": "Do it", "body": "" })));

        // With the form open anew it goes to the new login, with the same text.
        if change == "login" {
            ui.press("escape");
            shows(&mut ui, "it is closed", |ui| !ui.is_open());
            open(&mut ui, &model);
            shows(&mut ui, "the form", |ui| ui.has(TITLE));
            assert_eq!(value(&mut ui, TITLE), "Do it");
            ui.press("enter");
            shows(&mut ui, "it is sent", |ui| !ui.is_open());
            let all = host.requests();
            let sent: Vec<_> = all.iter().filter(|request| request.method == "POST").collect();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].header("authorization"), Some("Bearer a-new-token"));
        }
    }
}

#[gpui_kit::test]
fn afterwards_it_is_shown_or_opened(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    let url = "https://github.invalid/example/shop/pull/7";
    host.answers("POST", PULLS, 201, pull(7, url));
    let (mut ui, model) = opened(&place, &path, cx);
    ui.write("Do it");
    ui.press("ctrl-enter");
    shows(&mut ui, "it is closed", |ui| !ui.is_open());
    assert_eq!(saved(&mut ui, &path), None);
    shows(&mut ui, "it is shown in the sidebar", |ui| ui.has("#7 Do it"));
    assert_eq!(ui.opened(), [""; 0]);

    // The lists have what is at `origin`, and nothing of its parent.
    is_fork(&host);
    let url = "https://github.invalid/them/shop/pull/8";
    host.answers("POST", &format!("{PARENT}/pulls"), 201, pull(8, url));
    is_read(&mut ui, &model);
    open(&mut ui, &model);
    shows(&mut ui, "the form", |ui| ui.has(TITLE));
    ui.write("For them");
    ui.press("enter");
    shows(&mut ui, "it is closed", |ui| !ui.is_open());
    assert_eq!(ui.opened(), [url]);
    let sent = sent(&host, &format!("{PARENT}/pulls"));
    assert_eq!((&sent[0]["head"], &sent[0]["base"]), (&json!("example:topic"), &json!("develop")));
    fold(&mut ui, "pulls", true);
    assert!(!ui.has("#8 Do it"));
}

#[gpui_kit::test]
fn it_goes_to_the_account_that_has_seen_the_branches(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    host.answers("POST", PULLS, 201, pull(7, "https://github.invalid/example/shop/pull/7"));
    let (mut ui, _) = opened(&place, &path, cx);
    ui.write("Do it");
    git(&path, &["remote", "set-url", "origin", &host.url("/example/other.git")]);
    ui.press("enter");
    shows(&mut ui, "it is closed", |ui| !ui.is_open());
    assert_eq!(sent(&host, PULLS).len(), 1);
}

#[gpui_kit::test]
fn written_text_can_be_stopped_and_undone(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    has_ai(&host);
    writes(&host, "Better\n\nReasons");
    let (mut ui, _) = opened(&place, &path, cx);
    shows(&mut ui, "what is new", |ui| ui.has("Commits not in main yet: 2"));
    ui.write("Mine");
    let gate = host.holds(AI);
    has_it_written(&mut ui);
    until(ui.cx, "it is asked", |_| host.count("POST", AI) == 1);
    let asked = sent(&host, AI)[0]["messages"].to_string();
    assert!(asked.contains("Branch: topic\\nInto: main\\n"), "{asked}");
    assert!(is_disabled(&mut ui, "Target branch"));
    ui.click("Stop writing");
    gate.open();
    wait(ui.cx, 200);
    assert_eq!(value(&mut ui, TITLE), "Mine");

    has_it_written(&mut ui);
    shows(&mut ui, "the text", |ui| value(ui, TITLE) == "Better");
    assert_eq!(value(&mut ui, TEXT), "Reasons");
    assert_eq!(saved(&mut ui, &path), Some(json!({ "title": "Better", "body": "Reasons" })));
    ui.click("Undo");
    assert_eq!((value(&mut ui, TITLE), value(&mut ui, TEXT)), ("Mine".into(), String::new()));

    host.answers("POST", AI, 500, json!({ "error": { "message": "no" } }));
    has_it_written(&mut ui);
    shows(&mut ui, "why not", |ui| error(ui).is_some());
    assert_eq!(value(&mut ui, TITLE), "Mine");
}

/// As soon as there are settings to lead to, also while there is nothing to
/// write about.
/// It may only have thought, or answered with nothing but a title without one.
#[gpui_kit::test]
fn an_empty_text_replaces_nothing(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    has_ai(&host);
    writes(&host, "Title:");
    let (mut ui, _) = opened(&place, &path, cx);
    shows(&mut ui, "what is new", |ui| ui.has("Commits not in main yet: 2"));
    ui.write("Mine");
    has_it_written(&mut ui);
    shows(&mut ui, "why there is none", |ui| error(ui).is_some());
    assert_eq!(value(&mut ui, TITLE), "Mine");
    assert_eq!(saved(&mut ui, &path), Some(json!({ "title": "Mine", "body": "" })));
}

#[gpui_kit::test]
fn without_a_provider_the_settings_are_offered(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 0);
    let (mut ui, model) = opened(&place, &path, cx);
    assert!(!ui.has("Write with AI"));
    assert_eq!(ui.has("Set up AI"), settings::IS_THERE);
    if !settings::IS_THERE {
        return;
    }
    assert!(!is_disabled(&mut ui, "Set up AI"));
    ui.click(TITLE);
    ui.write("Mine");
    ui.click("Set up AI");
    assert!(!ui.is_open());
    model.read_with(ui.cx, |model, _| assert!(model.page() == Page::Settings(SettingsTab::Ai)));
    assert_eq!(saved(&mut ui, &path), Some(json!({ "title": "Mine", "body": "" })));
}

#[gpui_kit::test]
fn a_form_that_is_closed_gets_no_text(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    has_ai(&host);
    writes(&host, "Better\n\nReasons");
    let (mut ui, model) = opened(&place, &path, cx);
    shows(&mut ui, "what is new", |ui| ui.has("Commits not in main yet: 2"));
    ui.write("Mine");
    let gate = host.holds(AI);
    has_it_written(&mut ui);
    until(ui.cx, "it is asked", |_| host.count("POST", AI) == 1);
    ui.press("escape");
    assert!(!ui.is_open());
    gate.open();
    wait(ui.cx, 200);
    assert_eq!(saved(&mut ui, &path), Some(json!({ "title": "Mine", "body": "" })));
    open(&mut ui, &model);
    shows(&mut ui, "the form", |ui| ui.has(TITLE));
    assert_eq!(value(&mut ui, TITLE), "Mine");
}

/// What is new is told from the last fetch.
#[gpui_kit::test]
fn a_form_fetches_when_it_opens(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 1);
    place.mirror(&path);
    let is_fetched = || std::path::Path::new(&path).join(".git/refs/remotes/mirror/main").exists();
    let mut settings = Settings::load().unwrap();
    settings.ui.sync.minutes = 0;
    settings.save().unwrap();
    let (mut ui, model) = start(&place, &[&path], cx);
    wait(ui.cx, 100);
    assert!(!is_fetched());
    open(&mut ui, &model);
    until(ui.cx, "the fetch", |_| is_fetched());
}

fn switch(ui: &mut Ui, model: &Entity<AppModel>, to: &str) {
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(to, cx)));
    until(ui.cx, "it is switched", |cx| model.read_with(cx, |model, _| !model.is_switching()));
}

/// It is still asked where the branch can go.
#[gpui_kit::test]
fn another_profile_does_not_get_the_form(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    let other = place.other_profile_at(&host, "github", cx);
    let (mut ui, model) = start(&place, &[&path], cx);
    let gate = host.holds(REPO);
    open(&mut ui, &model);
    until(ui.cx, "it asks", |_| host.count("GET", REPO) == 1);
    switch(&mut ui, &model, &other);
    gate.open();
    wait(ui.cx, 200);
    assert!(!ui.has(TITLE) && error(&mut ui).is_none());
}

/// That it is there is told, but nobody is led to it.
#[gpui_kit::test]
fn what_is_created_is_told_also_in_another_profile(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = repo(&place, &host, 2);
    is_fork(&host);
    let other = place.other_profile_at(&host, "github", cx);
    let into = format!("{PARENT}/pulls");
    host.answers("POST", &into, 201, pull(8, "https://github.invalid/them/shop/pull/8"));
    let (mut ui, model) = opened(&place, &path, cx);
    ui.write("For them");
    let gate = host.holds(&into);
    ui.press("enter");
    until(ui.cx, "it is sent", |_| sent(&host, &into).len() == 1);
    switch(&mut ui, &model, &other);
    gate.open();
    shows(&mut ui, "that it is there", |ui| ui.has("Pull request #8 created."));
    assert!(!ui.is_open());
    assert_eq!(ui.opened(), [""; 0]);
}
