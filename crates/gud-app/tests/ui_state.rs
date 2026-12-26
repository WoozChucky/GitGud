//! What an interface remembers by itself, from start to end of a GitGud.

mod common;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use common::{core, until};
use gud_app::problems;
use gud_store::ProfileDraft;
use serde_json::{json, Value};
use tokio::sync::{Mutex, MutexGuard};

/// All in this file share the folder, so they take turns and start empty.
async fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::const_new(());
    let turn = TURN.lock().await;
    let file = common::config().join("ui-state.json");
    let _ = std::fs::remove_file(&file).or_else(|_| std::fs::remove_dir(&file));
    turn
}

fn on_disk() -> Option<Value> {
    serde_json::from_slice(&std::fs::read(common::config().join("ui-state.json")).ok()?).ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_in_the_file_a_moment_later() {
    let _turn = turn().await;
    let (core, _) = core();
    core.ui_state_set("gg.split.l".into(), json!(300)).unwrap();
    assert_eq!(core.ui_state_all().unwrap().values["gg.split.l"], 300, "known at once");
    until("the file did not follow", || {
        on_disk().is_some_and(|file| file["values"]["gg.split.l"] == json!(300))
    })
    .await;
    core.ui_state_set("gg.split.l".into(), Value::Null).unwrap();
    until("the file did not follow again", || on_disk().is_some_and(|file| file["values"] == json!({})))
        .await;
}

/// While a pane is dragged or a text typed.
#[tokio::test(flavor = "multi_thread")]
async fn many_changes_in_a_row_are_written_together() {
    const WAIT: Duration = Duration::from_millis(300);
    let _turn = turn().await;
    let (core, _) = core();
    let start = Instant::now();
    let mut written: Vec<Value> = Vec::new();
    for n in 0..100 {
        core.ui_state_set("gg.split.l".into(), json!(n)).unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
        let Some(file) = on_disk() else { continue };
        assert!(start.elapsed() >= WAIT, "written at once");
        if written.last() != Some(&file) {
            written.push(file);
        }
    }
    let most = start.elapsed().as_millis() / WAIT.as_millis();
    assert!(written.len() as u128 <= most, "{} writes, at most {most} expected", written.len());
    until("the last one is missing", || {
        on_disk().is_some_and(|file| file["values"]["gg.split.l"] == json!(99))
    })
    .await;
}

/// A virus scanner or a backup has the file open for longer than a moment.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_follows_once_the_file_is_free_again() {
    use std::os::windows::fs::OpenOptionsExt;
    let _turn = turn().await;
    let (core, _) = core();
    core.ui_state_set("gg.split.l".into(), json!(300)).unwrap();
    core.save_ui_state().unwrap();

    let read_only =
        std::fs::File::options().read(true).share_mode(1).open(common::config().join("ui-state.json"));
    core.ui_state_set("gg.split.l".into(), json!(310)).unwrap();
    core.save_ui_state().expect("a pane size is no reason to stay");
    core.ui_state_set("gg.draft.C:\\a".into(), json!({ "summary": "", "signOff": true })).unwrap();
    core.save_ui_state().expect("there is no text yet");
    core.ui_state_set("gg.draft.C:\\a".into(), json!({ "summary": "half done" })).unwrap();
    let refused = core.save_ui_state().unwrap_err();
    assert!(refused.contains("commit message") && !refused.contains("half done"), "{refused}");
    tokio::time::sleep(Duration::from_millis(1500)).await; // for the first tries
    assert_eq!(on_disk().unwrap()["values"], json!({ "gg.split.l": 300 }));

    drop(read_only.unwrap());
    // Without another change.
    until("the draft did not follow", || {
        on_disk().is_some_and(|file| file["values"]["gg.draft.C:\\a"]["summary"] == json!("half done"))
    })
    .await;
    core.save_ui_state().unwrap();
}

/// GitGud works, but must not promise to keep a text.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_file_loses_no_text_without_a_word() {
    let _turn = turn().await;
    std::fs::create_dir(common::config().join("ui-state.json")).unwrap();
    let (core, _) = core();
    core.ui_state_set("gg.split.l".into(), json!(300)).unwrap();
    core.save_ui_state().expect("an update must stay possible");
    let key = || "gg.pull-draft.C:\\a.main".to_string();
    core.ui_state_set(key(), json!({ "title": "", "body": "half done" })).unwrap();
    core.save_ui_state().unwrap_err();
    core.ui_state_set(key(), Value::Null).unwrap();
    core.save_ui_state().expect("nothing left to lose");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_writes_what_is_left() {
    let _turn = turn().await;
    let draft = json!({ "summary": "half done", "description": "", "amend": false, "signOff": true });
    let (first, _) = core();
    first.ui_state_set("gg.draft.C:\\a".into(), draft.clone()).unwrap();
    first.shutdown();
    first.shutdown(); // may run twice

    let (second, _) = core();
    assert_eq!(second.ui_state_all().unwrap().values["gg.draft.C:\\a"], draft);
    second.ui_state_set("gg.draft.C:\\a".into(), Value::Null).unwrap();
    second.save_ui_state().unwrap(); // an installer ends GitGud without `shutdown`

    let (third, _) = core();
    assert!(third.ui_state_all().unwrap().values.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_tells_what_is_remembered_now() {
    let _turn = turn().await;
    let (core, _) = core();
    core.ui_state_set("gg.split.l".into(), json!(300)).unwrap();
    let old = BTreeMap::from([("gg.split.l".into(), json!(200)), ("gg.split.r".into(), json!(400))]);
    let now = core.ui_state_import(old).unwrap();
    assert!(now.imported);
    assert_eq!(json!(now.values), json!({ "gg.split.l": 300, "gg.split.r": 400 }));
}

/// Earlier versions gave the id of a deleted one to the next of the same name.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_profile_inherits_nothing_from_a_deleted_one() {
    let _turn = turn().await;
    let (core, _) = core();
    let work = || ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    let fill = || {
        for key in [
            "gg.notices.work",
            "gg.news.work",
            "gg.notices.default",
            "gg.news.work-2",
            "gg.hiddenBranches.work",
        ] {
            core.ui_state_set(key.into(), json!([1])).unwrap();
        }
    };
    let left = || core.ui_state_all().unwrap().values.into_keys().collect::<Vec<_>>();
    let others = ["gg.hiddenBranches.work", "gg.news.work-2", "gg.notices.default"];

    fill(); // from a profile deleted by an earlier version
    core.create_profile(work()).unwrap();
    assert_eq!(left(), others);
    fill();
    core.delete_profile("work".into()).unwrap();
    assert_eq!(left(), others);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_draft_gets_into_the_problem_log() {
    let _turn = turn().await;
    let secret = "acquire-initech";
    let folder = common::config();
    // JSON errors quote what they stumble over.
    std::fs::write(
        folder.join("ui-state.json"),
        format!(r#"{{"version":1,"imported":true,"values":"{secret}"}}"#),
    )
    .unwrap();
    let (core, events) = core();
    core.ui_state_set("gg.draft.C:\\a".into(), json!({ "summary": secret })).unwrap();
    core.ui_state_set(format!("gg.pull-draft.C:\\a.{secret}"), json!({ "title": secret })).unwrap();
    let shown = format!("{:?} {:?}", core.ui_state_all(), events.0.lock().unwrap());
    core.shutdown();
    tokio::time::sleep(Duration::from_millis(400)).await; // the write that was planned

    let log = std::fs::read_to_string(problems::folder().join("problems.log")).unwrap_or_default();
    assert!(log.contains("ui-state.json"), "the damage is worth a note: {log}");
    for text in [&log, &problems::recent_problems(), &shown] {
        assert!(!text.contains(secret), "{text}");
    }
    assert!(std::fs::read_to_string(folder.join("ui-state.json.bad")).unwrap().contains(secret));
}
