//! What another program does to an open repository is noticed, wherever Git
//! keeps it. With the Git that is installed: which files it touches is its
//! own business and differs between versions.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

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
            .all(|event| matches!(event, Event::FsChanged { path, .. } if *path == text(&self.path))));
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

/// Everything there is to notice when the Git folder is not in the folder.
async fn notices_all(folder: &Path) {
    let watched = Watched::open(folder).await;
    std::fs::write(folder.join("src/a.txt"), "changed").unwrap();
    watched.notices(folder, &["add", "-A"]).await;
    let author = ["-c", "user.name=A", "-c", "user.email=a@test.invalid"];
    watched.notices(folder, &[&author[..], &["commit", "-q", "-m", "outside"]].concat()).await;
    watched.notices(folder, &["branch", "outside"]).await;
    watched.notices(folder, &["checkout", "-q", "--detach"]).await;
    watched.notices(folder, &["branch", "-D", "outside"]).await;
}

#[tokio::test]
async fn a_linked_worktree_is_watched_where_git_keeps_it() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp);
    git(&repo, &["worktree", "add", "-q", "-b", "topic", "../linked"]);
    notices_all(&repo.with_file_name("linked")).await;
}

/// The usual ways to have worktrees without a first one that is special.
#[tokio::test]
async fn a_worktree_beside_or_in_its_git_folder_is_watched() {
    let tmp = TempDir::new().unwrap();
    let origin = init_repo(&tmp);
    let url = text(&origin).replace('\\', "/");
    git(tmp.path(), &["clone", "-q", "--bare", &url, "p.git"]);
    git(tmp.path(), &["clone", "-q", "--bare", &url, "project/.bare"]);
    for (bare, to, folder) in [
        ("p.git", "wt", "p.git/wt"),
        ("project/.bare", "../wt", "project/wt"),
        ("repo/.git", "wt", "repo/.git/wt"),
    ] {
        git(&tmp.path().join(bare), &["worktree", "add", "-q", "-b", "topic", to]);
        let folder = tmp.path().join(folder);
        let watched = Watched::open(&folder).await;
        watched.notices_write(&folder.join("src/a.txt"), "outside").await;
        watched.notices_write(&folder.join("new.txt"), "new").await;
        drop(watched);
        notices_all(&folder).await;
    }
    // Which are only noise for the repository they are in.
    let watched = Watched::open(&origin).await;
    watched.rest().await;
    std::fs::write(origin.join(".git/wt/new.txt"), "newer").unwrap();
    watched.ignores(&origin, &["rev-parse", "HEAD"]).await;
}

/// As who keeps Git folders on another disk has it.
#[tokio::test]
async fn a_git_folder_behind_a_link_is_watched() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp);
    let away = repo.with_file_name("away");
    std::fs::rename(repo.join(".git"), &away).unwrap();
    let mut link = std::process::Command::new("cmd");
    let made = link.args(["/c", "mklink", "/J"]).arg(repo.join(".git")).arg(&away).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    notices_all(&repo).await;
}

#[tokio::test]
async fn a_submodule_is_watched_where_git_keeps_it() {
    let tmp = TempDir::new().unwrap();
    let part = init_repo(&tmp);
    git(tmp.path(), &["init", "-q", "-b", "main", "whole"]);
    let (whole, url) = (part.with_file_name("whole"), text(&part).replace('\\', "/"));
    git(&whole, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", &url, "part"]);
    notices_all(&whole.join("part")).await;
    let watched = Watched::open(&whole).await;
    let author = ["-c", "user.name=A", "-c", "user.email=a@test.invalid"];
    let commit = [&author[..], &["commit", "-q", "--allow-empty", "-m", "in the part"]].concat();
    watched.notices(&whole.join("part"), &commit).await;
}

#[tokio::test]
async fn a_separate_git_folder_is_watched() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp);
    git(&repo, &["init", "-q", "--separate-git-dir", "../elsewhere.git"]);
    assert!(repo.join(".git").is_file());
    notices_all(&repo).await;
}

#[tokio::test]
async fn refs_in_tables_are_noticed() {
    let tmp = TempDir::new().unwrap();
    let origin = init_repo(&tmp);
    let repo = origin.with_file_name("tables");
    let url = text(&origin).replace('\\', "/");
    git(tmp.path(), &["clone", "-q", "--ref-format=reftable", &url, "tables"]);
    let watched = Watched::open(&repo).await;
    watched.notices(&repo, &["branch", "outside"]).await;
    watched.notices(&repo, &["tag", "v1"]).await;
    watched.notices(&repo, &["branch", "-D", "outside"]).await;
    watched.ignores(&repo, &["fetch", "-q", "--all", "--prune", "--no-write-fetch-head"]).await;
    git(&repo, &["worktree", "add", "-q", "-b", "topic", "../linked"]);
    watched.notices(&repo.with_file_name("linked"), &["checkout", "-q", "-b", "more"]).await;
}

#[tokio::test]
async fn a_repository_that_comes_back_is_watched_again() {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let (entry, to) = (entry.as_ref().unwrap(), to.join(entry.as_ref().unwrap().file_name()));
            match entry.file_type().unwrap().is_dir() {
                true => copy(&entry.path(), &to),
                false => drop(std::fs::copy(entry.path(), to).unwrap()),
            }
        }
    }
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp);
    let kept = repo.with_file_name("kept");
    copy(&repo, &kept);
    let watched = Watched::open(&repo).await;
    for _ in 0..2 {
        watched.rest().await;
        std::fs::remove_dir_all(&repo).unwrap();
        until("nobody noticed that it is gone", || watched.told() > 0).await;
        watched.rest().await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        copy(&kept, &repo);
        until("nobody noticed that it is back", || watched.told() > 0).await;
        watched.notices(&repo, &["branch", "outside"]).await;
    }
}

/// All that is shown of a repository but its files and what is staged.
async fn all_but_files(core: &Core, repo: &Path) -> String {
    let path = || text(repo);
    let read = core.repo_overview(path()).await.unwrap();
    let lists = core.repo_lists(path()).await.unwrap();
    assert!(read.complete && lists.complete);
    let submodules = core.repo_submodules(path()).await.unwrap();
    let graph = core.repo_graph(path(), None, None).await.unwrap();
    format!("{:#?}", (read.branches, read.rebase, read.cherry_pick, lists, submodules, graph))
}

/// Does something and answers whether only files are told to have changed. If
/// so, everything else has to be as before, because nobody asks for it.
async fn only_files(watched: &Watched, what: &str, action: impl FnOnce()) -> bool {
    watched.rest().await;
    let before = all_but_files(&watched._core, &watched.path).await;
    action();
    until(&format!("{what} was not noticed"), || watched.told() > 0).await;
    tokio::time::sleep(gud_watch::DEFAULT_QUIET * 2).await;
    let is_only = |event: &Event| matches!(event, Event::FsChanged { only_files: true, .. });
    let only = watched.events.0.lock().unwrap().iter().all(is_only);
    let after = all_but_files(&watched._core, &watched.path).await;
    assert!(!only || before == after, "{what} is told as a change of files\n{before}\n{after}");
    only
}

/// A repository and what is told about it.
struct Told {
    tmp: TempDir,
    repo: PathBuf,
    watched: Watched,
}

impl Told {
    async fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let repo = init_repo(&tmp);
        Self { watched: Watched::open(&repo).await, tmp, repo }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.repo.join(name)
    }

    fn write(&self, name: &str, content: &str) {
        std::fs::write(self.file(name), content).unwrap();
    }

    /// Whether a command is told as a change of files only.
    async fn git(&self, args: &[&str]) -> bool {
        only_files(&self.watched, &args.join(" "), || git(&self.repo, args)).await
    }

    async fn only_files(&self, what: &str, action: impl FnOnce()) -> bool {
        only_files(&self.watched, what, action).await
    }
}

#[tokio::test]
async fn saved_files_are_told_as_files() {
    let told = Told::new().await;
    let (file, write) = (|name| told.file(name), |name, content| told.write(name, content));
    assert!(told.only_files("a saved file", || write("src/a.txt", "two")).await);
    // As many editors save.
    let by_name = || {
        write("src/a.tmp", "three");
        std::fs::rename(file("src/a.txt"), file("src/a.old")).unwrap();
        std::fs::rename(file("src/a.tmp"), file("src/a.txt")).unwrap();
        std::fs::remove_file(file("src/a.old")).unwrap();
    };
    assert!(told.only_files("a file saved by its name", by_name).await);
    assert!(told.only_files("a deleted folder", || std::fs::remove_dir_all(file("src")).unwrap()).await);
}

#[tokio::test]
async fn staged_files_are_told_as_files() {
    let told = Told::new().await;
    assert!(told.only_files("a new file", || told.write("new.txt", "new")).await);
    assert!(told.git(&["add", "-A"]).await);
    assert!(told.git(&["reset", "-q", "--", "new.txt"]).await);
    std::fs::remove_file(told.file("src/a.txt")).unwrap();
    assert!(told.git(&["checkout", "-q", "--", "src"]).await);
}

#[tokio::test]
async fn commits_and_branches_are_more_than_files() {
    let told = Told::new().await;
    assert!(!told.git(&["commit", "-q", "--allow-empty", "-m", "c2"]).await);
    assert!(!told.git(&["branch", "topic"]).await);
    assert!(!told.git(&["branch", "-D", "topic"]).await);
    assert!(!told.git(&["checkout", "-q", "-b", "other"]).await);
}

#[tokio::test]
async fn tags_remotes_and_stashes_are_more_than_files() {
    let told = Told::new().await;
    assert!(!told.git(&["tag", "v1"]).await);
    assert!(!told.git(&["pack-refs", "--all"]).await);
    assert!(!told.git(&["remote", "add", "origin", "https://a.invalid/x.git"]).await);
    told.write("src/a.txt", "to stash");
    assert!(!told.git(&["stash", "-q"]).await);
    assert!(!told.git(&["stash", "drop", "-q"]).await);
}

#[tokio::test]
async fn worktrees_and_shared_settings_are_more_than_files() {
    let told = Told::new().await;
    assert!(!told.git(&["worktree", "add", "-q", "inner", "-b", "inner"]).await);
    assert!(told.only_files("a file with worktrees", || told.write("src/a.txt", "two")).await);
    // The folder of the worktree says nothing about what is in it when it goes.
    let away = told.tmp.path().join("away");
    assert!(
        !told.only_files("a worktree gone", || std::fs::rename(told.file("inner"), &away).unwrap()).await
    );

    // Settings the team shares in the folder.
    git(&told.repo, &["config", "include.path", "../.gitconfig"]);
    let shared = "[remote \"team\"]\n\turl = https://a.invalid/team.git\n";
    assert!(!told.only_files("shared settings", || told.write(".gitconfig", shared)).await);
}

#[tokio::test]
async fn what_a_submodule_has_is_more_than_files() {
    let tmp = TempDir::new().unwrap();
    let part = init_repo(&tmp);
    commit(&part, "c2");
    let whole = part.with_file_name("whole");
    git(tmp.path(), &["init", "-q", "-b", "main", "whole"]);
    let url = text(&part).replace('\\', "/");
    let watched = Watched::open(&whole).await;
    let add = ["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", &url, "part"];
    let run = |args: &[&str]| git(&whole, args);
    let is_only = async |what: &str, action: &dyn Fn()| only_files(&watched, what, action).await;
    let author = ["-c", "user.name=A", "-c", "user.email=a@test.invalid", "-c", "commit.gpgsign=false"];
    run(&[&author[..], &["commit", "-q", "--allow-empty", "-m", "c1"]].concat());

    assert!(!is_only("a submodule", &|| run(&add)).await);
    assert!(
        !is_only("a commit with it", &|| run(&[&author[..], &["commit", "-q", "-m", "x"]].concat())).await
    );
    let in_part = |args: &[&str]| git(&whole.join("part"), args);
    assert!(!is_only("another commit in it", &|| in_part(&["checkout", "-q", "HEAD~1"])).await);
    assert!(!is_only("that commit staged", &|| run(&["add", "part"])).await);
    let write = || std::fs::write(whole.join("part/src/a.txt"), "changed").unwrap();
    assert!(is_only("a saved file in it", &write).await);
    let away = tmp.path().join("away");
    assert!(!is_only("its folder gone", &|| std::fs::rename(whole.join("part"), &away).unwrap()).await);
}

/// Whoever has read after a change was over need not read again for it.
#[tokio::test]
async fn a_change_is_told_with_the_moment_it_was_over() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp);
    let watched = Watched::open(&repo).await;
    watched.rest().await;
    let before = std::time::Instant::now();
    git(&repo, &["branch", "topic"]);
    let after = std::time::Instant::now();
    until("the branch was not noticed", || watched.told() > 0).await;
    let events = watched.events.0.lock().unwrap();
    let Event::FsChanged { last, .. } = events[0] else { panic!("something else") };
    assert!(last >= before && last < after + gud_watch::DEFAULT_QUIET, "not when it was told");
}
