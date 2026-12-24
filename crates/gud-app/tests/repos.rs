//! Repository commands as an interface calls them, on repositories in
//! temporary folders. Whatever counts as a remote is a folder too.

mod common;

use std::time::Duration;

use common::{git, init_repo, text, until, SlowPush};
use gud_app::Event;
use tempfile::TempDir;
use tokio::io::AsyncReadExt;
use tokio::time::timeout;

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

#[tokio::test]
async fn two_remote_commands_wait_for_each_other() {
    let repo = SlowPush::new();
    let (core, _) = common::core();
    let path = || repo.path.clone();
    let first = core.push_repo(path(), Some("origin".into()), Some("main".into()), None);
    let second = async {
        repo.started().await;
        let second = core.repo_push_head_to(path(), "origin".into(), "copy".into());
        let let_go = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!(repo.log(), ["start"], "the second did not wait");
            repo.let_go();
        };
        tokio::join!(second, let_go).0
    };
    let (first, second) = tokio::join!(first, second);
    assert_eq!((first.unwrap().code, second.unwrap().code), (Some(0), Some(0)));
    assert_eq!(repo.log(), ["start", "end", "start", "end"]);
}

#[tokio::test]
async fn a_background_fetch_gives_way() {
    let repo = SlowPush::new();
    let (core, _) = common::core();
    let push = core.push_repo(repo.path.clone(), Some("origin".into()), Some("main".into()), None);
    let fetch = async {
        repo.started().await;
        let fetched = core.fetch_in_background(repo.path.clone()).await;
        assert_eq!(repo.log(), ["start"], "it waited for the push");
        repo.let_go();
        fetched
    };
    let (push, fetched) = tokio::join!(push, fetch);
    assert_eq!(fetched, Ok(false));
    push.unwrap();
    assert_eq!(core.fetch_in_background(repo.path.clone()).await, Ok(true), "nobody else is at it");
}

/// Git goes on when nobody waits for its answer, so the next command must
/// still wait for Git.
#[tokio::test]
async fn a_dropped_caller_keeps_the_turn() {
    let repo = SlowPush::new();
    let (core, _) = common::core();
    tokio::select! {
        _ = core.push_repo(repo.path.clone(), Some("origin".into()), Some("main".into()), None) => {
            panic!("nobody let the push go")
        }
        _ = repo.started() => {} // drops the push
    }
    assert_eq!(core.fetch_in_background(repo.path.clone()).await, Ok(false), "git still pushes");
    // One that is dropped before its turn has come gets it all the same.
    tokio::select! {
        _ = core.repo_push_head_to(repo.path.clone(), "origin".into(), "copy".into()) => {
            panic!("it did not wait")
        }
        _ = tokio::time::sleep(Duration::from_millis(100)) => {}
    }
    repo.let_go();
    until("the second push did not come", || repo.log().len() == 4).await;
    drop(timeout(Duration::from_secs(20), core.remote_turn(&repo.path)).await.expect("the turn never ended"));
    assert_eq!(repo.log(), ["start", "end", "start", "end"]);
    git(
        &repo.tmp.path().join("origin.git"),
        &["show-ref", "--verify", "-q", "refs/heads/main", "refs/heads/copy"],
    );
}

/// Only `cancel_clone` ends a clone.
#[tokio::test]
async fn a_clone_goes_on_without_its_caller() {
    let tmp = TempDir::new().unwrap();
    let (core, _) = common::core();
    // A server that never answers.
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("git://{}/app", server.local_addr().unwrap());
    let (mut git, _) = tokio::select! {
        done = core.clone_repo("one".into(), url, text(tmp.path()), "app".into()) => panic!("{done:?}"),
        connection = server.accept() => connection.unwrap(), // drops the clone
    };
    let mut request = [0; 1024];
    let mut ended = false;
    let mut ends_within = async |wait: Duration| {
        let end = async { while git.read(&mut request).await.is_ok_and(|bytes| bytes > 0) {} };
        ended |= timeout(wait, end).await.is_ok();
        ended
    };
    assert!(!ends_within(Duration::from_secs(1)).await, "git ended with its caller");
    core.cancel_clone("one".into()).unwrap();
    assert!(ends_within(Duration::from_secs(20)).await, "the clone could no longer be cancelled");
    until("the folder is still there", || !tmp.path().join("app").exists()).await;
}
