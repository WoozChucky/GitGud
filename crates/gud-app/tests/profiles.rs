//! What is still on its way when the profile is switched, and what a profile
//! brings with it.
#![allow(clippy::disallowed_methods)] // looks into the vault of each profile

mod common;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::Poll;

use common::{init_repo, text, until, Events};
use gud_app::{Core, Event};
use gud_git::StoppedKind;
use gud_ipc::protocol::{AskPassRequest, PromptKind, DOMAIN_ASK_PASS};
use gud_ipc::DomainHandler;
use gud_store::{DamagedFile, ProfileDraft, Profiles, Session, SessionTab, Settings, Vault};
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

/// Makes a profile with an identity of its own the active one.
fn work_as_ann(core: &Core) -> String {
    let draft = ProfileDraft {
        name: "Work".into(),
        git_name: "Ann at Work".into(),
        git_email: "ann@work.invalid".into(),
        ..ProfileDraft::default()
    };
    let work = core.create_profile(draft).unwrap().profiles.pop().unwrap().id;
    core.switch_profile(work.clone()).unwrap();
    work
}

/// Changes something and commits it.
async fn commit(core: &Core, repo: &Path) -> Result<(), String> {
    std::fs::write(repo.join("src/a.txt"), format!("{:?}", std::time::Instant::now())).unwrap();
    core.stage_files(text(repo), vec![]).await.unwrap();
    core.commit(text(repo), "c2".into(), None, None, None, None).await
}

/// Author and committer of the last commit.
fn last_commit(repo: &Path) -> String {
    let log = std::process::Command::new("git")
        .args(["log", "-1", "--format=%an <%ae>, %cn <%ce>"])
        .current_dir(repo)
        .output()
        .unwrap();
    String::from_utf8(log.stdout).unwrap().trim().into()
}

const ANN: &str = "Ann at Work <ann@work.invalid>, Ann at Work <ann@work.invalid>";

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

fn session(path: &str) -> Session {
    let tab = SessionTab { path: path.into(), ..SessionTab::default() };
    Session { tabs: vec![tab], active: Some(path.into()) }
}

fn recent(profile: &str) -> Vec<PathBuf> {
    Settings::load_profile(profile).unwrap().recent_repos
}

/// How often a change to `repo` is told about.
async fn told(events: &Events, repo: &Path) -> usize {
    events.0.lock().unwrap().clear();
    std::fs::write(repo.join("src/a.txt"), format!("{:?}", std::time::Instant::now())).unwrap();
    tokio::time::sleep(gud_watch::DEFAULT_QUIET * 3).await;
    let events = events.0.lock().unwrap();
    assert!(events.iter().all(|event| matches!(event, Event::FsChanged { path, .. } if *path == text(repo))));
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

/// It is asked for before the switch, and Git begins after it.
#[tokio::test]
async fn a_commit_has_the_name_of_the_profile_that_asked() {
    let _turn = turn().await;
    let (tmp, (core, _)) = (TempDir::new().unwrap(), common::core());
    let repo = init_repo(&tmp);
    let work = work_as_ann(&core);
    let draft = ProfileDraft {
        name: "Home".into(),
        git_name: "Ann at Home".into(),
        git_email: "ann@home.invalid".into(),
        ..ProfileDraft::default()
    };
    let home = core.create_profile(draft).unwrap().profiles.pop().unwrap().id;
    std::fs::write(repo.join("src/a.txt"), "changed").unwrap();
    core.stage_files(text(&repo), vec![]).await.unwrap();
    let commit = core.commit(text(&repo), "c2".into(), None, None, None, None);
    core.switch_profile(home).unwrap();
    commit.await.unwrap();
    assert_eq!(last_commit(&repo), ANN);
    core.switch_profile(work).unwrap();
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
    assert_eq!(Settings::load_profile(&home).unwrap().clone_dir, Some(parent));
    assert_eq!(Settings::load_profile(&work).unwrap().clone_dir, None);
}

#[tokio::test]
async fn a_damaged_settings_file_is_told_about_once() {
    let _turn = turn().await;
    let folder = common::config();
    let damage = |name: &str| {
        std::fs::write(folder.join(name), "oops").unwrap();
        let copy = folder.join(format!("{name}.broken"));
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
    assert_eq!(Settings::load_profile(&play).unwrap().discover_depth, 7);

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
    work_as_ann(&core);
    drop(core);

    let (core, _) = common::core(); // the next start
    commit(&core, &repo).await.unwrap();
    assert_eq!(last_commit(&repo), ANN);
}

/// Something else may have the file open just then, such as a virus scanner.
#[tokio::test]
async fn tabs_that_could_not_be_saved_are_saved_later() {
    let _turn = turn().await;
    let (core, _) = common::core();
    let home = core.list_profiles().unwrap().active;
    let work = add_profile(&core, "Work");
    let saved = |profile: &str| Settings::load_profile(profile).unwrap().session;
    // A folder in the place of the file.
    let fails = |profile: &str, file: &str, path: &str| {
        let file = common::config().join(file);
        let _ = std::fs::remove_file(&file);
        std::fs::create_dir(&file).unwrap();
        core.set_session(session(path), profile.into()).unwrap_err();
        std::fs::remove_dir(&file).unwrap();
        assert_eq!(saved(profile), None);
    };

    // At the latest when the settings of another profile take their place.
    fails(&home, "settings.toml", "C:/home");
    core.switch_profile(work.clone()).unwrap();
    assert_eq!(saved(&home), Some(session("C:/home")));

    // Or at the end, but only when there is something to save. The installer of
    // an update ends GitGud without `shutdown`.
    for end in [|core: &Core| core.save_all().unwrap(), Core::shutdown] {
        fails(&work, "profiles/work.toml", "C:/work");
        end(&core);
        assert_eq!(saved(&work), Some(session("C:/work")));
        std::fs::remove_file(common::config().join("profiles/work.toml")).unwrap();
    }
    core.shutdown();
    assert_eq!(saved(&work), None);
}

/// What the file says to the next start about tabs and settings.
fn is_marked() -> bool {
    let file = std::fs::read(common::config().join("ui-state.json")).unwrap_or_default();
    let state: serde_json::Value = serde_json::from_slice(&file).unwrap_or_default();
    state["values"]["gg.unsaved"] == true
}

#[tokio::test]
async fn what_could_not_be_saved_at_the_end_is_told_at_the_next_start() {
    let _turn = turn().await;
    let (core, _) = common::core();
    let home = core.list_profiles().unwrap().active;
    let file = common::config().join("settings.toml");
    let _ = std::fs::remove_file(&file);
    std::fs::create_dir(&file).unwrap(); // in the place of the file
    core.set_session(session("C:/home"), home).unwrap_err();
    core.save_all().unwrap(); // tabs are no reason to stay
    assert!(is_marked());

    // GitGud went on after all, and it can be saved now.
    std::fs::remove_dir(&file).unwrap();
    core.shutdown();
    assert!(!is_marked());

    // The interface did not wait for the last of it.
    core.is_not_awaited(true);
    core.shutdown();
    assert!(is_marked());
    // Nobody has told of it yet, so the end of another run leaves it there.
    common::core().0.shutdown();
    assert!(is_marked());
    core.is_not_awaited(false);
    core.shutdown();
    assert!(!is_marked());
}

/// A disk that does not answer has the settings, or only the list of profiles,
/// for ever. Nobody is kept in GitGud by that.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_hangs_is_told_at_the_next_start() {
    let _turn = turn().await;
    let (core, _) = common::core();
    let home = core.list_profiles().unwrap().active;
    let (go_on, wait) = std::sync::mpsc::channel::<()>();
    let (begun, begins) = std::sync::mpsc::channel();
    let hanging = core.clone();
    let hangs = std::thread::spawn(move || {
        hanging.update_settings(&home, |_| {
            begun.send(()).unwrap();
            let _ = wait.recv();
        })
    });
    begins.recv().unwrap();
    let start = std::time::Instant::now();
    core.save_all().unwrap();
    assert!(is_marked());
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    drop(go_on);
    hangs.join().unwrap().unwrap();
    core.save_all().unwrap();
    assert!(!is_marked());
}

/// Opens a settings file the way a virus scanner does: nobody else gets at it.
#[cfg(windows)]
fn locked(name: &str) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(0).open(common::config().join(name)).unwrap()
}

/// Settings nobody could read are not lost, and must not be replaced by what
/// GitGud starts from without them.
#[cfg(windows)]
#[tokio::test]
async fn settings_that_cannot_be_opened_stay_as_they_are() {
    let _turn = turn().await;
    let favorites = |profile: &str| Settings::load_profile(profile).unwrap().favorite_repos;
    let tabs = |profile: &str| Settings::load_profile(profile).unwrap().session;
    let (one, two) = (|| Some(session("C:/one")), || Some(session("C:/two")));
    let (core, _) = common::core();
    let home = core.list_profiles().unwrap().active;
    let work = add_profile(&core, "Work");
    let play = add_profile(&core, "Play");
    for (profile, favorite) in [(&home, "C:/home"), (&work, "C:/work")] {
        core.update_settings(profile, |s| s.add_favorite(favorite.into())).unwrap();
        core.set_session(session("C:/one"), profile.clone()).unwrap();
    }

    // A switch that cannot load them does not happen.
    let lock = locked("profiles/work.toml");
    let error = core.switch_profile(work.clone()).unwrap_err();
    assert!(error.contains("work.toml could not be read"), "{error}");
    assert_eq!(core.list_profiles().unwrap().active, home);
    assert_eq!(Profiles::load().unwrap().active, home);
    core.set_session(session("C:/two"), work.clone()).unwrap_err();
    core.delete_profile(work.clone()).unwrap_err();
    // And does not forget what the active profile has yet to save.
    let both = (lock, locked("settings.toml"));
    core.set_session(session("C:/two"), home.clone()).unwrap_err();
    core.switch_profile(work.clone()).unwrap_err();
    drop(both);
    core.shutdown();
    assert_eq!((favorites(&home), tabs(&home)), (vec!["C:/home".into()], two()));
    assert_eq!((favorites(&work), tabs(&work)), (vec!["C:/work".into()], one()));
    core.set_session(session("C:/one"), home.clone()).unwrap();
    core.switch_profile(work.clone()).unwrap();
    assert_eq!(core.list_favorites().unwrap(), ["C:/work"]);

    // Without them, or without the list of profiles, GitGud starts and saves
    // nothing, also when the file is free again: what it shows is not in there.
    let list = std::fs::read_to_string(common::config().join("profiles.toml")).unwrap();
    for name in ["profiles/work.toml", "profiles.toml"] {
        let lock = locked(name);
        let (core, _) = common::core();
        for error in [core.get_settings().unwrap_err(), core.list_profiles().unwrap_err()] {
            assert!(error.contains("could not be read"), "{error}");
        }
        drop(lock);
        for profile in [&home, &work] {
            core.set_session(session("C:/two"), profile.clone()).unwrap_err();
        }
        core.add_favorite("C:/two".into()).unwrap_err();
        let draft = || ProfileDraft { name: "New".into(), ..ProfileDraft::default() };
        core.create_profile(draft()).unwrap_err();
        core.update_profile(home.clone(), draft()).unwrap_err();
        core.delete_profile(play.clone()).unwrap_err();
        core.switch_profile(home.clone()).unwrap_err();
        core.jira_status(home.as_str().into()).map(drop).unwrap_err();
        core.github_disconnect(home.as_str().into()).unwrap_err();
        core.shutdown();
        assert_eq!(std::fs::read_to_string(common::config().join("profiles.toml")).unwrap(), list);
        assert_eq!((favorites(&home), tabs(&home)), (vec!["C:/home".into()], one()));
        assert_eq!((favorites(&work), tabs(&work)), (vec!["C:/work".into()], one()));

        // Asking for them loads them, and everything works as always.
        assert_eq!(core.list_profiles().unwrap().active, work);
        assert_eq!(core.get_settings().unwrap().favorite_repos, [PathBuf::from("C:/work")]);
        core.jira_status(work.as_str().into()).unwrap();
        core.set_session(session("C:/two"), work.clone()).unwrap();
        assert_eq!((favorites(&work), tabs(&work)), (vec!["C:/work".into()], two()));
        core.set_session(session("C:/one"), work.clone()).unwrap();
        assert_eq!(core.take_damaged_settings(), []);
    }

    // A moment is waited for.
    let lock = locked("profiles/work.toml");
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(lock);
    });
    let (core, _) = common::core();
    assert_eq!(core.list_favorites().unwrap(), ["C:/work"]);
    release.join().unwrap();
}

/// Has Git note the id of the command it runs for, which names the profile. It
/// goes on when nobody holds it.
#[cfg(windows)]
fn note_ids(repo: &Path) -> impl Fn() -> String {
    let hooks = repo.parent().unwrap().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    for hook in ["post-commit", "post-checkout"] {
        std::fs::write(hooks.join(hook), "#!/bin/sh\necho $GUD_COMMAND_ID > ../id\nfor n in $(seq 200); do test -e ../hold || exit 0; sleep 0.1; done\n").unwrap();
    }
    common::git(repo, &["config", "core.hooksPath", &text(&hooks)]);
    let id = repo.parent().unwrap().join("id");
    move || std::fs::read_to_string(&id).unwrap().trim().into()
}

/// Asks for a password like Git does in the command `id`.
#[cfg(windows)]
async fn ask(core: &Core, id: &str, target: &str) -> Option<String> {
    let request = AskPassRequest {
        session_id: id.into(),
        ppid: 0,
        kind: PromptKind::Password,
        url_or_key: Some(target.into()),
        command_id: Some(id.into()),
    };
    let answer = core.handler().handle(DOMAIN_ASK_PASS, serde_json::to_value(request).unwrap()).await;
    Some(answer.result?.as_str()?.into())
}

/// The same while Git runs, answered by the user, who wants the password to be
/// remembered. Git needs `note_ids` in the repository.
#[cfg(windows)]
async fn ask_user(core: &Core, repo: &Path, target: &str, meanwhile: impl FnOnce()) -> Option<String> {
    let [id, hold] = ["id", "hold"].map(|name| repo.parent().unwrap().join(name));
    let _ = std::fs::remove_file(&id);
    std::fs::write(&hold, "").unwrap();
    let asking = async {
        let id = loop {
            match std::fs::read_to_string(&id) {
                Ok(id) if id.ends_with('\n') => break id.trim().to_string(),
                _ => tokio::time::sleep(std::time::Duration::from_millis(5)).await,
            }
        };
        let mut asked = Box::pin(ask(core, &id, target));
        tokio::select! {
            answer = &mut asked => panic!("nobody was asked: {answer:?}"),
            () = async { while core.prompt_pending().await.unwrap().is_empty() { tokio::task::yield_now().await } } => {}
        }
        meanwhile();
        core.prompt_answer(id.clone(), "typed".into(), Some(true)).await.unwrap();
        let answer = asked.await;
        std::fs::remove_file(&hold).unwrap();
        answer
    };
    let (answer, done) = tokio::join!(asking, core.checkout_branch(text(repo), "HEAD".into()));
    done.unwrap();
    answer
}

/// The list of profiles says who that is, and whose passwords Git may have.
#[cfg(windows)]
#[tokio::test]
async fn git_runs_for_the_active_profile_also_without_its_settings() {
    let _turn = turn().await;
    let (tmp, (core, _)) = (TempDir::new().unwrap(), common::core());
    let repo = init_repo(&tmp);
    let id = note_ids(&repo);
    let home = core.list_profiles().unwrap().active;
    let work = work_as_ann(&core);
    let (known, new) = ("https://known.invalid", "https://new.invalid");
    for profile in [&home, &work] {
        Vault::new(profile).set("pw", known, profile).unwrap();
    }

    let lock = locked("profiles/work.toml");
    let (core, _) = common::core();
    commit(&core, &repo).await.unwrap();
    core.list_profiles().unwrap_err();
    assert_eq!(last_commit(&repo), ANN);
    assert!(id().starts_with("work/"), "{}", id());
    assert_eq!(ask(&core, &id(), known).await, Some(work.clone()));
    // A password the settings cannot note would stay when the profile goes.
    assert_eq!(ask_user(&core, &repo, new, || ()).await.as_deref(), Some("typed"));
    assert_eq!(Vault::new(&work).get("pw", new), None);

    drop(lock);
    core.list_profiles().unwrap();
    commit(&core, &repo).await.unwrap();
    assert_eq!(last_commit(&repo), ANN);
    assert_eq!(ask_user(&core, &repo, new, || ()).await.as_deref(), Some("typed"));
    assert_eq!(Vault::new(&work).get("pw", new).as_deref(), Some("typed"));
    assert_eq!(Settings::load_profile(&work).unwrap().remembered.len(), 1);
}

/// Without the list, nobody knows whose name and whose passwords are right.
#[cfg(windows)]
#[tokio::test]
async fn nothing_is_committed_for_an_unknown_profile() {
    let _turn = turn().await;
    let (tmp, (core, _)) = (TempDir::new().unwrap(), common::core());
    let repo = init_repo(&tmp);
    let id = note_ids(&repo);
    let home = core.list_profiles().unwrap().active;
    let work = work_as_ann(&core);
    let (known, new, later) =
        ("https://known.invalid/two", "https://new.invalid/two", "https://later.invalid/two");
    for profile in [&home, &work] {
        Vault::new(profile).set("pw", known, profile).unwrap();
    }
    common::git(&repo, &["commit", "-q", "--allow-empty", "-m", "c2"]);
    common::git(&repo, &["branch", "side", "HEAD~1"]);
    let refs = || {
        let run = std::process::Command::new("git").arg("show-ref").current_dir(&repo).output().unwrap();
        String::from_utf8(run.stdout).unwrap()
    };
    let before = refs();

    let (list, settings) = (locked("profiles.toml"), locked("profiles/work.toml"));
    let (core, _) = common::core();
    let (path, side) = (|| text(&repo), || "side".to_string());
    let amend = core.commit(path(), "new".into(), Some(true), None, Some(true), None).await;
    let refused = [
        commit(&core, &repo).await,
        amend,
        core.repo_merge(path(), side(), None).await.map(drop),
        core.repo_rebase_start(path(), side()).await.map(drop),
        core.repo_rebase_onto(path(), side()).await.map(drop),
        core.repo_stopped_continue(path(), StoppedKind::Rebase).await.map(drop),
        core.repo_cherry_pick(path(), vec!["HEAD".into()]).await.map(drop),
        core.repo_stopped_continue(path(), StoppedKind::CherryPick).await.map(drop),
        core.repo_revert(path(), "HEAD".into(), None).await.map(drop),
        core.repo_tag_create(path(), "v1".into(), None, Some("One".into()), false).await.map(drop),
    ];
    for (number, result) in refused.into_iter().enumerate() {
        let error = result.expect_err(&format!("number {number} was not refused"));
        assert!(error.contains("profiles.toml could not be read"), "{number}: {error}");
    }
    assert_eq!(refs(), before);
    // The rest works, but with nobody's passwords, also when they are known by
    // the time the user answers.
    core.open_repo(path(), None).await.unwrap();
    assert_eq!(ask_user(&core, &repo, known, || ()).await.as_deref(), Some("typed"));
    assert!(id().starts_with("Unknown/"), "a shell changed the id to {}", id());

    // The list is enough to go on.
    drop(list);
    let load = || drop(core.list_profiles().unwrap_err());
    assert_eq!(ask_user(&core, &repo, new, load).await.as_deref(), Some("typed"));
    commit(&core, &repo).await.unwrap();
    assert_eq!(last_commit(&repo), ANN);

    drop(settings);
    let load = || drop(core.list_profiles().unwrap());
    assert_eq!(ask_user(&core, &repo, later, load).await.as_deref(), Some("typed"));
    assert_eq!(Vault::new(&work).get("pw", later).as_deref(), Some("typed"));
    commit(&core, &repo).await.unwrap();
    assert_eq!(last_commit(&repo), ANN);

    // Neither when everything is known by then.
    let list = locked("profiles.toml");
    let (core, _) = common::core();
    let load = || {
        drop(list);
        core.list_profiles().unwrap();
        core.get_settings().unwrap();
    };
    assert_eq!(ask_user(&core, &repo, new, load).await.as_deref(), Some("typed"));
    for profile in [&home, &work] {
        assert_eq!(Vault::new(profile).get("pw", known).as_ref(), Some(profile));
        assert_eq!(Vault::new(profile).get("pw", new), None);
    }
}

/// A clone takes longer than whatever had the file open.
#[cfg(windows)]
#[tokio::test]
async fn work_begun_without_settings_is_noted_in_no_other_profile() {
    let _turn = turn().await;
    let (tmp, (core, _)) = (TempDir::new().unwrap(), common::core());
    let source = init_repo(&tmp);
    let parent = source.parent().unwrap().to_path_buf();
    let home = core.list_profiles().unwrap().active;
    let work = work_as_ann(&core);

    // Without the list, the profile that asked is unknown, so none remembers it.
    for (file, copy) in [("profiles/work.toml", "one"), ("profiles.toml", "two")] {
        let lock = locked(file);
        let (core, _) = common::core();
        let clone = begin(core.clone_repo(copy.into(), text(&source), text(&parent), copy.into())).await;
        let opening = begin(core.open_repo(text(&source), None)).await;
        drop(lock);
        core.get_settings().unwrap();
        assert_eq!(clone.await, Ok(text(&parent.join(copy))));
        opening.await.unwrap();
        let remembered = vec![source.clone(), parent.join("one")];
        assert_eq!((recent(&home), recent(&work)), (vec![], remembered), "{file}");
        assert_eq!(Settings::load_profile(&home).unwrap().clone_dir, None);
        assert_eq!(Settings::load_profile(&work).unwrap().clone_dir, Some(parent.clone()));
    }
}

/// The copy is all that is left of a damaged file once something is saved.
#[tokio::test]
async fn a_damaged_file_without_a_copy_is_not_replaced() {
    let _turn = turn().await;
    let (core, _) = common::core();
    let home = core.list_profiles().unwrap().active;
    let work = add_profile(&core, "Work");
    let (file, copy) =
        (common::config().join("profiles\\work.toml"), common::config().join("profiles\\work.toml.broken"));
    std::fs::write(&file, "oops").unwrap();
    std::fs::create_dir(&copy).unwrap();

    let error = core.switch_profile(work.clone()).unwrap_err();
    assert!(error.contains("work.toml is damaged"), "{error}");
    core.set_session(session("C:/work"), work.clone()).unwrap_err();
    core.shutdown();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "oops");
    assert_eq!(core.list_profiles().unwrap().active, home);

    // Once there can be one, it is as with any damaged file.
    std::fs::remove_dir(&copy).unwrap();
    core.switch_profile(work.clone()).unwrap();
    core.set_session(session("C:/work"), work).unwrap();
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "oops");
    assert_eq!(core.take_damaged_settings(), [DamagedFile { file, copy }]);
}

/// Somebody edits a file by hand, and slips, while GitGud is open. What GitGud
/// saves next replaces it, so the user has to know where the copy is.
#[tokio::test]
async fn a_file_damaged_while_it_is_in_use_is_told_about_at_once() {
    let _turn = turn().await;
    let (core, events) = common::core();
    let told = |file: &str| {
        let (core, events) = (core.clone(), events.clone());
        let file = common::config().join(file);
        async move {
            until("nobody was told", || {
                std::mem::take(&mut *events.0.lock().unwrap())
                    .iter()
                    .any(|event| matches!(event, Event::SettingsDamaged))
            })
            .await;
            let [damaged] = &core.take_damaged_settings()[..] else { panic!("not told about {file:?}") };
            assert_eq!(
                (&damaged.file, std::fs::read_to_string(&damaged.copy).unwrap()),
                (&file, "oops".into())
            );
        }
    };
    core.add_favorite("C:/kept".into()).unwrap();
    for favorite in ["C:/a", "C:/b"] {
        std::fs::write(common::config().join("settings.toml"), "oops").unwrap();
        core.add_favorite(favorite.into()).unwrap();
        told("settings.toml").await;
    }
    assert_eq!(core.get_settings().unwrap().favorite_repos.len(), 3);

    add_profile(&core, "Kept");
    std::fs::write(common::config().join("profiles.toml"), "oops").unwrap();
    let profiles = core.create_profile(ProfileDraft { name: "Next".into(), ..Default::default() }).unwrap();
    assert_eq!(profiles.profiles.len(), 3);
    told("profiles.toml").await;
}

/// An interface saves what it changed, and hears what others did.
#[tokio::test]
async fn the_preferences_of_two_windows_do_not_undo_each_other() {
    let _turn = turn().await;
    let (core, _) = common::core();
    let profile = core.list_profiles().unwrap().active;
    let before = core.get_settings().unwrap().ui;
    Settings::load_profile(&profile)
        .unwrap()
        .change(|s| {
            s.ui.sync.minutes = 30;
            s.ui.locale = Some("en".into()); // what the user presses next wins
        })
        .unwrap();
    let mut after = before.clone();
    after.locale = Some("es".into());
    let now = core.set_ui_settings(profile.as_str().into(), before, after).unwrap();
    assert_eq!((now.locale.as_deref(), now.sync.minutes), (Some("es"), 30));
    let saved = Settings::load_profile(&profile).unwrap().ui;
    assert_eq!((saved.locale.as_deref(), saved.sync.minutes), (Some("es"), 30));
}

/// Saved in between, it is not the damage that was told about.
#[tokio::test]
async fn a_file_damaged_again_is_told_about_again() {
    let _turn = turn().await;
    let (core, _) = common::core();
    let home = core.list_profiles().unwrap().active;
    let work = add_profile(&core, "Work");
    let file = common::config().join("profiles\\work.toml");
    let mut copies = Vec::new();
    for content in ["oops", "oops", "again"] {
        std::fs::write(&file, content).unwrap();
        core.switch_profile(work.clone()).unwrap();
        let [damaged] = &core.take_damaged_settings()[..] else { panic!("not told about {content}") };
        assert_eq!(damaged.file, file);
        assert_eq!(std::fs::read_to_string(&damaged.copy).unwrap(), content);
        copies.push(damaged.copy.clone());
        core.switch_profile(home.clone()).unwrap();
        core.switch_profile(work.clone()).unwrap();
        assert_eq!(core.take_damaged_settings(), []);
        core.add_favorite("C:/work".into()).unwrap();
        core.switch_profile(home.clone()).unwrap();
    }
    assert_eq!(copies[0], copies[1]);
    assert_eq!(std::fs::read_to_string(&copies[0]).unwrap(), "oops", "the first copy is gone");
}
