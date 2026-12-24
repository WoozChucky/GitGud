//! Staging, discarding and cloning against real repositories: awkward file
//! names, long lists, repositories without commits, cancellation, and the
//! profile scope.

use std::path::{Path, PathBuf};

use gud_git::ops::{
    add_remote, clone, commits_only_on, delete_remote_branch, discard, remote_branches, remotes,
    remove_remote, set_remote_url, stage, status, unstage, StatusEntry,
};
use gud_git::{GitExecutor, GitScope};
use tempfile::TempDir;

async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

async fn repo() -> (TempDir, PathBuf, GitExecutor) {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("repo");
    std::fs::create_dir(&path).unwrap();
    git(&path, &["init", "-q", "-b", "main"]).await;
    git(&path, &["config", "user.name", "Repo Author"]).await;
    git(&path, &["config", "user.email", "repo@test.invalid"]).await;
    git(&path, &["config", "commit.gpgsign", "false"]).await;
    git(&path, &["config", "core.autocrlf", "false"]).await;
    (tmp, path, GitExecutor::system())
}

fn write(repo: &Path, file: &str, text: &str) {
    let path = repo.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn list(files: &[&str]) -> Vec<String> {
    files.iter().map(|f| f.to_string()).collect()
}

async fn staged(repo: &Path) -> Vec<String> {
    git(repo, &["-c", "core.quotepath=off", "diff", "--cached", "--name-only"])
        .await
        .lines()
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn brackets_in_a_file_name_are_not_a_pattern() {
    let (_tmp, repo, exec) = repo().await;
    write(&repo, "[id].tsx", "a");
    write(&repo, "i.tsx", "b");
    stage(&exec, &repo, &list(&["[id].tsx"])).await.unwrap();
    assert_eq!(staged(&repo).await, ["[id].tsx"]);
    stage(&exec, &repo, &[]).await.unwrap();
    unstage(&exec, &repo, &list(&["[id].tsx"])).await.unwrap();
    assert_eq!(staged(&repo).await, ["i.tsx"]);
}

#[tokio::test]
async fn unstaging_works_before_the_first_commit() {
    let (_tmp, repo, exec) = repo().await;
    write(&repo, "a.txt", "a");
    write(&repo, "b.txt", "b");
    stage(&exec, &repo, &[]).await.unwrap();
    unstage(&exec, &repo, &list(&["a.txt"])).await.unwrap();
    assert_eq!(staged(&repo).await, ["b.txt"]);
    unstage(&exec, &repo, &[]).await.unwrap();
    assert!(staged(&repo).await.is_empty());
}

/// More paths than fit on a Windows command line (32k characters).
#[tokio::test]
async fn long_lists_of_files() {
    let (_tmp, repo, exec) = repo().await;
    let files: Vec<String> = (0..900)
        .map(|n| format!("a-rather-long-folder-name-to-fill-the-line/file-number-{n:04}.txt"))
        .collect();
    for file in &files {
        write(&repo, file, "x");
    }
    stage(&exec, &repo, &files).await.unwrap();
    assert_eq!(staged(&repo).await.len(), files.len());
    unstage(&exec, &repo, &files).await.unwrap();
    assert!(staged(&repo).await.is_empty());
    discard(&exec, &repo, &[], &files).await.unwrap();
    assert!(status(&exec, &repo).await.unwrap().entries.is_empty());
}

#[tokio::test]
async fn discard_keeps_staged_work_and_other_files() {
    let (_tmp, repo, exec) = repo().await;
    write(&repo, "a.txt", "one\n");
    write(&repo, "gone.txt", "here\n");
    stage(&exec, &repo, &[]).await.unwrap();
    git(&repo, &["commit", "-q", "-m", "first"]).await;
    write(&repo, "a.txt", "staged\n");
    stage(&exec, &repo, &list(&["a.txt"])).await.unwrap();
    write(&repo, "a.txt", "unstaged\n");
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    write(&repo, "[new].txt", "x");
    write(&repo, "n.txt", "keep me");

    discard(&exec, &repo, &list(&["a.txt", "gone.txt"]), &list(&["[new].txt"])).await.unwrap();
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "staged\n");
    assert!(repo.join("gone.txt").exists());
    assert!(!repo.join("[new].txt").exists());
    assert_eq!(std::fs::read_to_string(repo.join("n.txt")).unwrap(), "keep me");

    // Nothing selected must never mean everything.
    discard(&exec, &repo, &[], &[]).await.unwrap();
    let left = status(&exec, &repo).await.unwrap().entries;
    assert!(left.iter().any(|e| matches!(e, StatusEntry::Untracked { path } if path == "n.txt")), "{left:?}");
}

#[tokio::test]
async fn clone_reports_progress_and_the_folder() {
    let (tmp, repo, exec) = repo().await;
    write(&repo, "a.txt", "one\n");
    stage(&exec, &repo, &[]).await.unwrap();
    git(&repo, &["commit", "-q", "-m", "first"]).await;
    git(&repo, &["branch", "topic/x"]).await;
    let url = format!("file:///{}", repo.to_string_lossy().replace('\\', "/").trim_start_matches('/'));

    let mut lines = Vec::new();
    let made = clone(&exec, &url, tmp.path(), "copy", |p| lines.push(p), std::future::pending())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(made, tmp.path().join("copy"));
    assert!(made.join("a.txt").exists());
    assert!(lines.iter().any(|p| p.percent == Some(100)), "{lines:?}");

    // A second clone must not touch the folder that is there.
    let again = clone(&exec, &url, tmp.path(), "copy", |_| {}, std::future::pending()).await.unwrap_err();
    assert!(again.to_string().contains("not empty"), "{again}");

    // While at it: deleting a branch on the remote.
    delete_remote_branch(&exec, &made, "origin", "topic/x").await.unwrap();
    assert!(remote_branches(&exec, &made).await.unwrap().iter().all(|b| b.name != "topic/x"));
    assert!(!git(&repo, &["branch", "--list"]).await.contains("topic/x"));
}

#[tokio::test]
async fn deleting_branches_says_what_is_lost_and_accepts_a_missing_remote_one() {
    let (tmp, server, exec) = repo().await;
    write(&server, "a.txt", "1");
    git(&server, &["add", "-A"]).await;
    git(&server, &["commit", "-qm", "one"]).await;
    git(&server, &["branch", "topic/x"]).await;
    let made = tmp.path().join("copy");
    git(tmp.path(), &["clone", "-q", &server.to_string_lossy(), "copy"]).await;
    git(&made, &["config", "user.name", "A"]).await;
    git(&made, &["config", "user.email", "a@test.invalid"]).await;
    git(&made, &["checkout", "-q", "topic/x"]).await;
    git(&made, &["commit", "-q", "--allow-empty", "-m", "pushed"]).await;
    git(&made, &["push", "-q"]).await;
    git(&made, &["commit", "-q", "--allow-empty", "-m", "only here"]).await;
    git(&made, &["checkout", "-q", "main"]).await;

    let lost = |local, remote| commits_only_on(&exec, &made, local, remote);
    let (local, remote) = (Some("topic/x"), Some("origin/topic/x"));
    assert_eq!(lost(local, None).await.unwrap(), 1);
    assert_eq!(lost(None, remote).await.unwrap(), 0, "the local branch has them");
    assert_eq!(lost(local, remote).await.unwrap(), 2);
    git(&made, &["tag", "keep", "topic/x"]).await;
    assert_eq!(lost(local, remote).await.unwrap(), 0, "a tag has them");
    assert!(lost(Some("gone"), None).await.is_err());

    // Somebody else deleted it on the server already.
    git(&server, &["branch", "-D", "topic/x"]).await;
    delete_remote_branch(&exec, &made, "origin", "topic/x").await.unwrap();
    assert!(remote_branches(&exec, &made).await.unwrap().iter().all(|b| b.name != "topic/x"));
    assert!(delete_remote_branch(&exec, &made, "nowhere", "topic/x").await.is_err());
}

#[tokio::test]
async fn failed_and_cancelled_clones_leave_nothing_behind() {
    let (tmp, repo, exec) = repo().await;
    let missing = tmp.path().join("missing").to_string_lossy().into_owned();
    let error = clone(&exec, &missing, tmp.path(), "copy", |_| {}, std::future::pending()).await.unwrap_err();
    assert!(error.to_string().contains("fatal"), "{error}");
    assert!(!tmp.path().join("copy").exists());

    // An address that would be an option without the `--`.
    let option = clone(&exec, "--upload-pack=evil", tmp.path(), "copy", |_| {}, std::future::pending()).await;
    assert!(option.is_err());

    let url = repo.to_string_lossy().into_owned();
    let cancelled = clone(&exec, &url, tmp.path(), "copy", |_| {}, std::future::ready(())).await.unwrap();
    // Such a small clone may win the race; if it did not, nothing is left.
    assert_eq!(cancelled.is_some(), tmp.path().join("copy").exists());
}

#[tokio::test]
async fn the_profile_identity_signs_commits_and_can_change() {
    let (_tmp, repo, exec) = repo().await;
    let clone = exec.clone();
    exec.set_scope(GitScope {
        profile: "work".into(),
        user_name: "Work Name".into(),
        user_email: "me@work.test".into(),
    });
    let run = clone.run_ok(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]).await.unwrap();
    assert!(run.command_id.starts_with("work/"), "{}", run.command_id);
    assert_eq!(
        git(&repo, &["log", "-1", "--format=%an <%ae> %cn"]).await,
        "Work Name <me@work.test> Work Name"
    );

    exec.set_scope(GitScope { profile: "default".into(), ..Default::default() });
    clone.run_ok(&repo, &["commit", "-q", "--allow-empty", "-m", "two"]).await.unwrap();
    assert_eq!(git(&repo, &["log", "-1", "--format=%an <%ae>"]).await, "Repo Author <repo@test.invalid>");
}

/// The shell of Git for Windows turns what looks like a path into one before it
/// starts another program, such as the one that asks for a password.
#[cfg(windows)]
#[tokio::test]
async fn no_shell_changes_the_id_of_a_command() {
    let (_tmp, repo, exec) = repo().await;
    for (profile, prefix) in [("work", "work/"), ("", "Unknown/")] {
        exec.set_scope(GitScope { profile: profile.into(), ..Default::default() });
        let alias = "alias.id=!cmd.exe //c set GUD_COMMAND_ID";
        let run = exec.run_ok(&repo, &["-c", alias, "id"]).await.unwrap();
        assert_eq!(run.stdout.trim(), format!("GUD_COMMAND_ID={}", run.command_id));
        assert!(run.command_id.starts_with(prefix), "{}", run.command_id);
    }
}

#[tokio::test]
async fn remotes_can_be_added_changed_and_removed() {
    let (_tmp, repo, exec) = repo().await;
    assert!(remotes(&exec, &repo).await.unwrap().is_empty());
    add_remote(&exec, &repo, "origin", "https://example.invalid/a.git").await.unwrap();
    assert!(add_remote(&exec, &repo, "origin", "x").await.is_err(), "already there");
    assert!(add_remote(&exec, &repo, "--mirror", "x").await.is_err(), "a name, not an option");
    set_remote_url(&exec, &repo, "origin", "https://example.invalid/b.git").await.unwrap();
    assert_eq!(remotes(&exec, &repo).await.unwrap()[0].url, "https://example.invalid/b.git");
    remove_remote(&exec, &repo, "origin").await.unwrap();
    assert!(remotes(&exec, &repo).await.unwrap().is_empty());
}

/// What is in the folder and what is in it, without `.git`.
fn folder(repo: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut left = vec![repo.to_path_buf()];
    while let Some(dir) = left.pop() {
        for path in std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
            if path.is_dir() && path.file_name().unwrap() != ".git" {
                left.push(path);
            } else if path.is_file() {
                let name = path.strip_prefix(repo).unwrap().to_str().unwrap().replace('\\', "/");
                files.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    files.sort();
    files
}

fn files(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect()
}

/// Two committed files and an untracked one.
async fn repo_with_files() -> (TempDir, PathBuf, GitExecutor) {
    let (tmp, repo, exec) = repo().await;
    write(&repo, "old.txt", "1\n2\n3\n4\n5\n");
    write(&repo, "other.txt", "other\n");
    stage(&exec, &repo, &[]).await.unwrap();
    git(&repo, &["commit", "-q", "-m", "first"]).await;
    write(&repo, "mine.txt", "mine\n");
    (tmp, repo, exec)
}

#[tokio::test]
async fn discarding_a_file_renamed_in_the_folder_brings_back_only_the_old_one() {
    let (_tmp, repo, exec) = repo_with_files().await;
    let before = folder(&repo);
    std::fs::create_dir(repo.join("src")).unwrap();
    std::fs::rename(repo.join("old.txt"), repo.join("src/new.txt")).unwrap();
    write(&repo, "src/near.txt", "near\n");
    git(&repo, &["add", "-N", "src/new.txt"]).await;
    let entries = status(&exec, &repo).await.unwrap().entries;
    assert!(matches!(&entries[0], StatusEntry::Renamed { xy, .. } if xy == ".R"), "{entries:?}");

    discard(&exec, &repo, &list(&["src/new.txt", "old.txt"]), &[]).await.unwrap();
    let mut after = before.clone();
    after.push(("src/near.txt".into(), "near\n".into()));
    assert_eq!(folder(&repo), after);
    let left = git(&repo, &["status", "--porcelain", "-uall"]).await;
    assert_eq!(left, "?? mine.txt\n?? src/near.txt");
}

#[tokio::test]
async fn discarding_an_announced_file_leaves_neither_a_trace_nor_a_gap() {
    let (_tmp, repo, exec) = repo_with_files().await;
    let before = folder(&repo);
    let discard_and_look = async |name: &str| {
        discard(&exec, &repo, &list(&[name]), &[]).await.unwrap();
        (folder(&repo), git(&repo, &["status", "--porcelain", "-uall"]).await)
    };
    let clean = (before.clone(), "?? mine.txt".to_string());

    // A copy, whose source has changes of its own.
    write(&repo, "copy.txt", "1\n2\n3\n4\n5\n");
    write(&repo, "old.txt", "1\n2\n3\n4\n5\n6\n");
    git(&repo, &["add", "-N", "copy.txt"]).await;
    git(&repo, &["config", "status.renames", "copies"]).await;
    let (after, _) = discard_and_look("copy.txt").await;
    let edited = [("mine.txt", "mine\n"), ("old.txt", "1\n2\n3\n4\n5\n6\n"), ("other.txt", "other\n")];
    assert_eq!(after, files(&edited));
    assert_eq!(discard_and_look("old.txt").await, clean);

    // Gone from the folder already, and there a folder of the same name now.
    write(&repo, "n.txt", "new\n");
    git(&repo, &["add", "-N", "n.txt"]).await;
    std::fs::remove_file(repo.join("n.txt")).unwrap();
    assert_eq!(discard_and_look("n.txt").await, clean);
    write(&repo, "n.txt", "new\n");
    git(&repo, &["add", "-N", "n.txt"]).await;
    std::fs::remove_file(repo.join("n.txt")).unwrap();
    write(&repo, "n.txt/in", "not named\n");
    let (after, _) = discard_and_look("n.txt").await;
    assert!(after.contains(&("n.txt/in".into(), "not named\n".into())), "{after:?}");
    std::fs::remove_dir_all(repo.join("n.txt")).unwrap();

    // An empty file that is staged is more than announced.
    write(&repo, "empty.txt", "");
    stage(&exec, &repo, &list(&["empty.txt"])).await.unwrap();
    write(&repo, "empty.txt", "later\n");
    let (after, left) = discard_and_look("empty.txt").await;
    assert!(after.contains(&("empty.txt".into(), String::new())), "{after:?}");
    assert!(left.contains("A  empty.txt"), "{left}");
    std::fs::remove_file(repo.join("empty.txt")).unwrap();
    assert!(discard_and_look("empty.txt").await.0.contains(&("empty.txt".into(), String::new())));
    git(&repo, &["commit", "-q", "-m", "empty"]).await;
    std::fs::remove_file(repo.join("empty.txt")).unwrap();
    let (after, left) = discard_and_look("empty.txt").await;
    assert!(after.contains(&("empty.txt".into(), String::new())), "{after:?}");
    assert_eq!(left, "?? mine.txt");

    // Not known to the index any more, but to the last commit.
    git(&repo, &["rm", "-q", "--cached", "old.txt"]).await;
    git(&repo, &["add", "-N", "old.txt"]).await;
    let (_, left) = discard_and_look("old.txt").await;
    assert_eq!(left, "D  old.txt\n?? mine.txt");
}

#[tokio::test]
async fn discarding_an_announced_file_works_before_the_first_commit() {
    let (_tmp, repo, exec) = repo().await;
    write(&repo, "a.txt", "a\n");
    write(&repo, "b.txt", "b\n");
    git(&repo, &["add", "-N", "a.txt", "b.txt"]).await;
    std::fs::remove_file(repo.join("b.txt")).unwrap();
    discard(&exec, &repo, &list(&["a.txt", "b.txt"]), &[]).await.unwrap();
    assert_eq!(folder(&repo), []);
    assert_eq!(git(&repo, &["status", "--porcelain"]).await, "");
}

/// Windows has one file for both names, so the new one has to go first.
#[tokio::test]
async fn discarding_brings_back_a_name_that_differs_only_in_case() {
    for announced in [true, false] {
        let (_tmp, repo, exec) = repo_with_files().await;
        let before = folder(&repo);
        git(&repo, &["config", "core.ignorecase", "false"]).await;
        std::fs::rename(repo.join("old.txt"), repo.join("OLD.txt")).unwrap();
        write(&repo, "OLD.txt", "1\n2\n3\n4\n5\n6\n");
        let (tracked, untracked) = if announced {
            git(&repo, &["add", "-N", "OLD.txt"]).await;
            (list(&["OLD.txt", "old.txt"]), vec![])
        } else {
            (list(&["old.txt"]), list(&["OLD.txt"]))
        };
        discard(&exec, &repo, &tracked, &untracked).await.unwrap();
        assert_eq!(folder(&repo), before);
        assert_eq!(git(&repo, &["status", "--porcelain"]).await, "?? mine.txt");
    }
}

#[tokio::test]
async fn discarding_does_not_delete_what_took_the_place_of_a_file() {
    let (_tmp, repo, exec) = repo_with_files().await;
    write(&repo, "dir/a.txt", "a\n");
    stage(&exec, &repo, &list(&["dir/a.txt"])).await.unwrap();
    git(&repo, &["commit", "-q", "-m", "second"]).await;
    std::fs::remove_file(repo.join("old.txt")).unwrap();
    write(&repo, "old.txt/in", "not named\n");
    std::fs::remove_dir_all(repo.join("dir")).unwrap();
    write(&repo, "dir", "not named either\n");
    let before = folder(&repo);
    for path in ["old.txt", "dir/a.txt"] {
        let error = discard(&exec, &repo, &list(&[path]), &[]).await.unwrap_err().to_string();
        assert!(error.contains("in the way"), "{error}");
        assert_eq!(folder(&repo), before);
    }
    // Named as well, it goes.
    let (tracked, untracked) = (list(&["old.txt", "dir/a.txt"]), list(&["old.txt/in", "dir"]));
    discard(&exec, &repo, &tracked, &untracked).await.unwrap();
    assert_eq!(git(&repo, &["status", "--porcelain"]).await, "?? mine.txt");
}

async fn left(repo: &Path) -> String {
    git(repo, &["status", "--porcelain", "-uall"]).await
}

/// One changed, one new, one announced and one missing file.
async fn repo_with_changes() -> (TempDir, PathBuf, GitExecutor) {
    let (tmp, repo, exec) = repo_with_files().await;
    write(&repo, "gone.txt", "gone\n");
    stage(&exec, &repo, &list(&["gone.txt"])).await.unwrap();
    git(&repo, &["commit", "-q", "-m", "second"]).await;
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    write(&repo, "old.txt", "changed\n");
    write(&repo, "n.txt", "announced\n");
    git(&repo, &["add", "-N", "n.txt"]).await;
    (tmp, repo, exec)
}

#[tokio::test]
async fn a_discard_that_fails_has_deleted_nothing() {
    let (_tmp, repo, exec) = repo_with_changes().await;
    let before = folder(&repo);
    let (all, new) = (list(&["old.txt", "gone.txt", "n.txt"]), list(&["mine.txt"]));
    let lock = repo.join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    let error = discard(&exec, &repo, &all, &new).await.unwrap_err().to_string();
    assert!(error.contains("index.lock"), "{error}");
    assert_eq!(folder(&repo), before);
    // Only the last step needs the lock here.
    std::fs::remove_file(&lock).unwrap();
    write(&repo, "gone.txt/in", "in\n");
    let before = folder(&repo);
    std::fs::write(&lock, "").unwrap();
    discard(&exec, &repo, &list(&["gone.txt"]), &list(&["gone.txt/in"])).await.unwrap_err();
    assert_eq!(folder(&repo), before);
    std::fs::remove_file(&lock).unwrap();
    // Something in the way, which is not named.
    let error = discard(&exec, &repo, &all, &new).await.unwrap_err().to_string();
    assert_eq!(error, "gone.txt/in is in the way of gone.txt: move it away first");
    assert_eq!(folder(&repo), before);

    let new = list(&["mine.txt", "gone.txt/in"]);
    discard(&exec, &repo, &all, &new).await.unwrap();
    assert_eq!(left(&repo).await, "");
}

#[cfg(windows)]
#[tokio::test]
async fn a_discard_deletes_nothing_when_a_changed_file_is_open_elsewhere() {
    use std::os::windows::fs::OpenOptionsExt;
    let open = |path: PathBuf| std::fs::OpenOptions::new().read(true).share_mode(1).open(path).unwrap();
    let (_tmp, repo, exec) = repo_with_changes().await;
    let (all, new) = (list(&["old.txt", "gone.txt", "n.txt"]), list(&["mine.txt"]));
    let held = open(repo.join("old.txt"));
    let error = discard(&exec, &repo, &all, &new).await.unwrap_err().to_string();
    assert!(error.contains("old.txt"), "{error}");
    for file in ["old.txt", "n.txt", "mine.txt"] {
        assert_ne!(std::fs::read_to_string(repo.join(file)).unwrap(), "", "{file}");
    }
    drop(held);
    // What takes the place of a missing file goes by its name as well.
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    write(&repo, "gone.txt/in", "in\n");
    let held = open(repo.join("mine.txt"));
    discard(&exec, &repo, &list(&["gone.txt"]), &list(&["mine.txt", "gone.txt/in"])).await.unwrap_err();
    assert!(repo.join("gone.txt/in").exists());
    drop(held);
    std::fs::remove_dir_all(repo.join("gone.txt")).unwrap();
    for file in ["n.txt", "mine.txt"] {
        let held = open(repo.join(file));
        let error = discard(&exec, &repo, &all, &new).await.unwrap_err().to_string();
        assert!(error.contains(file), "{error}");
        drop(held);
        // It can be tried again: the file is new now.
        assert!(left(&repo).await.contains(file));
        let now = list(&["n.txt", "mine.txt"]);
        if file == "mine.txt" {
            discard(&exec, &repo, &[], &now).await.unwrap();
        } else {
            git(&repo, &["add", "-N", file]).await;
        }
    }
    assert_eq!(left(&repo).await, "");
}

#[tokio::test]
async fn folders_without_files_are_not_in_the_way() {
    let (_tmp, repo, exec) = repo_with_files().await;
    let before = folder(&repo);
    let replace = || {
        std::fs::remove_file(repo.join("old.txt")).unwrap();
        write(&repo, "old.txt/s/in.txt", "in\n");
    };
    replace();
    let old = list(&["old.txt"]);
    discard(&exec, &repo, &old, &list(&["old.txt/s/in.txt"])).await.unwrap();
    assert_eq!(folder(&repo), before);
    // Left there by an earlier try.
    replace();
    std::fs::remove_file(repo.join("old.txt/s/in.txt")).unwrap();
    discard(&exec, &repo, &old, &[]).await.unwrap();
    assert_eq!(folder(&repo), before);
    // Ignored files are files.
    replace();
    write(&repo, ".git/info/exclude", "*.log\n");
    write(&repo, "old.txt/s/t/x.log", "log\n");
    let error = discard(&exec, &repo, &old, &list(&["old.txt/s/in.txt"])).await.unwrap_err().to_string();
    assert_eq!(error, "old.txt/s/t/x.log is in the way of old.txt: move it away first");
    assert!(repo.join("old.txt/s/in.txt").exists());
}

#[tokio::test]
async fn a_new_file_that_became_something_else_is_left_alone() {
    let (_tmp, repo, exec) = repo_with_files().await;
    let mine = list(&["mine.txt"]);
    std::fs::remove_file(repo.join("mine.txt")).unwrap();
    write(&repo, "mine.txt/never.txt", "never named\n");
    let before = folder(&repo);
    discard(&exec, &repo, &[], &mine).await.unwrap();
    assert_eq!(folder(&repo), before);
    // Ignored since then, or committed.
    std::fs::remove_dir_all(repo.join("mine.txt")).unwrap();
    write(&repo, "mine.txt", "mine\n");
    write(&repo, ".git/info/exclude", "mine.txt\n");
    discard(&exec, &repo, &[], &mine).await.unwrap();
    git(&repo, &["add", "-f", "mine.txt"]).await;
    write(&repo, "mine.txt", "later\n");
    discard(&exec, &repo, &[], &mine).await.unwrap();
    assert_eq!(std::fs::read_to_string(repo.join("mine.txt")).unwrap(), "later\n");
}

/// A repository with a commit of its own.
async fn nest(repo: &Path, name: &str) {
    write(repo, &format!("{name}/work.txt"), "work\n");
    let nested = repo.join(name);
    git(&nested, &["init", "-q", "-b", "main"]).await;
    git(
        &nested,
        &[
            "-c",
            "user.name=N",
            "-c",
            "user.email=n@test.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "nested",
        ],
    )
    .await;
}

#[tokio::test]
async fn a_repository_in_the_place_of_a_file_stays() {
    let (_tmp, repo, exec) = repo_with_files().await;
    std::fs::remove_file(repo.join("old.txt")).unwrap();
    nest(&repo, "old.txt").await;
    write(&repo, "other.txt", "changed\n");
    let before = folder(&repo);
    let error =
        discard(&exec, &repo, &list(&["other.txt", "old.txt"]), &list(&["mine.txt"])).await.unwrap_err();
    assert_eq!(error.to_string(), "the repository old.txt is in the way: move it away first");
    assert_eq!(folder(&repo), before);
    assert_eq!(git(&repo.join("old.txt"), &["log", "--format=%s"]).await, "nested");

    // Announced itself, or in the place of an announced file, it stays as well.
    nest(&repo, "nested").await;
    write(&repo, "n.txt", "n\n");
    write(&repo, "f.txt", "f\n");
    git(&repo, &["add", "-N", "nested", "n.txt", "f.txt"]).await;
    std::fs::remove_file(repo.join("n.txt")).unwrap();
    nest(&repo, "n.txt").await;
    std::fs::remove_file(repo.join("f.txt")).unwrap();
    write(&repo, "f.txt/in", "in\n");
    let before = folder(&repo);
    discard(&exec, &repo, &list(&["nested", "n.txt", "f.txt"]), &[]).await.unwrap();
    assert_eq!(folder(&repo), before);
    assert_eq!(git(&repo, &["ls-files"]).await, "old.txt\nother.txt");
}

#[tokio::test]
async fn a_submodule_is_not_in_its_own_way() {
    let (tmp, repo, exec) = repo_with_files().await;
    nest(tmp.path(), "up").await;
    let url = tmp.path().join("up").to_string_lossy().replace('\\', "/");
    git(&repo, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", &url, "sub"]).await;
    git(&repo, &["commit", "-q", "-m", "sub"]).await;
    nest(&repo, "sub").await; // a commit more
    write(&repo, "sub/mine.txt", "mine\n");
    assert_eq!(left(&repo).await, "M sub\n?? mine.txt");
    write(&repo, "old.txt", "changed\n");
    discard(&exec, &repo, &list(&["old.txt", "sub"]), &[]).await.unwrap();
    assert_eq!(std::fs::read_to_string(repo.join("old.txt")).unwrap(), "1\n2\n3\n4\n5\n");
    assert!(repo.join("sub/mine.txt").exists());
}

/// Taken out of the index, announced again and then deleted.
#[tokio::test]
async fn an_announced_file_of_the_last_commit_can_be_gone() {
    let (_tmp, repo, exec) = repo_with_files().await;
    git(&repo, &["rm", "-q", "--cached", "old.txt"]).await;
    git(&repo, &["add", "-N", "old.txt"]).await;
    std::fs::remove_file(repo.join("old.txt")).unwrap();
    let flags = git(&repo, &["status", "--porcelain", "-uno"]).await;
    assert_eq!(flags, "DD old.txt");
    discard(&exec, &repo, &list(&["old.txt"]), &[]).await.unwrap();
    assert_eq!(left(&repo).await, "D  old.txt\n?? mine.txt");
    assert!(!repo.join("old.txt").exists());
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output();
    assert!(made.unwrap().status.success());
}

/// Git takes a junction for a folder and goes into it.
#[cfg(windows)]
#[tokio::test]
async fn nothing_behind_a_junction_is_touched() {
    let (tmp, repo, exec) = repo_with_files().await;
    write(&repo, "dir/a.txt", "a\n");
    write(&repo, "dir/b.txt", "b\n");
    stage(&exec, &repo, &list(&["dir/a.txt", "dir/b.txt"])).await.unwrap();
    git(&repo, &["commit", "-q", "-m", "second"]).await;
    let outside = tmp.path().join("outside");
    for file in ["a.txt", "b.txt", "deep/c.txt"] {
        write(&outside, file, "outside\n");
    }
    write(&repo, "nd/a.txt", "announced\n");
    git(&repo, &["add", "-N", "nd/a.txt"]).await;
    for dir in ["dir", "nd"] {
        std::fs::remove_dir_all(repo.join(dir)).unwrap();
        junction(&repo.join(dir), &outside);
    }
    std::fs::remove_file(repo.join("old.txt")).unwrap();
    junction(&repo.join("old.txt"), &outside);
    write(&repo, "other.txt", "changed\n");
    let before = folder(&outside);
    let refused = async |tracked: &[&str], untracked: &[&str]| {
        let done = discard(&exec, &repo, &list(tracked), &list(untracked)).await;
        assert_eq!(folder(&outside), before);
        assert_eq!(std::fs::read_to_string(repo.join("mine.txt")).unwrap(), "mine\n");
        assert_eq!(std::fs::read_to_string(repo.join("other.txt")).unwrap(), "changed\n");
        done.unwrap_err().to_string()
    };
    assert_eq!(
        refused(&["dir/a.txt", "other.txt"], &["mine.txt"]).await,
        "dir/a.txt lies behind the link dir"
    );
    assert_eq!(refused(&["nd/a.txt"], &["mine.txt"]).await, "nd/a.txt lies behind the link nd");
    assert_eq!(refused(&[], &["mine.txt", "nd/deep/c.txt"]).await, "nd/deep/c.txt lies behind the link nd");
    assert_eq!(refused(&["old.txt"], &[]).await, "the link old.txt is in the way: move it away first");
    nest(tmp.path(), "outside").await;
    let history = git(&outside, &["log", "--format=%s"]).await;
    let error = discard(&exec, &repo, &list(&["old.txt"]), &[]).await.unwrap_err().to_string();
    assert_eq!(error, "the link old.txt is in the way: move it away first");
    assert_eq!(git(&outside, &["log", "--format=%s"]).await, history);
}

#[cfg(windows)]
#[tokio::test]
async fn a_repository_behind_a_junction_is_like_any_other() {
    let (tmp, repo, exec) = repo_with_changes().await;
    let link = tmp.path().join("link");
    junction(&link, &repo);
    let all = list(&["old.txt", "gone.txt", "n.txt"]);
    discard(&exec, &link, &all, &list(&["mine.txt"])).await.unwrap();
    assert_eq!(left(&repo).await, "");
}

/// Discarding would solve it, or delete a file of the other side.
#[tokio::test]
async fn files_in_conflict_are_not_discarded() {
    let (_tmp, repo, exec) = repo_with_files().await;
    let commit = async |what: &str| git(&repo, &["commit", "-q", "-m", what]).await;
    git(&repo, &["checkout", "-q", "-b", "side"]).await;
    git(&repo, &["mv", "old.txt", "theirs.txt"]).await;
    commit("theirs").await;
    git(&repo, &["checkout", "-q", "main"]).await;
    git(&repo, &["mv", "old.txt", "ours.txt"]).await;
    commit("ours").await;
    let merge = tokio::process::Command::new("git").args(["merge", "-q", "side"]).current_dir(&repo).output();
    assert!(!merge.await.unwrap().status.success());
    let (before, flags) = (folder(&repo), left(&repo).await);
    assert_eq!(flags, "DD old.txt\nAU ours.txt\nUA theirs.txt\n?? mine.txt");
    for path in ["old.txt", "ours.txt", "theirs.txt"] {
        let error =
            discard(&exec, &repo, &list(&[path]), &list(&["mine.txt"])).await.unwrap_err().to_string();
        assert!(error.contains(path), "{error}");
        assert_eq!((folder(&repo), left(&repo).await), (before.clone(), flags.clone()));
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_name_in_another_case_that_was_not_named_is_in_the_way() {
    let (_tmp, repo, exec) = repo_with_files().await;
    git(&repo, &["config", "core.ignorecase", "false"]).await;
    std::fs::rename(repo.join("old.txt"), repo.join("OLD.txt")).unwrap();
    let before = folder(&repo);
    let error = discard(&exec, &repo, &list(&["old.txt"]), &list(&["mine.txt"])).await.unwrap_err();
    assert_eq!(error.to_string(), "old.txt is there in another case: move it away first");
    assert_eq!(folder(&repo), before);

    // In a folder that was renamed like that, git takes the old file for changed.
    write(&repo, "dir/a.txt", "a\n");
    stage(&exec, &repo, &list(&["dir/a.txt"])).await.unwrap();
    git(&repo, &["commit", "-q", "-m", "second"]).await;
    std::fs::rename(repo.join("dir"), repo.join("Dir")).unwrap();
    write(&repo, "Dir/a.txt", "changed\n");
    discard(&exec, &repo, &list(&["dir/a.txt"]), &list(&["Dir/a.txt"])).await.unwrap();
    assert_eq!(std::fs::read_to_string(repo.join("dir/a.txt")).unwrap(), "a\n");
}
