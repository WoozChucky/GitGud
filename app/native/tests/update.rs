//! A new version of GitGud, from the first look to its installer, with a
//! server on this computer.

mod common;

use std::time::Duration;

use common::place::{commit, git, until, wait, write, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::alive;
use gitgud_native::app::{notices, AppModel};
use gitgud_native::start::Quit;
use gpui_kit::{Entity, Global, TestAppContext};
use gud_app::lifecycle::interface::OfferAnswer;
use gud_app::updating::UpdateInfo;
use gud_app::Core;
use gud_ui_core::notices::Facts;
use gud_update::testing::Feed;
use gud_update::Ready;
use tokio::sync::oneshot;

const AVAILABLE: &str = "Update available: v2.0.0.";
const READY: &str = "GitGud v2.0.0 is ready";
const INSTALL: &str = "Install and restart";
const BUSY: &str = "Git is still working. Install the update when it is done.";

/// GitGud with a repository open, and a server with version 2.0.0.
fn updating<'a>(place: &Place, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>, Feed, String) {
    let path = place.repo("a");
    let feed = Feed::serve().unwrap();
    let (mut ui, model) = start(place, &[&path], cx);
    core(&mut ui, &model).use_updater(feed.updater("1.5.0"), installed);
    (ui, model, feed, path)
}

fn installed(info: UpdateInfo) -> UpdateInfo {
    UpdateInfo { installable: true, ..info }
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
    core(&mut ui, &model).use_updater(feed.updater("2.0.0"), installed);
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

/// The button is off meanwhile, but the notice behind the bell is there.
#[gpui_kit::test]
fn a_second_press_does_not_start_a_second_download(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, feed, _) = updating(&place, cx);
    look(&mut ui, &model, false);
    feed.hold(true);
    ui.click(AVAILABLE);
    shows(&mut ui, "half of it is there", |ui| ui.has("Downloading update… 48%"));
    ui.click("Notifications, 1 unread");
    ui.click("GitGud 2.0.0 is available.");
    wait(ui.cx, 300);
    feed.hold(false);
    shows(&mut ui, "it is there", |ui| ui.has(READY));
    assert_eq!(feed.asked()[1], 1);
}

#[gpui_kit::test]
fn an_older_download_is_not_installed_when_there_is_a_newer_version(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let feed = Feed::serve().unwrap();
    let (mut ui, model) = start(&place, &[&path], cx);
    core(&mut ui, &model).use_updater(feed.updater("0.5.0"), installed);
    feed.go_back(true);
    look(&mut ui, &model, false);
    ui.click("Update available: v1.0.0.");
    shows(&mut ui, "the old one is there", |ui| ui.has("GitGud v1.0.0 is ready"));
    ui.click("Cancel");

    feed.go_back(false);
    look(&mut ui, &model, false);
    ui.click(AVAILABLE);
    shows(&mut ui, "it asks", |ui| ui.is_open());
    assert!(ui.has(READY));
    assert_eq!(feed.asked()[1], 2);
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

/// GitGud with an update that is downloaded, and an installer that can start.
/// Instead of ending GitGud it is noted what the disk has at that moment.
fn downloaded<'a>(place: &Place, open: &[&str], cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>) {
    let feed = Feed::serve().unwrap();
    let (mut ui, model) = start(place, open, cx);
    ui.with(|_, cx| cx.set_global(Quit(|cx| cx.set_global(AtTheEnd::now()))));
    let core = core(&mut ui, &model);
    core.use_updater(feed.updater("1.5.0"), installed);
    look(&mut ui, &model, false);
    ui.click(AVAILABLE);
    shows(&mut ui, "it is downloaded", |ui| ui.has(READY));
    ui.click("Cancel");
    core.use_update(harmless_installer());
    (ui, model)
}

struct AtTheEnd {
    /// The tab in front.
    active: Option<String>,
    drafts: String,
    /// The length of what the next start would find out about this run; nobody
    /// else can read it while it goes on.
    mark: u64,
}

impl Global for AtTheEnd {}

impl AtTheEnd {
    fn now() -> Self {
        let file = |name| gud_store::Settings::dir().join(name);
        let drafts = std::fs::read_to_string(file("ui-state.json")).unwrap_or_default();
        let mark = file("native-alive.json").metadata().map_or(0, |mark| mark.len());
        let session = gud_store::Settings::load().unwrap().session;
        let active = session.and_then(|session| session.active);
        Self { active, drafts, mark }
    }
}

fn has_quit(ui: &mut Ui) -> bool {
    ui.with(|_, cx| cx.has_global::<AtTheEnd>())
}

/// Goes on with an update that is downloaded.
fn install(ui: &mut Ui) {
    ui.click(AVAILABLE);
    shows(ui, "it asks", |ui| ui.has(READY));
    ui.click(INSTALL);
}

/// Keeps the core busy with settings, until the answer is used.
fn slow_disk(core: &Core) -> oneshot::Sender<()> {
    let (go, wait) = oneshot::channel();
    drop(core.run_ordered(|_| wait.blocking_recv().map_err(|e| e.to_string())));
    go
}

#[gpui_kit::test]
fn it_waits_for_git(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = downloaded(&place, &[&path], cx);
    let core = core(&mut ui, &model);

    // A commit whose hook waits for a file, but not for ever.
    let hook = "#!/bin/sh\nn=0\nwhile [ ! -e go ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n+1)); done\n";
    write(&path, ".git/hooks/pre-commit", hook);
    let of = path.clone();
    let commit = core
        .run(move |core| async move { core.commit(of, "Second".into(), Some(true), None, None, None).await });
    until(ui.cx, "it runs", |_| !core.busy().is_empty());
    install(&mut ui);
    shows(&mut ui, "it says so", |ui| ui.has(BUSY));
    assert!(ui.has(AVAILABLE), "it can be tried again");
    write(&path, "go", "");
    let mut commit = commit;
    until(ui.cx, "it ends", |_| futures::FutureExt::now_or_never(&mut commit).is_some());
}

/// The button was pressed while settings were saved, and by the time that is
/// done a commit asks whether it should go on. Git itself does not run then.
#[gpui_kit::test]
fn it_waits_for_a_commit_that_still_asks(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = downloaded(&place, &[&path], cx);
    let core = core(&mut ui, &model);
    let repo = model.read_with(ui.cx, |model, _| model.active().unwrap().clone());
    let commits = |ui: &mut Ui, on| ui.with(|_, cx| repo.update(cx, |repo, cx| repo.set_committing(on, cx)));

    let go = slow_disk(&core);
    install(&mut ui);
    commits(&mut ui, true);
    go.send(()).unwrap();
    shows(&mut ui, "it says so", |ui| ui.has(BUSY));
    assert!(!has_quit(&mut ui));

    commits(&mut ui, false);
    ui.click("Close"); // the message lies on the button
    install(&mut ui);
    shows(&mut ui, "it is installed", has_quit);
}

/// The update is that of the program, not of a profile. It waits like everything
/// that is asked of the core meanwhile, and then goes on.
#[gpui_kit::test]
fn another_profile_that_does_not_come_refuses_no_update(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = downloaded(&place, &[&path], cx);
    let core = core(&mut ui, &model);
    let go = slow_disk(&core);
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("gone", cx)));
    core.answer_offer(OfferAnswer::Tried).unwrap();
    let mut look = ui.with(|_, cx| model.update(cx, |model, cx| model.check_for_update(false, cx)));
    install(&mut ui);
    wait(ui.cx, 300);
    assert!(model.read_with(ui.cx, |model, _| model.is_switching()) && !has_quit(&mut ui));
    go.send(()).unwrap();
    until(ui.cx, "there is no answer", |_| futures::FutureExt::now_or_never(&mut look) == Some(true));
    shows(&mut ui, "it is installed", has_quit);
}

/// A new version may be what helps.
#[gpui_kit::test]
fn a_disk_that_never_answers_only_delays_the_update(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = downloaded(&place, &[&path], cx);
    let core = core(&mut ui, &model);
    let _never = slow_disk(&core);
    let mut look = ui.with(|_, cx| model.update(cx, |model, cx| model.check_for_update(false, cx)));
    until(ui.cx, "there is no answer", |_| futures::FutureExt::now_or_never(&mut look) == Some(true));
    install(&mut ui);
    wait(ui.cx, 300);
    assert!(!has_quit(&mut ui), "it waits for a while");
    ui.cx.executor().advance_clock(Duration::from_secs(10));
    shows(&mut ui, "it is installed", has_quit);
}

/// Everything is on the disk before the installer starts, and this run ends as
/// one that went well, even if the installer ends it.
#[gpui_kit::test]
fn a_message_that_was_not_committed_is_there_after_the_update(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths = ["a", "b", "c"].map(|name| place.repo(name));
    let (mut ui, model) = downloaded(&place, &[&paths[0], &paths[1], &paths[2]], cx);
    let core = core(&mut ui, &model);
    alive::begin(false);
    assert!(AtTheEnd::now().mark > 0);
    ui.click("Commit summary");
    ui.write("Half done");

    // The first tab is on its way to the disk, and the second waits for that.
    let go = slow_disk(&core);
    ui.click("a");
    ui.click("b");
    install(&mut ui);
    wait(ui.cx, 300);
    assert!(!has_quit(&mut ui), "not everything is saved yet");
    go.send(()).unwrap();
    shows(&mut ui, "GitGud does not end", has_quit);

    let again = core.install_update(|| panic!("the installer was not started"));
    assert_eq!(again, Err("update: notDownloaded".into()));
    ui.with(|_, cx| {
        let AtTheEnd { active, drafts, mark } = cx.global();
        assert_eq!(active.as_ref(), Some(&paths[1]));
        assert!(drafts.contains("Half done"), "{drafts}");
        assert_eq!(*mark, 0, "it would count as a crash");
    });
}

/// Nothing keeps it for the next version.
#[gpui_kit::test]
fn unsaved_work_on_a_conflict_is_asked_about(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    commit(&path, "a.txt", "both\n", "Base");
    git(&path, &["checkout", "-q", "-b", "other"]);
    commit(&path, "a.txt", "right\n", "Theirs");
    git(&path, &["checkout", "-q", "main"]);
    commit(&path, "a.txt", "left\n", "Ours");
    let merge = std::process::Command::new("git").args(["merge", "-q", "other"]).current_dir(&path).output();
    assert!(!merge.unwrap().status.success(), "it does not stop");
    let (mut ui, _) = downloaded(&place, &[&path], cx);
    shows(&mut ui, "the conflict", |ui| ui.has("Both changed: a.txt"));
    ui.click("Both changed: a.txt");
    shows(&mut ui, "its lines", |ui| ui.has("main, conflict 1: Lines: 1"));
    ui.click("main, conflict 1: Lines: 1");

    install(&mut ui);
    shows(&mut ui, "it asks", |ui| ui.has("Conflicts not saved"));
    ui.press("escape");
    wait(ui.cx, 300);
    assert!(!has_quit(&mut ui));
    install(&mut ui);
    shows(&mut ui, "it asks again", |ui| ui.has("Conflicts not saved"));
    ui.click("Close and lose it");
    shows(&mut ui, "it is installed", has_quit);
}

#[gpui_kit::test]
fn without_an_installer_the_page_opens(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let feed = Feed::serve().unwrap();
    let (mut ui, model) = start(&place, &[&path], cx);
    core(&mut ui, &model).use_updater(feed.updater("1.5.0"), |info| info);
    look(&mut ui, &model, false);
    ui.click(AVAILABLE);
    let page = "https://github.com/WoozChucky/GitGud/releases/tag/v2.0.0";
    shows(&mut ui, "the page opens", |ui| ui.opened() == [page]);
    assert_eq!((feed.asked()[1], ui.is_open()), (0, false));
}
