//! What comes from servers. There is one of the tests here, and the way to all
//! others is closed.

mod common;

use common::host::Host;
use common::place::{soon, until, wait, Place};
use common::whole::{count, fold, shows, start};
use common::Ui;
use gitgud_native::app::{unsent, AppModel, DraftKey};
use gitgud_native::hosting::HostList;
use gpui_kit::{AppContext as _, Entity, TestAppContext, Window};
use gud_app::hosting::Host as Seen;
use gud_app::Core;
use gud_integrations::PullRequest;
use gud_ui_core::hosting::{Problem, Why};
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
    for (provider, path, body) in [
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
        host.answers("GET", path, 200, body);
        let model = place.model(cx);
        let core = model.read_with(cx, |model, _| model.bridge().core().clone());
        let profile = core.list_profiles().unwrap().active;
        let status = soon(core.integrations_status(profile.into(), repo)).unwrap();
        let pulls = soon(core.repo_pulls(status.host.unwrap(), "open".into(), None));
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
    let picture = soon(core.picture("https://gitgud.invalid/a.png".into())).unwrap_err();
    let avatar = soon(core.avatar("somebody@gitgud.invalid".into())).unwrap_err();
    for error in [picture, avatar] {
        assert!(!error.contains("dns"), "it was looked up: {error}");
    }
    for url in ["https://gitgud.invalid/shop.git", "ssh://git@gitgud.invalid/shop.git"] {
        let git = std::process::Command::new("git").args(["ls-remote", url]).output().unwrap();
        let said = String::from_utf8_lossy(&git.stderr);
        assert!(said.contains("not allowed"), "{url}: {said}");
    }
}

const COMMENTS: &str = "/api/v3/repos/example/shop/issues/1/comments";
const OTHER_PROFILE: &str = "Nothing was sent or changed, because another profile is active by now.";

/// Two profiles with accounts of their own have the same repository, and the
/// list of the first is there.
struct Two<'a> {
    ui: Ui<'a>,
    model: Entity<AppModel>,
    list: Entity<HostList<PullRequest>>,
    work: String,
}

impl<'a> Two<'a> {
    fn start(place: &Place, host: &Host, cx: &'a mut TestAppContext) -> Self {
        let path = place.repo_at(host, "github");
        let work = place.other_profile_at(host, "github", cx);
        host.answers("GET", PULLS, 200, json!([pull(1, "One")]));
        let comment = json!({ "id": 1, "user": { "login": "ana", "avatar_url": "" }, "body": "mine",
            "created_at": "2026-01-01T00:00:00Z", "html_url": "https://github.invalid/1" });
        host.answers("POST", COMMENTS, 201, comment);
        let (mut ui, model) = start(place, &[&path], cx);
        let repo = model.read_with(ui.cx, |model, _| model.active().unwrap().clone());
        let list = ui.with(|_, cx| {
            cx.new(|_| {
                HostList::new(
                    &repo,
                    |core, host| async move { core.repo_pulls(host, "open".into(), None).await },
                )
            })
        });
        ui.with(|_, cx| list.update(cx, |list, cx| list.ask(Why::Shown, true, cx)));
        until(ui.cx, "it is listed", |cx| list.read_with(cx, |list, _| list.list().count() == Some(1)));
        Self { ui, model, list, work }
    }

    fn seen(&mut self) -> Seen {
        self.list.read_with(self.ui.cx, |list, _| list.host().unwrap().clone())
    }

    fn write(&mut self, seen: &Seen) -> DraftKey {
        let key = DraftKey::at(seen, "pull 1");
        self.ui.with(|_, cx| unsent(cx).update(cx, |unsent, cx| unsent.write(&key, "mine".into(), cx)));
        key
    }

    /// Presses Send for what is written, and `then` something else at once.
    fn send(&mut self, seen: &Seen, then: impl FnOnce(&mut Window, &mut gpui_kit::App)) {
        let (key, seen) = (DraftKey::at(seen, "pull 1"), seen.clone());
        let core = core(&mut self.ui);
        self.ui.with(|window, cx| {
            let send = move |text: String, cx: &mut gpui_kit::App| {
                let sent = core.run(move |core| async move { core.repo_pr_comment(seen, 1, text).await });
                cx.background_executor().spawn(sent)
            };
            unsent(cx).update(cx, |unsent, cx| unsent.send(&key, send, |_, _| (), cx));
            then(window, cx);
        });
    }

    /// What is typed, once it is known whether it arrived.
    fn left(&mut self, key: &DraftKey) -> String {
        until(self.ui.cx, "it is over", |cx| cx.update(|cx| !unsent(cx).read(cx).is_sending(key)));
        self.ui.with(|_, cx| unsent(cx).read(cx).text(key).to_string())
    }

    fn switch(&mut self) {
        let (model, work) = (self.model.clone(), self.work.clone());
        self.ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&work, cx)));
    }

    fn is_switched(&mut self) {
        let (model, work) = (self.model.clone(), self.work.clone());
        until(self.ui.cx, "the other profile shows", |cx| {
            model.read_with(cx, |model, _| !model.is_switching() && model.profile_id().as_str() == work)
        });
    }
}

/// The logins that comments came with.
fn commented_by(host: &Host) -> Vec<String> {
    let requests = host.requests();
    let sent = requests.iter().filter(|request| request.line() == format!("POST {COMMENTS}"));
    sent.map(|request| request.header("authorization").unwrap_or_default().to_owned()).collect()
}

/// Send first and then another profile, at once and while the host thinks.
#[gpui_kit::test]
fn a_comment_goes_out_with_the_account_that_was_seen(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut two = Two::start(&place, &host, cx);
    let (seen, gate) = (two.seen(), host.holds(COMMENTS));
    let key = two.write(&seen);
    two.send(&seen, |_, _| ());
    until(two.ui.cx, "it is on its way", |_| host.count("POST", COMMENTS) == 1);
    two.switch();
    two.is_switched();
    gate.open();
    assert_eq!(two.left(&key), "", "it arrived");
    assert_eq!(commented_by(&host), ["Bearer the-token"]);
}

#[gpui_kit::test]
fn a_comment_never_takes_the_account_of_the_next_profile(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut two = Two::start(&place, &host, cx);
    let seen = two.seen();
    let key = two.write(&seen);
    let (model, work) = (two.model.clone(), two.work.clone());
    two.send(&seen, move |_, cx| model.update(cx, |model, cx| model.switch_profile(&work, cx)));
    two.is_switched();
    let left = two.left(&key);
    // Either is right: it was the first in the core, or it was not sent.
    match commented_by(&host).as_slice() {
        [] => assert_eq!(left, "mine"),
        sent => assert_eq!((sent, left.as_str()), (&["Bearer the-token".to_owned()][..], "")),
    }
}

/// The core has the next profile, and the one before still shows.
#[gpui_kit::test]
fn a_comment_is_not_sent_while_another_profile_comes(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut two = Two::start(&place, &host, cx);
    let seen = two.seen();
    let key = two.write(&seen);
    let work = two.work.clone();
    core(&mut two.ui).switch_profile(work.clone()).unwrap();
    assert_ne!(two.model.read_with(two.ui.cx, |model, _| model.profile_id()).as_str(), work);
    two.send(&seen, |_, _| ());
    assert_eq!(two.left(&key), "mine");
    assert!(two.ui.has(OTHER_PROFILE));
    assert_eq!(commented_by(&host), [""; 0]);

    // What is typed for one profile is not seen in the other.
    two.switch();
    two.is_switched();
    let mut other = serde_json::to_value(&seen).unwrap();
    other["profile"] = json!(work);
    let other = DraftKey::at(&serde_json::from_value(other).unwrap(), "pull 1");
    assert_eq!((two.left(&other).as_str(), two.left(&key).as_str()), ("", "mine"));
}

#[gpui_kit::test]
fn a_comment_is_not_sent_with_a_token_that_was_replaced(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut two = Two::start(&place, &host, cx);
    let seen = two.seen();
    let key = two.write(&seen);
    gud_store::Settings::load().unwrap().vault().set_token("github", "a-new-token").unwrap();
    two.send(&seen, |_, _| ());
    assert_eq!(two.left(&key), "mine");
    let told = "Nothing was sent or changed, because the account is not the one this was loaded with. Refresh and try again.";
    assert!(two.ui.has(told));
    assert_eq!(commented_by(&host), [""; 0]);

    // After a refresh it is the new account, and the text is still there.
    let list = two.list.clone();
    two.ui.with(|_, cx| list.update(cx, |list, cx| list.ask(Why::Refresh, true, cx)));
    until(two.ui.cx, "it is seen with the new one", |cx| {
        list.read_with(cx, |list, _| list.host().is_some_and(|host| *host != seen))
    });
    let now = two.seen();
    assert_eq!(DraftKey::at(&now, "pull 1"), key);
    two.send(&now, |_, _| ());
    assert_eq!(two.left(&key), "");
    assert_eq!(commented_by(&host), ["Bearer a-new-token"]);
}

fn seen(server: Option<&str>, provider: &str, owner: &str, name: &str, login: &str) -> DraftKey {
    let host = json!({ "profile": "work", "provider": provider, "server": server,
        "repo": { "owner": owner, "name": name }, "login": login });
    DraftKey::at(&serde_json::from_value(host).unwrap(), "pull 1")
}

fn ticket(profile: &str, tracker: &str, site: Option<&str>, login: &str) -> DraftKey {
    let account = json!({ "profile": profile, "tracker": tracker, "site": site, "login": login });
    DraftKey::on(&serde_json::from_value(account).unwrap(), "GG-7")
}

/// What is typed about one thing never shows at another one that is called the
/// same.
#[gpui_kit::test]
fn what_is_typed_belongs_to_one_place(_: &mut TestAppContext) {
    let first = seen(None, "github", "example", "shop", "a");
    assert_eq!(first, seen(None, "github", "example", "shop", "b"), "another token is no matter");
    for other in [
        seen(Some("https://git.test"), "github", "example", "shop", "a"),
        seen(None, "gitlab", "example", "shop", "a"),
        seen(None, "github", "somebody", "shop", "a"),
        seen(None, "github", "example", "store", "a"),
    ] {
        assert_ne!(first, other);
    }
    let first = ticket("work", "jira", Some("https://one.test"), "a");
    assert_eq!(first, ticket("work", "jira", Some("https://one.test"), "b"));
    for other in [
        ticket("work", "jira", Some("https://two.test"), "a"),
        ticket("work", "trello", Some("https://one.test"), "a"),
        ticket("home", "jira", Some("https://one.test"), "a"),
    ] {
        assert_ne!(first, other);
    }
}

/// The accounts are others: nothing on the screen may lead to the one before,
/// also when what was asked with it comes only now.
#[gpui_kit::test]
fn a_list_forgets_the_account_that_changed(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut two = Two::start(&place, &host, cx);
    let list = two.list.clone();
    let ask = |two: &mut Two, why, is_visible| {
        let list = list.clone();
        two.ui.with(|_, cx| list.update(cx, |list, cx| list.ask(why, is_visible, cx)));
    };
    let knows = |two: &mut Two| {
        list.read_with(two.ui.cx, |list, _| (list.host().is_some(), list.provider().is_some()))
    };
    assert_eq!(knows(&mut two), (true, true));
    ask(&mut two, Why::Changed, false);
    assert_eq!(knows(&mut two), (false, false));
    // Once in the core, and once at the server.
    two.ui.with(|_, cx| {
        list.update(cx, |list, cx| {
            list.ask(Why::Shown, true, cx);
            list.ask(Why::Changed, false, cx);
        })
    });
    wait(two.ui.cx, 300);
    assert_eq!(knows(&mut two), (false, false));
    let (gate, before) = (host.holds(PULLS), host.count("GET", PULLS));
    ask(&mut two, Why::Shown, true);
    until(two.ui.cx, "it is asked", |_| host.count("GET", PULLS) == before + 1);
    ask(&mut two, Why::Changed, false);
    gate.open();
    wait(two.ui.cx, 300);
    assert_eq!(knows(&mut two), (false, false));
}

/// Whoever asks for the provider wants to do something there.
#[gpui_kit::test]
fn a_host_without_an_account_is_no_provider_yet(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut two = Two::start(&place, &host, cx);
    gud_store::Settings::load().unwrap().vault().delete_token("github").unwrap();
    let list = two.list.clone();
    let asked = host.requests().len();
    two.ui.with(|_, cx| list.update(cx, |list, cx| list.ask(Why::Changed, true, cx)));
    until(two.ui.cx, "it is known", |cx| list.read_with(cx, |list, _| list.list().problem().is_some()));
    list.read_with(two.ui.cx, |list, _| {
        let problem = list.list().problem();
        assert!(
            matches!(problem, Some(Problem::Disconnected { host, .. }) if host == "github"),
            "{problem:?}"
        );
        assert!(list.provider().is_none() && list.host().is_none());
    });
    assert_eq!(host.requests().len(), asked, "nobody is asked without an account");
}

/// Merged here while a look for news was on its way.
#[gpui_kit::test]
fn what_was_changed_here_does_not_come_back(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut two = Two::start(&place, &host, cx);
    let (list, before, gate) = (two.list.clone(), host.count("GET", PULLS), host.holds(PULLS));
    two.ui.with(|_, cx| list.update(cx, |list, cx| list.ask(Why::Poll, true, cx)));
    until(two.ui.cx, "it is asked", |_| host.count("GET", PULLS) == before + 1);
    two.ui.with(|_, cx| list.update(cx, |list, cx| list.update(|all| all.clear(), cx)));
    until(two.ui.cx, "it is asked again", |_| host.count("GET", PULLS) == before + 2);
    let numbers = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = numbers.clone();
    let _watching = two
        .ui
        .cx
        .update(|cx| cx.observe(&list, move |list, cx| seen.borrow_mut().push(list.read(cx).list().count())));
    host.answers("GET", PULLS, 200, json!([pull(1, "One"), pull(2, "Two"), pull(3, "Three")]));
    gate.open();
    until(two.ui.cx, "the later one", |cx| list.read_with(cx, |list, _| list.list().count() == Some(3)));
    assert_eq!(*numbers.borrow(), [Some(3)], "and never the one before");
}

/// Older versions give the id of a profile that was deleted to the next one.
#[gpui_kit::test]
fn a_new_profile_does_not_see_what_another_one_typed(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut two = Two::start(&place, &host, cx);
    let mut seen = serde_json::to_value(two.seen()).unwrap();
    seen["profile"] = json!(two.work);
    let seen: Seen = serde_json::from_value(seen).unwrap();
    let key = two.write(&seen);
    // One is on its way, and fails when the next one is there.
    let other = DraftKey::at(&seen, "pull 2");
    let (fail, failed) = futures::channel::oneshot::channel::<()>();
    let of = other.clone();
    two.ui.with(|_, cx| {
        unsent(cx).update(cx, |unsent, cx| {
            unsent.write(&of, "mine too".into(), cx);
            let send = |_: String, cx: &mut gpui_kit::App| {
                cx.background_executor().spawn(async move {
                    let _ = failed.await;
                    Err::<(), _>("too late".to_owned())
                })
            };
            unsent.send(&of, send, |_, _| (), cx);
        })
    });
    core(&mut two.ui).delete_profile(two.work.clone()).unwrap();
    // They do not note which ones are gone.
    let file = gud_store::Settings::dir().join("profiles.toml");
    let list = std::fs::read_to_string(&file).unwrap();
    let noted = format!("gone = [\"{}\"]\n", two.work);
    assert!(list.contains(&noted), "{list}");
    std::fs::write(&file, list.replace(&noted, "")).unwrap();
    let draft = gud_store::ProfileDraft { name: "Work".into(), ..Default::default() };
    let model = two.model.clone();
    two.ui.with(|_, cx| model.update(cx, |model, cx| model.create_profile(draft, cx).detach()));
    two.is_switched();
    let text = |two: &mut Two, key: &DraftKey| {
        let state = |cx: &mut gpui_kit::App| {
            let unsent = unsent(cx).read(cx);
            (unsent.text(key).to_string(), unsent.is_sending(key))
        };
        two.ui.with(|_, cx| state(cx))
    };
    for key in [&key, &other] {
        assert_eq!(text(&mut two, key), (String::new(), false));
    }
    let _ = fail.send(());
    wait(two.ui.cx, 50);
    assert_eq!(text(&mut two, &other), (String::new(), false));
    assert!(!two.ui.has("too late"));
}

#[gpui_kit::test]
fn settings_are_not_changed_while_another_profile_comes(cx: &mut TestAppContext) {
    let (place, host) = (Place::new(cx), Host::start());
    let mut two = Two::start(&place, &host, cx);
    let before = two.ui.with(|_, cx| gitgud_native::app::settings(cx).sync.minutes);
    let (model, work) = (two.model.clone(), two.work.clone());
    two.ui.with(|_, cx| {
        model.update(cx, |model, cx| {
            model.switch_profile(&work, cx);
            assert!(model.is_switching());
            model.change_settings(|settings| settings.sync.minutes = before + 7, cx);
        });
    });
    two.is_switched();
    assert!(two.ui.has(OTHER_PROFILE));
    assert_eq!(two.ui.with(|_, cx| gitgud_native::app::settings(cx).sync.minutes), before);
}
