//! Integration tests for Phase 3 rebase ops + sequence-editor wiring. These
//! prove the full chain:
//! executor env → git → shell → editor script → todo edit → git applies
//! it, plus conflict stop/continue/abort against real fixture repos.
//!
//! Editor mechanics are empirically verified on Windows:
//! git launches GIT_SEQUENCE_EDITOR through sh, a double-quoted .bat
//! path works (the executor always quotes there), and sed — from Git's
//! usr/bin — is on the bat's PATH. Unix gets an sh script instead.
//! Editor scripts live in the temp dir, never inside the repo.

use std::path::{Path, PathBuf};

use gud_git::{
    rebase_abort, rebase_continue, rebase_plain, rebase_start, rebase_status, GitExecutor,
    SequenceEditorConfig,
};
use tempfile::TempDir;

/// Executor for ops that can reach a commit-message editor: git opens
/// GIT_EDITOR on `rebase --continue` after a conflict stop — verified on
/// git 2.56 even for a fixup todo edit — and falls through to
/// core.editor/EDITOR/VISUAL the same way when it is unset (on this dev
/// machine that reaches VS Code `code --wait`, which blocks until its
/// window closes). Pinning `true` (a no-op that keeps the pre-filled
/// message) makes the tests hermetic against the machine's editor
/// config. Full message editing is Phase 3 part 2.
fn exec() -> GitExecutor {
    GitExecutor::system().with_env("GIT_EDITOR", "true")
}

/// Raw git for fixture setup + assertions (returns stdout).
async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Commit subjects, newest first.
async fn subjects(dir: &Path) -> Vec<String> {
    git(dir, &["log", "--pretty=format:%s"])
        .await
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

async fn head_branch(dir: &Path) -> String {
    git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]).await.trim().to_string()
}

/// Diverged fixture, all commits real (touch files) so no "became empty"
/// rebase subtleties apply:
///
/// ```text
/// c1 --- m1          (main)
///   \
///    f1 --- f2       (feature, HEAD)
/// ```
///
/// `git rebase -i main` on feature yields a two-line todo.
async fn diverged() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;

    std::fs::write(repo.join("c1.txt"), "one").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("f1.txt"), "f1").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    std::fs::write(repo.join("f2.txt"), "f2").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f2"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("m1.txt"), "m1").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    git(&repo, &["checkout", "-q", "feature"]).await;
    (tmp, repo)
}

/// Conflict fixture: main and feature both change a.txt from the same
/// base, so replaying f2 stops the rebase:
///
/// ```text
/// c1 --- m1            (main: a.txt = main-side)
///   \
///    f1 --- f2         (feature: f1 adds b.txt, f2 sets a.txt = feature-side)
/// ```
async fn conflicting() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;

    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    std::fs::write(repo.join("a.txt"), "feature-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f2"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("a.txt"), "main-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    git(&repo, &["checkout", "-q", "feature"]).await;
    (tmp, repo)
}

// ---- editor scripts ----

/// Exit-code-only editor (0 = accept the todo, 1 = reject it). The
/// platform-appropriate script lives in `dir` (outside the repo).
fn editor_exit(dir: &Path, tag: &str, code: i32) -> PathBuf {
    let p = editor_path(dir, tag);
    #[cfg(windows)]
    std::fs::write(&p, format!("@echo off\r\nexit /b {code}\r\n")).unwrap();
    #[cfg(not(windows))]
    {
        std::fs::write(&p, format!("#!/bin/sh\nexit {code}\n")).unwrap();
        make_executable(&p);
    }
    p
}

/// Editor that rewrites the todo with a sed script (GNU sed address +
/// s-command syntax, e.g. `1s/^pick/drop/`). Exit 0 = edit applied.
fn editor_sed(dir: &Path, tag: &str, sed: &str) -> PathBuf {
    let p = editor_path(dir, tag);
    #[cfg(windows)]
    std::fs::write(&p, format!("@echo off\r\nsed -i.bak \"{sed}\" \"%~1\"\r\nexit /b 0\r\n")).unwrap();
    #[cfg(not(windows))]
    {
        std::fs::write(&p, format!("#!/bin/sh\nsed -i.bak '{sed}' \"$1\"\n")).unwrap();
        make_executable(&p);
    }
    p
}

fn editor_path(dir: &Path, tag: &str) -> PathBuf {
    let name = if cfg!(windows) { format!("gud-editor-{tag}.bat") } else { format!("gud-editor-{tag}.sh") };
    dir.join(name)
}

#[cfg(not(windows))]
fn make_executable(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn with_editor(bin: PathBuf) -> GitExecutor {
    GitExecutor::system().with_sequence_editor(SequenceEditorConfig { bin, socket_port: None })
}

// ---- tests ----

#[tokio::test]
async fn status_idle_when_no_rebase() {
    let (_tmp, repo) = diverged().await;
    let st = rebase_status(&exec(), &repo).await.unwrap();
    assert!(!st.in_progress);
    assert_eq!(st.backend, None);
    assert_eq!(st.onto, None);
    assert_eq!(st.head_name, None);
}

/// 7j: `rebase_plain` is the non-interactive twin of
/// `rebase_start` (the branch-drag menu's "Rebase X onto Y"). Same
/// contract: the branch replays onto the base with no editor in sight.
#[tokio::test]
async fn plain_rebase_replays_without_editor() {
    let (_tmp, repo) = diverged().await;
    let run = rebase_plain(&exec(), &repo, "main").await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(subjects(&repo).await, vec!["f2", "f1", "m1", "c1"]);
    assert!(!rebase_status(&exec(), &repo).await.unwrap().in_progress);
    assert_eq!(head_branch(&repo).await, "feature");
}

/// A conflict stop exits non-zero and stays in progress, exactly like the
/// interactive twin — the rebase hub (continue/abort) serves it unchanged.
#[tokio::test]
async fn plain_rebase_conflict_stop_stays_in_progress() {
    let (_tmp, repo) = conflicting().await;
    let run = rebase_plain(&exec(), &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0), "conflict stop exits non-zero");
    assert!(
        rebase_status(&exec(), &repo).await.unwrap().in_progress,
        "conflict stop stays in progress for the hub"
    );
}

#[tokio::test]
async fn editor_accept_replays_commits_onto_base() {
    let (tmp, repo) = diverged().await;
    let run = rebase_start(&with_editor(editor_exit(tmp.path(), "accept", 0)), &repo, "main").await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(subjects(&repo).await, vec!["f2", "f1", "m1", "c1"]);
    assert!(!rebase_status(&exec(), &repo).await.unwrap().in_progress);
    assert_eq!(head_branch(&repo).await, "feature");
}

/// Verified empirically: a failing editor makes git abort
/// the todo edit cleanly — no rebase state, branch untouched, exit 1.
#[tokio::test]
async fn editor_failure_aborts_cleanly() {
    let (tmp, repo) = diverged().await;
    let run = rebase_start(&with_editor(editor_exit(tmp.path(), "reject", 1)), &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0));
    let st = rebase_status(&exec(), &repo).await.unwrap();
    assert!(!st.in_progress, "editor failure must not leave rebase state");
    assert_eq!(subjects(&repo).await, vec!["f2", "f1", "c1"]);
    assert_eq!(head_branch(&repo).await, "feature");
}

/// The todo edit changes what git applies: dropping the first pick
/// removes that commit from the rebased history.
#[tokio::test]
async fn editor_can_drop_a_commit() {
    let (tmp, repo) = diverged().await;
    let run =
        rebase_start(&with_editor(editor_sed(tmp.path(), "drop-first", "1s/^pick/drop/")), &repo, "main")
            .await
            .unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(subjects(&repo).await, vec!["f2", "m1", "c1"]);
    assert!(!repo.join("f1.txt").exists(), "dropped commit's file must be gone");
}

/// fixup melds the second commit into the first (fixup, not squash,
/// because squash would open the commit-message editor — out of scope
/// for part 1).
#[tokio::test]
async fn editor_can_fixup_a_commit() {
    let (tmp, repo) = diverged().await;
    let run =
        rebase_start(&with_editor(editor_sed(tmp.path(), "fixup-second", "2s/^pick/fixup/")), &repo, "main")
            .await
            .unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(subjects(&repo).await, vec!["f1", "m1", "c1"]);
    // Both changes live on in the melded commit.
    assert!(repo.join("f1.txt").exists());
    assert!(repo.join("f2.txt").exists());
}

/// Conflict stop → resolve → continue (the todo fixups f2 into f1).
/// Empirical (git 2.56): `rebase --continue` after a conflict stop opens
/// the commit-message editor — even for a fixup todo edit. `exec()` pins
/// GIT_EDITOR=true (a no-op that keeps the pre-filled message), so the
/// test is hermetic against the machine's editor config.
#[tokio::test]
async fn conflict_stops_rebase_then_continue_completes() {
    let (tmp, repo) = conflicting().await;
    let run =
        rebase_start(&with_editor(editor_sed(tmp.path(), "fixup-second", "2s/^pick/fixup/")), &repo, "main")
            .await
            .unwrap();
    assert_ne!(run.code, Some(0), "conflict must stop the rebase");

    let st = rebase_status(&exec(), &repo).await.unwrap();
    assert!(st.in_progress);
    assert_eq!(st.backend.as_deref(), Some("merge"));
    assert_eq!(st.head_name.as_deref(), Some("refs/heads/feature"));
    assert!(st.onto.is_some());
    let a = std::fs::read_to_string(repo.join("a.txt")).unwrap();
    assert!(a.contains("<<<<<<<"), "working tree must carry conflict markers: {a}");

    // Resolve, stage, continue — the fixup melds f2 into f1. The editor
    // still opens on continue; the pinned
    // GIT_EDITOR=true is a no-op that keeps the pre-filled message.
    std::fs::write(repo.join("a.txt"), "resolved").unwrap();
    git(&repo, &["add", "-A"]).await;
    let run = rebase_continue(&exec(), &repo).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!rebase_status(&exec(), &repo).await.unwrap().in_progress);
    // f2 melded into f1: one commit carrying both changes.
    assert_eq!(subjects(&repo).await, vec!["f1", "m1", "c1"]);
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "resolved");
}

#[tokio::test]
async fn conflict_abort_restores_original_branch() {
    let (tmp, repo) = conflicting().await;
    let run = rebase_start(&with_editor(editor_exit(tmp.path(), "accept", 0)), &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0));

    let run = rebase_abort(&exec(), &repo).await.unwrap().run;
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let st = rebase_status(&exec(), &repo).await.unwrap();
    assert!(!st.in_progress);
    assert_eq!(subjects(&repo).await, vec!["f2", "f1", "c1"]);
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "feature-side");
    assert_eq!(head_branch(&repo).await, "feature");
}
