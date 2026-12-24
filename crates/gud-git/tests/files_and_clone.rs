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
