//! A new version of GitGud, from the first look to its installer, with a
//! server on this computer.

mod common;

use common::place::{until, wait, write, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::app::{notices, AppModel};
use gpui_kit::{Entity, TestAppContext};
use gud_app::Core;
use gud_ui_core::notices::Facts;
use gud_update::testing::Feed;
use gud_update::Ready;
use serde_json::json;

const AVAILABLE: &str = "Update available: v2.0.0.";
const READY: &str = "GitGud v2.0.0 is ready";
const INSTALL: &str = "Install and restart";

/// GitGud with a repository open, and a server with version 2.0.0.
fn updating<'a>(place: &Place, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>, Feed, String) {
    let path = place.repo("a");
    let feed = Feed::serve().unwrap();
    let (mut ui, model) = start(place, &[&path], cx);
    core(&mut ui, &model).use_updater(feed.updater("1.5.0"), None);
    (ui, model, feed, path)
}

fn core(ui: &mut Ui, model: &Entity<AppModel>) -> Core {
    model.read_with(ui.cx, |model, _| model.bridge().core().clone())
}

/// Looks for updates and says whether there was an answer.
fn look(ui: &mut Ui, model: &Entity<AppModel>, announce: bool) -> bool {
    let mut look = ui.with(|_, cx| model.update(cx, |model, cx| model.check_for_update(announce, cx)));
    let mut answer = None;
    until(ui.cx, "there is no answer", |_| {
        answer = futures::FutureExt::now_or_never(&mut look);
        answer.is_some()
    });
    ui.with(|_, _| ());
    answer.unwrap()
}

/// Which versions the bell has, and which of them are unread.
fn told(ui: &mut Ui) -> Vec<(String, bool)> {
    let all = ui.with(|_, cx| notices(cx).read(cx).items().to_vec());
    let update = |facts| if let Facts::Update { version } = facts { Some(version) } else { None };
    all.into_iter().filter_map(|notice| Some((update(notice.facts)?, !notice.read))).collect()
}

#[gpui_kit::test]
fn a_version_is_told_once(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, ..) = updating(&place, cx);
    assert!(!ui.has(AVAILABLE));
    assert!(look(&mut ui, &model, false));
    assert!(ui.has(AVAILABLE) && ui.has("Notifications, 1 unread"));
    assert_eq!(told(&mut ui), [("2.0.0".into(), true)]);
    // Deleted, it does not come again, but the button stays.
    ui.with(|_, cx| notices(cx).update(cx, |all, cx| all.change(cx, |all| all.clear())));
    assert!(look(&mut ui, &model, false));
    assert_eq!((told(&mut ui), ui.has(AVAILABLE)), (vec![], true));
}

#[gpui_kit::test]
fn an_older_one_told_before_is_settled(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, ..) = updating(&place, cx);
    let older = Facts::Update { version: "1.9.0".into() };
    ui.with(|_, cx| notices(cx).update(cx, |all, cx| all.add(older, false, cx)));
    look(&mut ui, &model, false);
    assert_eq!(told(&mut ui), [("2.0.0".into(), true), ("1.9.0".into(), false)]);
}

/// The first look comes by itself, a moment after the start. One without an
/// answer is repeated sooner than one with it.
#[gpui_kit::test]
fn it_looks_by_itself(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, feed, _) = updating(&place, cx);
    feed.go_offline(true);
    let start = std::time::Instant::now();
    ui.with(|_, cx| model.update(cx, |model, cx| model.watch_for_updates(cx)));
    wait(ui.cx, 200);
    if start.elapsed().as_secs() < 2 {
        assert_eq!(feed.asked(), [0, 0], "not while everything else starts");
    }
    ui.wait(3_000);
    until(ui.cx, "it never looks", |_| feed.asked() == [1, 0]);
    // Nobody asked, so nobody hears that it failed.
    wait(ui.cx, 200);
    assert!(!ui.has(AVAILABLE) && ui.has("Notifications"));
    feed.go_offline(false);
    ui.wait(10 * 60_000);
    shows(&mut ui, "it does not look again", |ui| ui.has(AVAILABLE));
    ui.wait(10 * 60_000);
    wait(ui.cx, 200);
    assert_eq!(feed.asked(), [2, 0], "once in some hours is enough");
}

#[gpui_kit::test]
fn who_asks_gets_an_answer(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let feed = Feed::serve().unwrap();
    let (mut ui, model) = start(&place, &[&path], cx);
    core(&mut ui, &model).use_updater(feed.updater("2.0.0"), None);
    assert!(look(&mut ui, &model, true));
    let version = env!("CARGO_PKG_VERSION");
    assert!(ui.has(&format!("You're on the latest version (v{version}).")));
    feed.go_offline(true);
    assert!(!look(&mut ui, &model, true));
    let errors = ui.with(|_, cx| notices(cx).read(cx).items().to_vec());
    let Facts::Error { text } = &errors[0].facts else { panic!("{errors:?}") };
    assert!(text.starts_with("The update server could not be reached: "), "{text}");
}

#[gpui_kit::test]
fn it_is_downloaded_first_and_asked_then(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, feed, _) = updating(&place, cx);
    look(&mut ui, &model, false);
    feed.hold(true);
    ui.click(AVAILABLE);
    let half = "Downloading update… 48%";
    shows(&mut ui, "half of it is there", |ui| ui.has(half));
    assert_eq!((ui.find(half).disabled(), ui.is_open()), (Some(true), false), "work goes on meanwhile");
    feed.hold(false);
    shows(&mut ui, "it is there", |ui| ui.has(READY));
    ui.click("Cancel");
    assert!(ui.has(AVAILABLE) && !ui.is_open());

    // From the bell, and it is not downloaded again.
    ui.click("Notifications, 1 unread");
    ui.click("GitGud 2.0.0 is available.");
    shows(&mut ui, "it asks again", |ui| ui.has(READY));
    assert_eq!(feed.asked()[1], 1);
    // The file of this test is no program.
    ui.click(INSTALL);
    shows(&mut ui, "it says why", |ui| {
        let all = ui.with(|_, cx| notices(cx).read(cx).items().to_vec());
        all.iter().any(|notice| {
            matches!(&notice.facts, Facts::Error { text } if text.starts_with("The installer could not be started: "))
        })
    });
    ui.click("Close"); // the message lies on the button
    ui.click(AVAILABLE);
    shows(&mut ui, "it can be tried again", |ui| ui.has(READY));
}

#[gpui_kit::test]
fn a_download_that_fails_can_be_tried_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, feed, _) = updating(&place, cx);
    look(&mut ui, &model, false);
    feed.go_offline(true);
    ui.click(AVAILABLE);
    shows(&mut ui, "it says why", |ui| {
        ui.with(|_, cx| notices(cx).read(cx).items().len()) == 2 // with the new version
    });
    assert!(!ui.is_open() && ui.find(AVAILABLE).disabled() != Some(true));
    feed.go_offline(false);
    ui.click("Close"); // the message lies on the button
    ui.click(AVAILABLE);
    shows(&mut ui, "it is there", |ui| ui.has(READY));
}

/// `where.exe` of Windows, which ends at once whatever it is asked.
fn harmless_installer() -> Ready {
    // An installer stays where it was started.
    let temp = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("installers");
    std::fs::create_dir_all(&temp).unwrap();
    for name in ["TMP", "TEMP"] {
        std::env::set_var(name, &temp);
    }
    let windows = std::env::var_os("SystemRoot").unwrap();
    let program = std::path::Path::new(&windows).join(r"System32\where.exe");
    Ready::unverified("2.0.0", std::fs::read(program).unwrap())
}

/// Goes on with an update that is downloaded.
fn install(ui: &mut Ui) {
    ui.click(AVAILABLE);
    shows(ui, "it asks", |ui| ui.has(READY));
    ui.click(INSTALL);
}

#[gpui_kit::test]
fn it_waits_for_git(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, _, path) = updating(&place, cx);
    look(&mut ui, &model, false);
    ui.click(AVAILABLE);
    shows(&mut ui, "it is downloaded", |ui| ui.has(READY));
    ui.click("Cancel");
    let core = core(&mut ui, &model);
    core.use_update(harmless_installer());

    // A commit whose hook waits for a file.
    write(&path, ".git/hooks/pre-commit", "#!/bin/sh\nwhile [ ! -e go ]; do sleep 0.1; done\n");
    let of = path.clone();
    let commit = core
        .run(move |core| async move { core.commit(of, "Second".into(), Some(true), None, None, None).await });
    until(ui.cx, "it runs", |_| !core.busy().is_empty());
    install(&mut ui);
    shows(&mut ui, "it says so", |ui| ui.has("Git is still working. Install the update when it is done."));
    assert!(ui.has(AVAILABLE), "it can be tried again");
    write(&path, "go", "");
    let mut commit = commit;
    until(ui.cx, "it ends", |_| futures::FutureExt::now_or_never(&mut commit).is_some());
}

#[gpui_kit::test]
fn a_message_that_was_not_committed_is_there_after_the_update(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, ..) = updating(&place, cx);
    look(&mut ui, &model, false);
    ui.click(AVAILABLE);
    shows(&mut ui, "it is downloaded", |ui| ui.has(READY));
    ui.click("Cancel");
    core(&mut ui, &model).use_update(harmless_installer());
    ui.click("Commit summary");
    ui.write("Half done");
    install(&mut ui);
    until(ui.cx, "the installer starts", |_| {
        // `gud-app` tests that it is there before the installer starts.
        let file = std::fs::read(gud_store::Settings::dir().join("ui-state.json")).unwrap_or_default();
        serde_json::from_slice::<serde_json::Value>(&file).is_ok_and(|file| {
            let values = file["values"].as_object();
            values.is_some_and(|all| all.values().any(|value| value["summary"] == json!("Half done")))
        })
    });
}

#[gpui_kit::test]
fn without_an_installer_the_page_opens(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let feed = Feed::serve().unwrap();
    let (mut ui, model) = start(&place, &[&path], cx);
    // GitGud opens nothing but web pages, so no browser starts here.
    core(&mut ui, &model).use_updater(feed.updater("1.5.0"), Some("the page of 2.0.0".into()));
    look(&mut ui, &model, false);
    ui.click(AVAILABLE);
    shows(&mut ui, "it tries to", |ui| {
        let all = ui.with(|_, cx| notices(cx).read(cx).items().to_vec());
        all.iter()
            .any(|notice| matches!(&notice.facts, Facts::Error { text } if text.starts_with("cannot open the browser")))
    });
    assert_eq!((feed.asked()[1], ui.is_open()), (0, false));
}
