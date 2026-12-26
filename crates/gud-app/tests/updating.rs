//! An update from the feed to the start of the installer, with a server on this
//! computer and `instance-probe` in place of an installer.

mod common;

use std::cell::Cell;
use std::sync::Arc;

use common::{until, Events, SlowPush};
use gud_app::updating::UpdateInfo;
use gud_app::{Core, Event};
use gud_update::testing::{Feed, VERSION};
use gud_update::Ready;
use serde_json::{json, Value};
use tokio::sync::{Mutex, MutexGuard};

/// All in this file share the folder of the settings, so they take turns.
async fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::const_new(());
    let turn = TURN.lock().await;
    let file = common::config().join("ui-state.json");
    let _ = std::fs::remove_file(&file).or_else(|_| std::fs::remove_dir(&file));
    let _ = std::fs::remove_file(common::config().join("installer-saw.json"));
    // An installer stays where it was started.
    let temp = common::config().join("temp");
    std::fs::create_dir_all(&temp).unwrap();
    for name in ["TMP", "TEMP"] {
        std::env::set_var(name, &temp);
    }
    turn
}

fn updating(feed: &Feed, current: &str) -> (Core, Arc<Events>) {
    let (core, events) = common::core();
    core.use_updater(feed.updater(current), |info| info); // as it is
    (core, events)
}

fn installer() -> Ready {
    Ready::unverified(VERSION, std::fs::read(env!("CARGO_BIN_EXE_instance-probe")).unwrap())
}

/// What the installer found on the disk when it started.
async fn installer_saw() -> Value {
    let file = common::config().join("installer-saw.json");
    until("no installer started", || file.exists()).await;
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

/// Its arguments.
#[cfg(windows)]
fn installer_heard() -> Vec<String> {
    serde_json::from_slice(&std::fs::read(common::config().join("installer-heard.json")).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_version_is_found_and_downloaded() {
    let _turn = turn().await;
    let feed = Feed::serve().unwrap();
    let (core, events) = updating(&feed, "1.2.3");
    let expected = UpdateInfo {
        current: "1.2.3".into(),
        latest: Some(VERSION.into()),
        url: Some("https://github.com/WoozChucky/GitGud/releases/tag/v2.0.0".into()),
        installable: false,
    };
    assert_eq!(core.check_for_updates().await, Ok(expected));
    assert_eq!(core.install_update(|| panic!("GitGud must stay")), Err("update: notDownloaded".into()));

    assert_eq!(core.download_update().await.as_deref(), Ok(VERSION));
    let last = events.0.lock().unwrap().iter().rev().find_map(|event| match event {
        Event::UpdateProgress { received, total } => Some((*received, *total)),
        _ => None,
    });
    let (received, total) = last.expect("nothing was told on the way");
    assert_eq!(Some(received), total);
    // It is there, and only Windows is against it.
    let refused = core.install_update(|| panic!("GitGud must stay")).unwrap_err();
    assert!(refused.starts_with("update: notStarted: "), "{refused}");

    feed.go_offline(true);
    let error = core.check_for_updates().await.unwrap_err();
    assert!(error.starts_with("update: unreachable: "), "{error}");
}

/// What was built from source must not be replaced: the installer would put
/// another GitGud beside it.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_installed_copy_is_installable() {
    let _turn = turn().await;
    let feed = Feed::serve().unwrap();
    let folder = tempfile::tempdir().unwrap();
    for is_installed in [false, true] {
        if is_installed {
            std::fs::write(folder.path().join("uninstall.exe"), "").unwrap();
        }
        let (core, _) = common::core_on(tokio::runtime::Handle::current(), folder.path().into());
        core.use_updater(feed.updater("1.2.3"), |info| info);
        assert_eq!(core.check_for_updates().await.unwrap().installable, is_installed);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_newest_version_has_nothing_to_download() {
    let _turn = turn().await;
    let feed = Feed::serve().unwrap();
    let (core, _) = updating(&feed, VERSION);
    assert_eq!(core.check_for_updates().await.unwrap().latest, None);
    assert_eq!(core.download_update().await, Err("update: upToDate".into()));
    assert_eq!(feed.asked(), [2, 0]);
}

/// The installer may end GitGud before it does anything else.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_was_not_committed_is_on_the_disk_before_the_installer_starts() {
    let _turn = turn().await;
    let (core, _) = common::core_opened_with(vec![common::config().into()]);
    core.use_update(installer());
    let draft = json!({ "summary": "half done" });
    core.ui_state_set("gg.draft.C:\\a".into(), draft.clone()).unwrap();
    let left = Cell::new(false);
    core.install_update(|| left.set(true)).unwrap();
    assert!(left.get());
    assert_eq!(installer_saw().await["values"]["gg.draft.C:\\a"], draft);
    // The new version opens what this one was started with.
    let folder = common::config().display().to_string();
    assert_eq!(installer_heard(), ["/P", "/UPDATE", "/R", "/ARGS", "--updated", &folder]);
    let again = core.install_update(|| panic!("a second one started"));
    assert_eq!(again, Err("update: notDownloaded".into()));
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_text_that_cannot_be_saved_stops_the_update() {
    let _turn = turn().await;
    // Nobody can write a file that is a folder.
    std::fs::create_dir(common::config().join("ui-state.json")).unwrap();
    let (core, _) = common::core();
    core.use_update(installer());
    core.ui_state_set("gg.draft.C:\\a".into(), json!({ "summary": "half done" })).unwrap();
    let install = || core.install_update(|| panic!("GitGud must stay"));
    assert_eq!(install(), Err("update: unsavedText".into()));
    assert!(!common::config().join("installer-saw.json").exists());
    // Without the text it can.
    core.ui_state_set("gg.draft.C:\\a".into(), Value::Null).unwrap();
    core.install_update(|| ()).unwrap();
    installer_saw_nothing().await;
}

#[cfg(windows)]
async fn installer_saw_nothing() {
    let file = common::config().join("installer-saw.json");
    until("no installer started", || file.exists()).await;
    assert!(std::fs::read(file).unwrap().is_empty());
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn it_waits_until_git_is_done() {
    let _turn = turn().await;
    let repo = SlowPush::new();
    let (core, _) = common::core();
    core.use_update(installer());
    let path = repo.path.clone();
    let push = core.run(move |core| async move {
        core.push_repo(path, Some("origin".into()), Some("main".into()), None).await
    });
    repo.started().await;
    let left = Cell::new(0);
    let install = || core.install_update(|| left.set(left.get() + 1));
    assert_eq!((install(), left.get()), (Err("busy: git".into()), 0));
    repo.let_go();
    push.await.unwrap();
    assert_eq!((install(), left.get()), (Ok(()), 1));
    until("no installer started", || common::config().join("installer-saw.json").exists()).await;
}
