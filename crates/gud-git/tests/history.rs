//! History-rewrite ops behind the commit context menu:
//! reset modes, revert (incl. merge mainline), and the bad-mode guard.
//! Fixtures run against real git, same pattern as cherry_stash.rs.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// Raw git for fixtures + assertions (asserts success, returns stdout).
async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Init + config a fresh repo; fixture commits all use `-m`.
async fn init_repo(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;
    repo
}

fn exec() -> gud_git::GitExecutor {
    gud_git::GitExecutor::system().with_env("GIT_EDITOR", "true").with_env("GIT_SEQUENCE_EDITOR", "true")
}

/// Three commits on main, each touching a.txt (1, 2, 3). Returns
/// (repo, oid_of_first_commit).
async fn three_commits() -> (TempDir, PathBuf, String) {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    for n in 1..=3 {
        std::fs::write(repo.join("a.txt"), n.to_string()).unwrap();
        git(&repo, &["add", "-A"]).await;
        git(&repo, &["commit", "-q", "-m", &format!("c{n}")]).await;
    }
    let first = git(&repo, &["rev-parse", "HEAD~2"]).await.trim().to_string();
    (tmp, repo, first)
}

// ---- reset ----

#[tokio::test]
async fn reset_soft_keeps_changes_staged() {
    let (_tmp, repo, first) = three_commits().await;
    let e = exec();
    gud_git::reset_to(&e, &repo, &first, "soft").await.unwrap();
    // HEAD moved back two commits; the two discarded commits' content
    // stays in the index (soft reset keeps staged + working changes).
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]).await.trim(), first);
    let staged = git(&repo, &["diff", "--cached", "--name-only"]).await;
    assert!(staged.contains("a.txt"), "soft reset must keep changes staged: {staged}");
    let body = std::fs::read_to_string(repo.join("a.txt")).unwrap();
    assert_eq!(body, "3", "working tree must be untouched by soft reset");
}

#[tokio::test]
async fn reset_mixed_unstages() {
    let (_tmp, repo, first) = three_commits().await;
    let e = exec();
    gud_git::reset_to(&e, &repo, &first, "mixed").await.unwrap();
    let staged = git(&repo, &["diff", "--cached", "--name-only"]).await;
    assert!(staged.trim().is_empty(), "mixed reset must unstage: {staged}");
    let body = std::fs::read_to_string(repo.join("a.txt")).unwrap();
    assert_eq!(body, "3", "mixed reset keeps working-directory changes");
}

#[tokio::test]
async fn reset_hard_discards() {
    let (_tmp, repo, first) = three_commits().await;
    let e = exec();
    gud_git::reset_to(&e, &repo, &first, "hard").await.unwrap();
    let body = std::fs::read_to_string(repo.join("a.txt")).unwrap();
    assert_eq!(body, "1", "hard reset discards working-directory changes");
    let staged = git(&repo, &["diff", "--cached", "--name-only"]).await;
    assert!(staged.trim().is_empty());
}

#[tokio::test]
async fn reset_rejects_unknown_mode() {
    let (_tmp, repo, first) = three_commits().await;
    let e = exec();
    let err = gud_git::reset_to(&e, &repo, &first, "semi-hard").await.unwrap_err();
    assert!(matches!(err, gud_git::GitError::InvalidArg(_)), "expected InvalidArg, got {err:?}");
}

const UNKNOWN: &str = "0123456789012345678901234567890123456789";

#[tokio::test]
async fn a_failed_reset_is_an_error() {
    let (_tmp, repo, _) = three_commits().await;
    let before = git(&repo, &["rev-parse", "HEAD"]).await;
    let result = gud_git::reset_to(&exec(), &repo, UNKNOWN, "soft").await;
    assert!(matches!(result, Err(gud_git::GitError::Failed { .. })), "{result:?}");
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]).await, before);
}

#[tokio::test]
async fn reading_an_unknown_commit_is_an_error() {
    let (_tmp, repo, _) = three_commits().await;
    let e = exec();
    let files = gud_git::commit_file_list(&e, &repo, UNKNOWN).await;
    assert!(matches!(files, Err(gud_git::GitError::Failed { .. })), "{files:?}");
    let message = gud_git::commit_message(&e, &repo, UNKNOWN).await;
    assert!(matches!(message, Err(gud_git::GitError::Failed { .. })), "{message:?}");
    let statuses = gud_git::commit_file_statuses(&e, &repo, UNKNOWN).await;
    assert!(matches!(statuses, Err(gud_git::GitError::Failed { .. })), "{statuses:?}");
}

// ---- editing a message ----

/// The options of "Edit commit message" on the commit `head`.
fn message_of(head: &str) -> gud_git::CommitOptions {
    let expected_head = Some(head.trim().to_string());
    gud_git::CommitOptions { amend: true, message_only: true, expected_head, ..Default::default() }
}

#[tokio::test]
async fn editing_a_message_leaves_staged_files_staged() {
    let (_tmp, repo, _) = three_commits().await;
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&repo, &["add", "b.txt"]).await;
    let head = git(&repo, &["rev-parse", "HEAD"]).await;
    gud_git::commit(&exec(), &repo, "new message", &message_of(&head)).await.unwrap();
    assert_eq!(git(&repo, &["show", "--name-only", "--format=%s", "HEAD"]).await, "new message\n\na.txt\n");
    assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]).await, "b.txt\n");

    // The composer's amend still takes what is staged.
    let amend = gud_git::CommitOptions { amend: true, ..Default::default() };
    gud_git::commit(&exec(), &repo, "with b", &amend).await.unwrap();
    assert_eq!(git(&repo, &["show", "--name-only", "--format=%s", "HEAD"]).await, "with b\n\na.txt\nb.txt\n");
}

#[tokio::test]
async fn the_message_of_an_empty_commit_can_be_edited() {
    let (_tmp, repo, _) = three_commits().await;
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "run the checks"]).await;
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&repo, &["add", "b.txt"]).await;
    let head = git(&repo, &["rev-parse", "HEAD"]).await;
    gud_git::commit(&exec(), &repo, "new message", &message_of(&head)).await.unwrap();
    assert_eq!(git(&repo, &["show", "--name-only", "--format=%s", "HEAD"]).await, "new message\n");
    assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]).await, "b.txt\n");
}

#[tokio::test]
async fn editing_the_message_of_an_older_head_is_refused() {
    let (_tmp, repo, _) = three_commits().await;
    let (head, older) = (git(&repo, &["rev-parse", "HEAD"]).await, git(&repo, &["rev-parse", "HEAD^"]).await);
    let result = gud_git::commit(&exec(), &repo, "new message", &message_of(&older)).await;
    assert!(matches!(result, Err(gud_git::GitError::InvalidArg(_))), "{result:?}");
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]).await, head, "nothing was committed");
}

// ---- merge ----

#[tokio::test]
async fn merge_branch_into_current() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "side"]).await;
    std::fs::write(repo.join("b.txt"), "side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "s1"]).await;
    let side = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    git(&repo, &["checkout", "-q", "main"]).await;
    // Diverge main so the merge is a real merge commit, not a fast-forward.
    std::fs::write(repo.join("a.txt"), "main-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c2"]).await;

    let e = exec();
    let out = gud_git::merge_commit(&e, &repo, &side, false).await.unwrap();
    assert_eq!(out.code, Some(0), "merge stderr: {}", out.stderr);
    assert!(repo.join("b.txt").exists(), "merged content must land");
    assert!(repo.join("a.txt").exists());
    // HEAD is the merge commit: second parent is the merged side tip.
    let p2 = git(&repo, &["rev-parse", "HEAD^2"]).await.trim().to_string();
    assert_eq!(p2, side);
}

/// 7j: `ff_only` merges fast-forward-only (the branch-drag
/// menu's "Fast-forward X to Y"). Fast-forwardable history moves the
/// branch; divergence refuses with git's own message and leaves HEAD
/// untouched (no merge commit, no content change).
#[tokio::test]
async fn merge_ff_only_accepts_then_refuses_divergence() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    let c1 = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    git(&repo, &["checkout", "-q", "-b", "side"]).await;
    std::fs::write(repo.join("b.txt"), "side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "s1"]).await;
    let side = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    git(&repo, &["checkout", "-q", "main"]).await;

    let e = exec();
    // main strictly behind side: ff-only moves main to side.
    let out = gud_git::merge_commit(&e, &repo, &side, true).await.unwrap();
    assert_eq!(out.code, Some(0), "ff merge stderr: {}", out.stderr);
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]).await.trim(), side, "main must have moved");
    assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]).await.trim(), "2", "no merge commit");

    // Diverge main, then refuse: `other` branches off c1 with its own
    // commit — neither ancestor nor descendant of main — so ff-only must
    // reject it and leave HEAD and history as they were.
    std::fs::write(repo.join("c.txt"), "main-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c2"]).await;
    git(&repo, &["checkout", "-q", "-b", "other", &c1]).await;
    std::fs::write(repo.join("o.txt"), "other").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "o1"]).await;
    let other = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    git(&repo, &["checkout", "-q", "main"]).await;
    let main_before = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    let out = gud_git::merge_commit(&e, &repo, &other, true).await.unwrap();
    assert_ne!(out.code, Some(0), "diverged merge must not fast-forward");
    assert!(out.stderr.contains("fast-forward"), "git's own refusal: {}", out.stderr);
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]).await.trim(), main_before, "HEAD untouched");
    assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]).await.trim(), "3", "no merge commit");
}

// ---- revert ----

#[tokio::test]
async fn revert_creates_reversing_commit() {
    let (_tmp, repo, _) = three_commits().await;
    let e = exec();
    let last = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    let out = gud_git::revert_commit(&e, &repo, &last, None).await.unwrap();
    assert_eq!(out.code, Some(0), "revert stderr: {}", out.stderr);
    let body = std::fs::read_to_string(repo.join("a.txt")).unwrap();
    assert_eq!(body, "2", "revert must undo the last change");
    let msg = git(&repo, &["log", "-1", "--format=%s"]).await;
    assert!(msg.starts_with("Revert"), "default revert message expected: {msg}");
    // --no-edit means no editor ran: exactly one new commit on top.
    assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]).await.trim(), "4");
}

#[tokio::test]
async fn revert_merge_needs_mainline() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "side"]).await;
    std::fs::write(repo.join("b.txt"), "side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "s1"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("a.txt"), "main-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    git(&repo, &["merge", "-q", "--no-ff", "-m", "merge side", "side"]).await;
    let merge = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();

    let e = exec();
    // No mainline: git refuses merge commits. Like the cherry-pick conflict
    // stop, a non-zero exit is an Ok(GitRun) the caller inspects — git's
    // message surfaces verbatim in stderr.
    let out = gud_git::revert_commit(&e, &repo, &merge, None).await.unwrap();
    assert_ne!(out.code, Some(0), "merge revert without -m must fail");
    assert!(out.stderr.contains("no -m option"), "stderr: {}", out.stderr);
    // Mainline 1: reverts against the first-parent side.
    let out = gud_git::revert_commit(&e, &repo, &merge, Some(1)).await.unwrap();
    assert_eq!(out.code, Some(0), "revert stderr: {}", out.stderr);
    let body = std::fs::read_to_string(repo.join("a.txt")).unwrap();
    assert_eq!(body, "main-side", "-m 1 keeps the mainline's content");
    assert!(!repo.join("b.txt").exists(), "side content must be reverted away");
}
