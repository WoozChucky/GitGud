//! Worktree ops tests against real git (Phase 3 part 6).
//! Fixtures cover: porcelain list, add (new branch / detached /
//! start-point), branch-in-use refusal, remove (clean / dirty / force /
//! main-refused / branch survival), and prunable + prune.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// Raw git for fixtures + assertions (asserts success, returns stdout).
async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Repo lives in a `repo/` subdir of the TempDir so worktree siblings
/// (`tmp/wt-*`) stay inside the per-test dir — self-cleaning and
/// collision-free across tests.
async fn init_repo(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;
    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    // Git reports long names; the temp folder may be given by its short one.
    let long = repo.canonicalize().unwrap();
    PathBuf::from(long.to_string_lossy().trim_start_matches(r"\\?\"))
}

/// Editors pinned hermetically (worktree ops don't launch one, but the
/// dev-shell GIT_EDITOR pollution would unhang if git ever did).
fn exec() -> gud_git::GitExecutor {
    gud_git::GitExecutor::system().with_env("GIT_EDITOR", "true").with_env("GIT_SEQUENCE_EDITOR", "true")
}

/// Worktree dir as git reports it in porcelain output: forward slashes.
/// (Windows backslash paths never compare equal to git's normalization —
/// the same gotcha applies to the frontend's "this window" badge.)
fn wt_path(repo: &Path, name: &str) -> String {
    repo.parent().unwrap().join(name).to_string_lossy().replace('\\', "/")
}

// ---- list ----

#[tokio::test]
async fn fresh_repo_lists_one_main_worktree() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let head = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();

    let wts = gud_git::worktree_list(&exec(), &repo).await.unwrap();
    assert_eq!(wts.len(), 1);
    assert!(wts[0].is_main);
    assert_eq!(wts[0].branch.as_deref(), Some("main"));
    assert_eq!(wts[0].head_oid, head);
    assert!(wts[0].prunable.is_none());
}

// ---- add ----

#[tokio::test]
async fn add_new_branch_appears_in_list() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let head = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    let dir = wt_path(&repo, "wt-feat");

    gud_git::worktree_add(&exec(), &repo, &dir, Some("feat"), None, false).await.unwrap();
    let wts = gud_git::worktree_list(&exec(), &repo).await.unwrap();
    assert_eq!(wts.len(), 2);
    let wt = wts.iter().find(|w| w.path == dir).expect("new worktree listed");
    assert!(!wt.is_main);
    assert_eq!(wt.branch.as_deref(), Some("feat"));
    assert_eq!(wt.head_oid, head);
    // The branch really exists in the repo.
    let branches = git(&repo, &["branch", "--list", "feat"]).await;
    assert!(branches.contains("feat"), "{branches}");
    // The checkout is real: a.txt exists in the worktree.
    assert!(Path::new(&dir).join("a.txt").exists());
}

#[tokio::test]
async fn add_detached_has_no_branch() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let dir = wt_path(&repo, "wt-det");

    gud_git::worktree_add(&exec(), &repo, &dir, None, None, true).await.unwrap();
    let wts = gud_git::worktree_list(&exec(), &repo).await.unwrap();
    let wt = wts.iter().find(|w| w.path == dir).unwrap();
    assert_eq!(wt.branch, None);
}

#[tokio::test]
async fn add_from_explicit_start_point() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    // A second commit on a side branch to start from.
    git(&repo, &["checkout", "-q", "-b", "side"]).await;
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "b1"]).await;
    let side_head = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    git(&repo, &["checkout", "-q", "main"]).await;

    let dir = wt_path(&repo, "wt-from-side");
    gud_git::worktree_add(&exec(), &repo, &dir, Some("from-side"), Some(&side_head), false).await.unwrap();
    let wts = gud_git::worktree_list(&exec(), &repo).await.unwrap();
    let wt = wts.iter().find(|w| w.path == dir).unwrap();
    assert_eq!(wt.head_oid, side_head);
    assert_eq!(wt.branch.as_deref(), Some("from-side"));
}

#[tokio::test]
async fn branch_in_use_is_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let d1 = wt_path(&repo, "wt-a");
    let d2 = wt_path(&repo, "wt-b");

    // `shared` must EXIST and be checked out in wt-a for the "already
    // used by worktree" refusal (a fresh `-b shared` twice fails earlier
    // with "a branch named 'shared' already exists").
    git(&repo, &["branch", "shared"]).await;
    gud_git::worktree_add(&exec(), &repo, &d1, None, Some("shared"), false).await.unwrap();
    let err = gud_git::worktree_add(&exec(), &repo, &d2, None, Some("shared"), false).await.unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("already used by worktree"), "{msg}");
}

// ---- remove ----

#[tokio::test]
async fn remove_clean_keeps_the_branch() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let dir = wt_path(&repo, "wt-rm");

    gud_git::worktree_add(&exec(), &repo, &dir, Some("keepme"), None, false).await.unwrap();
    gud_git::worktree_remove(&exec(), &repo, &dir, false).await.unwrap();
    assert!(!Path::new(&dir).exists(), "worktree dir removed");
    let wts = gud_git::worktree_list(&exec(), &repo).await.unwrap();
    assert_eq!(wts.len(), 1);
    // The branch survives.
    let branches = git(&repo, &["branch", "--list", "keepme"]).await;
    assert!(branches.contains("keepme"), "{branches}");
}

#[tokio::test]
async fn remove_dirty_needs_force() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let dir = wt_path(&repo, "wt-dirty");

    gud_git::worktree_add(&exec(), &repo, &dir, Some("dirtyb"), None, false).await.unwrap();
    std::fs::write(Path::new(&dir).join("junk.txt"), "x").unwrap();

    let err = gud_git::worktree_remove(&exec(), &repo, &dir, false).await.unwrap_err();
    assert!(err.to_string().contains("--force"), "{err}");
    assert!(Path::new(&dir).exists(), "still there after refused remove");

    gud_git::worktree_remove(&exec(), &repo, &dir, true).await.unwrap();
    assert!(!Path::new(&dir).exists());
}

#[tokio::test]
async fn remove_main_is_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let err = gud_git::worktree_remove(&exec(), &repo, &repo.to_string_lossy(), false).await.unwrap_err();
    assert!(err.to_string().contains("main working tree"), "{err}");
}

// ---- prune ----

#[tokio::test]
async fn hand_deleted_worktree_shows_prunable_then_prunes() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let dir = wt_path(&repo, "wt-stale");

    gud_git::worktree_add(&exec(), &repo, &dir, Some("staleb"), None, false).await.unwrap();
    std::fs::remove_dir_all(&dir).unwrap(); // the user rm -rf'd it

    let wts = gud_git::worktree_list(&exec(), &repo).await.unwrap();
    let wt = wts.iter().find(|w| w.path == dir).expect("still listed");
    assert!(wt.prunable.is_some(), "prunable reason set");

    gud_git::worktree_prune(&exec(), &repo).await.unwrap();
    let wts = gud_git::worktree_list(&exec(), &repo).await.unwrap();
    assert_eq!(wts.len(), 1);
    assert!(wts[0].is_main);
}
