//! What is still on its way when the profile is switched, and what a profile
//! brings with it.

mod common;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::Poll;

use common::{init_repo, text, Events};
use gud_app::{Core, Event};
use gud_store::{DamagedFile, ProfileDraft, Session, SessionTab, Settings};
use tempfile::TempDir;
use tokio::sync::{Mutex, MutexGuard};

/// The settings belong to the whole process, so the tests here take turns,
/// and each starts without any.
async fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::const_new(());
    let turn = TURN.lock().await;
    let folder = common::config();
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    turn
}

/// The id of a new profile. It does not become the active one.
fn add_profile(core: &Core, name: &str) -> String {
    let draft = ProfileDraft { name: name.into(), ..ProfileDraft::default() };
    core.create_profile(draft).unwrap().profiles.pop().unwrap().id
}

/// Begins a command: afterwards it waits for Git.
async fn begin<F: Future>(command: F) -> Pin<Box<F>> {
    let mut command = Box::pin(command);
    std::future::poll_fn(|cx| {
        assert!(command.as_mut().poll(cx).is_pending(), "it did not ask Git");
        Poll::Ready(())
    })
    .await;
    command
}

fn recent(profile: &str) -> Vec<PathBuf> {
    Settings::load_profile(profile).recent_repos
}

/// How often a change to `repo` is told about.
async fn told(events: &Events, repo: &Path) -> usize {
    events.0.lock().unwrap().clear();
    std::fs::write(repo.join("src/a.txt"), format!("{:?}", std::time::Instant::now())).unwrap();
    tokio::time::sleep(gud_watch::DEFAULT_QUIET * 3).await;
    let events = events.0.lock().unwrap();
    assert!(events.iter().all(|event| matches!(event, Event::FsChanged { path } if *path == text(repo))));
    events.len()
}

#[tokio::test]
async fn an_opened_repository_belongs_to_the_profile_that_asked() {
    let _turn = turn().await;
    let (tmp, (core, events)) = (TempDir::new().unwrap(), common::core());
    let repo = init_repo(&tmp);
    let home = core.list_profiles().unwrap().active;
    let work = add_profile(&core, "Work");

    let opening = begin(core.open_repo(text(&repo), None)).await;
    core.switch_profile(work.clone()).unwrap();
    assert_eq!(opening.await.unwrap().path, text(&repo));
    assert_eq!((recent(&home), recent(&work)), (vec![repo.clone()], vec![]));
    assert_eq!(core.list_recent(), Ok(vec![]));
    // The interface shows no tab for it either, so nobody would stop a watcher.
    assert_eq!(told(&events, &repo).await, 0);

    // Not even when that profile is back by then.
    let opening = begin(core.open_repo(text(&repo), Some(false))).await;
    core.switch_profile(home.clone()).unwrap();
    core.switch_profile(work.clone()).unwrap();
    opening.await.unwrap();
    assert_eq!(told(&events, &repo).await, 0);

    // One that was opened before the switch is no longer watched after it.
    core.open_repo(text(&repo), Some(false)).await.unwrap();
    assert_eq!(told(&events, &repo).await, 1);
    core.switch_profile(home).unwrap();
    assert_eq!(told(&events, &repo).await, 0);
    core.open_repo(text(&repo), Some(false)).await.unwrap();
    assert_eq!(told(&events, &repo).await, 1);
}

#[tokio::test]
async fn a_tab_closed_while_its_repository_opens_is_not_watched() {
    let _turn = turn().await;
    let (tmp, (core, events)) = (TempDir::new().unwrap(), common::core());
    let repo = init_repo(&tmp);
    let inside = text(&repo.join("src"));

    // Closed by the name it was opened with, or by the one Git gives it.
    for (opened, closed) in
        [(text(&repo), text(&repo)), (inside.clone(), text(&repo)), (inside.clone(), inside)]
    {
        let opening = begin(core.open_repo(opened.clone(), None)).await;
        core.close_repo(closed.clone()).unwrap();
        opening.await.unwrap();
        assert_eq!(told(&events, &repo).await, 0, "opened as {opened}, closed as {closed}");
    }

    // Closing another one does not count, and opening it once more does.
    let first = begin(core.open_repo(text(&repo), None)).await;
    core.close_repo(text(tmp.path())).unwrap();
    core.close_repo(text(&repo)).unwrap();
    let second = begin(core.open_repo(text(&repo), None)).await;
    first.await.unwrap();
    assert_eq!(told(&events, &repo).await, 0);
    second.await.unwrap();
    assert_eq!(told(&events, &repo).await, 1);
}

#[tokio::test]
async fn a_clone_belongs_to_the_profile_that_asked() {
    let _turn = turn().await;
    let (tmp, (core, _)) = (TempDir::new().unwrap(), common::core());
    let source = init_repo(&tmp);
    let home = core.list_profiles().unwrap().active;
    let work = add_profile(&core, "Work");

    let parent = source.parent().unwrap().to_path_buf();
    let clone = begin(core.clone_repo("one".into(), text(&source), text(&parent), "copy".into())).await;
    core.switch_profile(work.clone()).unwrap();
    assert_eq!(clone.await, Ok(text(&parent.join("copy"))));
    assert_eq!((recent(&home), recent(&work)), (vec![parent.join("copy")], vec![]));
    assert_eq!(Settings::load_profile(&home).clone_dir, Some(parent));
    assert_eq!(Settings::load_profile(&work).clone_dir, None);
}

#[tokio::test]
async fn a_damaged_settings_file_is_told_about_once() {
    let _turn = turn().await;
    let folder = common::config();
    let damage = |name: &str| {
        std::fs::write(folder.join(name), "oops").unwrap();
        let copy = Some(folder.join(format!("{name}.broken")));
        DamagedFile { file: folder.join(name), copy }
    };
    let (core, _) = common::core();
    let home = core.list_profiles().unwrap().active;
    let work = add_profile(&core, "Work");
    let play = add_profile(&core, "Play");
    assert_eq!(core.take_damaged_settings(), []);

    // At the start.
    let settings = damage("settings.toml");
    let (core, _) = common::core();
    assert_eq!(core.take_damaged_settings(), [settings]);
    assert_eq!(core.take_damaged_settings(), []);

    // When another profile becomes the active one, or is changed meanwhile.
    let (work_file, play_file) = (damage("profiles\\work.toml"), damage("profiles\\play.toml"));
    core.switch_profile(work.clone()).unwrap();
    core.update_settings(&play, |s| s.discover_depth = 7).unwrap();
    assert_eq!(core.take_damaged_settings(), [work_file, play_file]);
    assert_eq!(Settings::load_profile(&play).discover_depth, 7);

    // Both are still as damaged as before.
    core.switch_profile(home).unwrap();
    core.switch_profile(work).unwrap();
    assert_eq!(core.take_damaged_settings(), []);

    // The list of profiles is a file like the others.
    let list = damage("profiles.toml");
    let (core, _) = common::core();
    assert_eq!(core.take_damaged_settings()[0], list);
}

/// Before anybody has switched to it in this run.
#[tokio::test]
async fn the_first_commit_is_by_the_active_profile() {
    let _turn = turn().await;
    let (tmp, (core, _)) = (TempDir::new().unwrap(), common::core());
    let repo = init_repo(&tmp);
    let draft = ProfileDraft {
        name: "Work".into(),
        git_name: "Ann at Work".into(),
        git_email: "ann@work.invalid".into(),
        ..ProfileDraft::default()
    };
    let work = core.create_profile(draft).unwrap().profiles.pop().unwrap().id;
    core.switch_profile(work).unwrap();
    drop(core);

    let (core, _) = common::core(); // the next start
    std::fs::write(repo.join("src/a.txt"), "changed").unwrap();
    core.stage_files(text(&repo), vec![]).await.unwrap();
    core.commit(text(&repo), "c2".into(), None, None, None, None).await.unwrap();
    let log = std::process::Command::new("git")
        .args(["log", "-1", "--format=%an <%ae>, %cn"])
        .current_dir(&repo)
        .output()
        .unwrap();
    let by = String::from_utf8(log.stdout).unwrap();
    assert_eq!(by.trim(), "Ann at Work <ann@work.invalid>, Ann at Work");
}

/// Something else may have the file open just then, such as a virus scanner.
#[tokio::test]
async fn tabs_that_could_not_be_saved_are_saved_later() {
    let _turn = turn().await;
    let (core, _) = common::core();
    let home = core.list_profiles().unwrap().active;
    let work = add_profile(&core, "Work");
    let tabs = |path: &str| {
        let tab = SessionTab { path: path.into(), ..SessionTab::default() };
        Session { tabs: vec![tab], active: Some(path.into()) }
    };
    let saved = |profile: &str| Settings::load_profile(profile).session;
    // A folder in the place of the file.
    let fails = |profile: &str, file: &str, path: &str| {
        let file = common::config().join(file);
        let _ = std::fs::remove_file(&file);
        std::fs::create_dir(&file).unwrap();
        core.set_session(tabs(path), profile.into()).unwrap_err();
        std::fs::remove_dir(&file).unwrap();
        assert_eq!(saved(profile), None);
    };

    // At the latest when the settings of another profile take their place.
    fails(&home, "settings.toml", "C:/home");
    core.switch_profile(work.clone()).unwrap();
    assert_eq!(saved(&home), Some(tabs("C:/home")));

    // Or at the end, but only when there is something to save.
    fails(&work, "profiles/work.toml", "C:/work");
    core.shutdown();
    assert_eq!(saved(&work), Some(tabs("C:/work")));
    std::fs::remove_file(common::config().join("profiles/work.toml")).unwrap();
    core.shutdown();
    assert_eq!(saved(&work), None);
}
