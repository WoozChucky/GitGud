//! What comes from servers. There is one of the tests here, and the way to all
//! others is closed.

mod common;

use common::host::Host;
use common::place::{runtime, until, wait, Place};
use common::whole::{count, fold, shows, start};
use common::Ui;
use gpui_kit::TestAppContext;
use gud_app::Core;
use serde_json::{json, Value};

const PULLS: &str = "/api/v3/repos/example/shop/pulls";

fn pull(number: u64, title: &str) -> Value {
    json!({
        "number": number, "title": title, "state": "open", "draft": false, "body": "",
        "user": { "login": "ana", "avatar_url": "" },
        "head": { "ref": "topic" }, "base": { "ref": "main" },
        "html_url": "https://github.invalid/example/shop/pull/1",
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
    })
}

/// The core of a window that is open.
fn core(ui: &mut Ui) -> Core {
    ui.with(|_, cx| gitgud_native::app::AppModel::get(cx).read(cx).bridge().core().clone())
}

#[gpui_kit::test]
fn the_window_reads_from_the_test_host(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    host.answers("GET", PULLS, 200, json!([pull(1, "One"), pull(2, "Two")]));
    let gate = host.holds(PULLS);
    let (mut ui, _) = start(&place, &[&path], cx);
    fold(&mut ui, "pulls", true);
    until(ui.cx, "it is asked", |_| host.count("GET", PULLS) == 1);
    let asked = host.requests().pop().unwrap();
    assert_eq!(asked.header("authorization"), Some("Bearer the-token"));
    wait(ui.cx, 50);
    assert_eq!(count(&mut ui, "pulls"), None, "nothing is known yet");
    gate.open();
    shows(&mut ui, "the number is in the heading", |ui| count(ui, "pulls").as_deref() == Some("2"));
}

#[gpui_kit::test]
fn a_section_asks_only_when_it_is_open(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    host.answers("GET", PULLS, 500, json!({ "message": "not now" }));
    let (mut ui, model) = start(&place, &[&path], cx);
    let accounts_change =
        |ui: &mut Ui| ui.with(|_, cx| model.update(cx, |model, cx| model.accounts_changed(cx)));
    accounts_change(&mut ui);
    wait(ui.cx, 200);
    assert_eq!(host.requests(), [], "nobody has opened a section");

    fold(&mut ui, "pulls", true);
    shows(&mut ui, "what went wrong", |ui| ui.has("Couldn't load"));
    assert_eq!(host.count("GET", PULLS), 1);
    host.answers("GET", PULLS, 200, json!([pull(1, "One")]));
    ui.click("Retry");
    shows(&mut ui, "it is there now", |ui| count(ui, "pulls").as_deref() == Some("1"));

    // Closed it knows what was there, until that can be of another account.
    fold(&mut ui, "pulls", false);
    assert_eq!(count(&mut ui, "pulls").as_deref(), Some("1"));
    accounts_change(&mut ui);
    assert_eq!(count(&mut ui, "pulls"), None);
    wait(ui.cx, 200);
    let asked = host.requests().len();
    assert_eq!(asked, 2, "nobody sees it");
    fold(&mut ui, "pulls", true);
    until(ui.cx, "it asks again", |_| host.requests().len() == asked + 1);
}

/// Every server GitGud knows, by what the core says of it.
#[gpui_kit::test]
fn each_server_can_be_the_test_host(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let list = json!([]);
    for (provider, path, answer) in [
        ("github", PULLS, list.clone()),
        ("gitlab", "/api/v4/projects/example%2Fshop/merge_requests", list.clone()),
        ("bitbucket", "/bitbucket/repositories/example/shop/pullrequests", json!({ "values": [] })),
        (
            "azure-devops",
            "/azure/example/project/_apis/git/repositories/shop/pullrequests",
            json!({ "value": [] }),
        ),
        ("codeberg", "/codeberg/repos/example/shop/pulls", list),
    ] {
        let host = Host::start();
        let origin = place.connected_to(&host, provider);
        let repo = place.empty_repo(provider);
        common::place::git(&repo, &["remote", "add", "origin", &origin]);
        host.answers("GET", path, 200, answer);
        let model = place.model(cx);
        let core = model.read_with(cx, |model, _| model.bridge().core().clone());
        let pulls = runtime().block_on(core.repo_pulls(repo, "open".into(), None));
        assert_eq!(pulls.map(|pulls| pulls.len()), Ok(0), "{provider}: {:?}", host.requests());
        // The next one is not on this server.
        let mut settings = gud_store::Settings::load().unwrap();
        settings.change(|settings| settings.hosting = Default::default()).unwrap();
    }
}

#[gpui_kit::test]
fn no_test_reaches_another_address(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, _) = start(&place, &[&path], cx);
    let core = core(&mut ui);
    let picture = runtime().block_on(core.picture("https://gitgud.invalid/a.png".into())).unwrap_err();
    let avatar = runtime().block_on(core.avatar("somebody@gitgud.invalid".into())).unwrap_err();
    for error in [picture, avatar] {
        assert!(!error.contains("dns"), "it was looked up: {error}");
    }
    for url in ["https://gitgud.invalid/shop.git", "ssh://git@gitgud.invalid/shop.git"] {
        let git = std::process::Command::new("git").args(["ls-remote", url]).output().unwrap();
        let said = String::from_utf8_lossy(&git.stderr);
        assert!(said.contains("not allowed"), "{url}: {said}");
    }
}
