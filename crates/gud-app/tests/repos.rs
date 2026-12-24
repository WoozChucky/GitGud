//! Repository commands as an interface calls them, on repositories in
//! temporary folders. Whatever counts as a remote is a folder too.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use gud_app::Event;
use tempfile::TempDir;

/// Raw git for fixtures.
fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git").args(args).current_dir(dir).output().expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
}

/// A repository with one commit, in a folder of its own inside `tmp`.
fn init_repo(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "Test Author"]);
    git(&repo, &["config", "user.email", "author@test.invalid"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("src/a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "c1"]);
    // Git reports long names; the temp folder may be given by its short one.
    let long = repo.canonicalize().unwrap();
    PathBuf::from(long.to_string_lossy().trim_start_matches(r"\\?\"))
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

/// Waits until `done`, but not for ever.
async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{what}: still waiting after 20 seconds");
}

#[tokio::test]
async fn opening_twice_keeps_one_watcher() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp);
    let (core, events) = common::core();
    let changes = || events.0.lock().unwrap().len();

    // The second time by another name: a folder inside, with slashes.
    let opened = core.open_repo(text(&repo), None).await.unwrap();
    let again = core.open_repo(text(&repo).replace('\\', "/") + "/src/", None).await.unwrap();
    assert_eq!((opened.path.as_str(), again.path.as_str()), (&*text(&repo), &*text(&repo)));
    assert_eq!(opened.report.branch.as_deref(), Some("main"));

    std::fs::write(repo.join("src/a.txt"), "changed").unwrap();
    until("the change was not noticed", || changes() > 0).await;
    tokio::time::sleep(gud_watch::DEFAULT_QUIET * 2).await; // a second watcher is no slower
    assert!(
        matches!(&events.0.lock().unwrap()[..], [Event::FsChanged { path }] if *path == opened.path),
        "one change is told once"
    );

    // So closing it once is enough.
    core.close_repo(opened.path).unwrap();
    std::fs::write(repo.join("src/a.txt"), "changed again").unwrap();
    tokio::time::sleep(gud_watch::DEFAULT_QUIET * 3).await;
    assert_eq!(changes(), 1);
}
