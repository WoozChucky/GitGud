//! Cherry-pick + stash tests against real git (Phase 3 part 4).
//! Fixtures cover: clean pick, conflict stop → resolve → continue (no
//! editor), abort, stash push/list/apply/pop/drop, untracked, and the
//! conflicted-pop-keeps-entry flow.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// Raw git for fixtures + assertions (asserts success, returns stdout).
async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Init + config a fresh repo. Editors are pinned in the executor (below);
/// fixture commits all use `-m`.
async fn init_repo(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;
    repo
}

/// Executor with editors pinned to no-ops. Cherry-pick/stash don't launch
/// an editor (probe-verified), but pinning keeps the tests hermetic against
/// the dev-shell GIT_EDITOR pollution and would unhang if git ever did.
fn exec() -> gud_git::GitExecutor {
    gud_git::GitExecutor::system().with_env("GIT_EDITOR", "true").with_env("GIT_SEQUENCE_EDITOR", "true")
}

/// Two-branch divergence for cherry-pick conflicts: main has m1
/// (a.txt=main-side), feature has f1 (a.txt=feature-side), both off c1.
/// Cherry-picking f1 onto main conflicts. Returns (repo, f1 oid).
async fn cherry_conflict() -> (TempDir, PathBuf, String) {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;

    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("a.txt"), "feature-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    let f1 = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("a.txt"), "main-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    (tmp, repo, f1)
}

async fn unmerged_count(exec: &gud_git::GitExecutor, repo: &Path) -> usize {
    // ConflictFile list length == number of unmerged paths.
    gud_git::conflict_files(exec, repo).await.unwrap().len()
}

// ---- cherry-pick ----

#[tokio::test]
async fn clean_cherry_pick_lands() {
    // Pick a commit that does NOT conflict (touch a distinct file).
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("only-feature.txt"), "f").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    let f1 = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    git(&repo, &["checkout", "-q", "main"]).await;

    let e = exec();
    let run = gud_git::cherry_pick(&e, &repo, &[&f1]).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);

    // New commit on main carries the same subject; f1's file arrived.
    let log = git(&repo, &["log", "--pretty=format:%s"]).await;
    assert!(log.contains("f1"), "picked commit present: {log}");
    assert!(repo.join("only-feature.txt").exists());
    // The original feature branch is untouched.
    let feat_log = git(&repo, &["log", "feature", "--pretty=format:%s"]).await;
    assert_eq!(feat_log.matches("f1").count(), 1);
    assert!(!gud_git::cherry_pick_status(&e, &repo).await.unwrap().in_progress);
}

#[tokio::test]
async fn cherry_pick_conflict_reports_status_and_unmerged() {
    let (_tmp, repo, f1) = cherry_conflict().await;
    let e = exec();
    let run = gud_git::cherry_pick(&e, &repo, &[&f1]).await.unwrap();
    assert_ne!(run.code, Some(0), "conflict must stop the pick");

    let st = gud_git::cherry_pick_status(&e, &repo).await.unwrap();
    assert!(st.in_progress);
    assert_eq!(st.picked_oid.as_deref(), Some(f1.as_str()));
    // The part 3 resolver sees the conflict (operation-agnostic).
    let files = gud_git::conflict_files(&e, &repo).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].xy, "UU");
}

#[tokio::test]
async fn cherry_pick_resolve_then_continue_needs_no_editor() {
    let (_tmp, repo, f1) = cherry_conflict().await;
    let e = exec();
    let run = gud_git::cherry_pick(&e, &repo, &[&f1]).await.unwrap();
    assert_ne!(run.code, Some(0));

    // Resolve to the picked side, then continue. GIT_EDITOR is pinned but
    // must never be consulted (probe: cherry-pick --continue is silent).
    let run = gud_git::resolve_conflict(&e, &repo, "a.txt", gud_git::ResolveStrategy::Theirs).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(unmerged_count(&e, &repo).await, 0);

    let run = gud_git::cherry_pick_continue(&e, &repo).await.unwrap();
    assert_eq!(run.code, Some(0), "continue must succeed: {}", run.stderr);
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "feature-side");
    assert!(!gud_git::cherry_pick_status(&e, &repo).await.unwrap().in_progress);
    let log = git(&repo, &["log", "--pretty=format:%s"]).await;
    assert!(log.contains("f1"), "history carries the pick: {log}");
}

#[tokio::test]
async fn cherry_pick_abort_restores_pre_pick_state() {
    let (_tmp, repo, f1) = cherry_conflict().await;
    let e = exec();
    let head_before = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    let run = gud_git::cherry_pick(&e, &repo, &[&f1]).await.unwrap();
    assert_ne!(run.code, Some(0));

    let run = gud_git::cherry_pick_abort(&e, &repo).await.unwrap().run;
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let head_after = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    assert_eq!(head_before, head_after, "abort restores HEAD");
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "main-side");
    assert!(!gud_git::cherry_pick_status(&e, &repo).await.unwrap().in_progress);
    assert_eq!(unmerged_count(&e, &repo).await, 0);
}

// ---- stash ----

#[tokio::test]
async fn stash_push_list_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;

    std::fs::write(repo.join("a.txt"), "stash-work").unwrap();
    let e = exec();
    let run = gud_git::stash_push(&e, &repo, Some("my stash msg"), false).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    // Worktree reverted to the committed state.
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "base");

    let list = gud_git::stash_list(&e, &repo).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].index, "stash@{0}");
    assert!(list[0].subject.contains("my stash msg"), "subject: {}", list[0].subject);
    assert_eq!(list[0].oid.len(), 40, "full stash oid: {}", list[0].oid);
}

#[tokio::test]
async fn stash_push_includes_untracked_and_pop_restores() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;

    std::fs::write(repo.join("a.txt"), "stash-work").unwrap();
    std::fs::write(repo.join("new.txt"), "untracked").unwrap();
    let e = exec();
    let run = gud_git::stash_push(&e, &repo, Some("with untracked"), true).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!repo.join("new.txt").exists(), "-u stashed the untracked file");

    let run = gud_git::stash_pop(&e, &repo, "stash@{0}").await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "stash-work");
    assert_eq!(std::fs::read_to_string(repo.join("new.txt")).unwrap(), "untracked");
    assert!(gud_git::stash_list(&e, &repo).await.unwrap().is_empty(), "pop consumed it");
}

#[tokio::test]
async fn stash_apply_keeps_pop_consumes() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    std::fs::write(repo.join("a.txt"), "stash-work").unwrap();

    let e = exec();
    gud_git::stash_push(&e, &repo, Some("s"), false).await.unwrap();

    // apply restores the change but keeps the entry.
    let run = gud_git::stash_apply(&e, &repo, "stash@{0}").await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "stash-work");
    assert_eq!(gud_git::stash_list(&e, &repo).await.unwrap().len(), 1, "apply keeps entry");

    // Reset the worktree, then pop consumes it.
    git(&repo, &["checkout", "--", "a.txt"]).await;
    let run = gud_git::stash_pop(&e, &repo, "stash@{0}").await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(gud_git::stash_list(&e, &repo).await.unwrap().is_empty(), "pop consumes entry");
}

#[tokio::test]
async fn stash_push_with_nothing_to_save_is_not_an_error() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;

    let e = exec();
    let run = gud_git::stash_push(&e, &repo, None, false).await.unwrap();
    assert_eq!(run.code, Some(0), "clean tree exits 0: {}", run.stderr);
    assert!(gud_git::stash_list(&e, &repo).await.unwrap().is_empty(), "nothing stashed");
}

#[tokio::test]
async fn stash_pop_conflict_keeps_entry_then_resolver_and_drop() {
    // Stash from c1, then move main ahead so pop 3-way-merges and conflicts.
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;

    std::fs::write(repo.join("a.txt"), "stash-side").unwrap();
    let e = exec();
    gud_git::stash_push(&e, &repo, Some("s"), false).await.unwrap();

    std::fs::write(repo.join("a.txt"), "main-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c2"]).await;

    // pop conflicts: unmerged entry appears, stash entry is KEPT.
    let run = gud_git::stash_pop(&e, &repo, "stash@{0}").await.unwrap();
    assert_ne!(run.code, Some(0), "conflicting pop exits non-zero");
    assert_eq!(unmerged_count(&e, &repo).await, 1);
    assert_eq!(gud_git::stash_list(&e, &repo).await.unwrap().len(), 1, "entry kept after conflict");

    // The part 3 resolver clears the conflict (operation-agnostic).
    let run = gud_git::resolve_conflict(&e, &repo, "a.txt", gud_git::ResolveStrategy::Theirs).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(unmerged_count(&e, &repo).await, 0);

    // Explicit drop is the escape hatch (pop never auto-dropped here).
    let run = gud_git::stash_drop(&e, &repo, "stash@{0}").await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(gud_git::stash_list(&e, &repo).await.unwrap().is_empty());
}
