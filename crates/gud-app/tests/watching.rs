//! What another program does to an open repository is noticed, wherever Git
//! keeps it. With the Git that is installed: which files it touches is its
//! own business and differs between versions.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{git, init_repo, text, until, Events};
use gud_app::{Core, Event};
use tempfile::TempDir;

struct Watched {
    _core: Core,
    events: Arc<Events>,
    path: PathBuf,
}

impl Watched {
    async fn open(path: &Path) -> Self {
        let (core, events) = common::core();
        let opened = core.open_repo(text(path), Some(false)).await.unwrap();
        Self { _core: core, events, path: PathBuf::from(opened.path) }
    }

    fn told(&self) -> usize {
        let events = self.events.0.lock().unwrap();
        assert!(events
            .iter()
            .all(|event| matches!(event, Event::FsChanged { path } if *path == text(&self.path))));
        events.len()
    }

    /// Until what was done before is over.
    async fn rest(&self) {
        loop {
            let before = self.told();
            tokio::time::sleep(gud_watch::DEFAULT_QUIET * 2).await;
            if self.told() == before {
                return self.events.0.lock().unwrap().clear();
            }
        }
    }

    /// Does this in `folder` and waits until it is told.
    async fn notices(&self, folder: &Path, args: &[&str]) {
        self.rest().await;
        git(folder, args);
        until(&format!("git {args:?} was not noticed"), || self.told() > 0).await;
    }

    async fn ignores(&self, folder: &Path, args: &[&str]) {
        self.rest().await;
        git(folder, args);
        tokio::time::sleep(gud_watch::DEFAULT_QUIET * 3).await;
        assert_eq!(self.told(), 0, "git {args:?} has changed nothing");
    }

    async fn notices_write(&self, file: &Path, content: &str) {
        self.rest().await;
        std::fs::write(file, content).unwrap();
        until(&format!("{} was not noticed", file.display()), || self.told() > 0).await;
    }
}

fn commit(repo: &Path, message: &str) {
    git(repo, &["commit", "-q", "--allow-empty", "-m", message]);
}

/// A copy with the newest of four commits, and where it comes from.
fn shallow(tmp: &TempDir) -> (PathBuf, PathBuf) {
    let origin = init_repo(tmp);
    for message in ["c2", "c3", "c4"] {
        commit(&origin, message);
    }
    let url = format!("file:///{}", text(&origin).replace('\\', "/"));
    let copy = origin.with_file_name("copy");
    git(tmp.path(), &["clone", "-q", "--depth", "1", &url, "copy"]);
    (copy, origin)
}

#[tokio::test]
async fn more_or_less_of_the_history_is_noticed_and_a_fetch_without_news_is_not() {
    let tmp = TempDir::new().unwrap();
    let (copy, _) = shallow(&tmp);
    let watched = Watched::open(&copy).await;
    watched.notices(&copy, &["fetch", "-q", "--deepen", "1"]).await;
    watched.notices(&copy, &["fetch", "-q", "--unshallow"]).await;
    // As the check for new commits does it.
    let look = ["fetch", "-q", "--all", "--prune", "--no-write-fetch-head"];
    watched.ignores(&copy, &look).await;
    watched.ignores(&copy, &look).await;
}

#[tokio::test]
async fn what_the_folder_of_git_says_about_files_and_worktrees_is_noticed() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp);
    let watched = Watched::open(&repo).await;
    watched.notices_write(&repo.join(".git/info/exclude"), "*.log\n").await;
    watched.notices_write(&repo.join(".git/config"), "[core]\n\trepositoryformatversion = 0\n").await;
    watched.notices(&repo, &["sparse-checkout", "set", "src"]).await;

    let other = repo.with_file_name("other");
    watched.notices(&repo, &["worktree", "add", "-q", "-b", "topic", "../other"]).await;
    watched.notices(&other, &["checkout", "-q", "-b", "elsewhere"]).await;
    watched.notices(&repo, &["worktree", "move", "../other", "../moved"]).await;
    // The files another worktree has staged are not shown here.
    std::fs::write(tmp.path().join("moved/src/b.txt"), "b").unwrap();
    watched.ignores(&tmp.path().join("moved"), &["add", "-A"]).await;
}
