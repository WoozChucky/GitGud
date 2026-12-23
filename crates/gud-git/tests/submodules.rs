//! Submodule ops tests against real git (Phase 3 part 9).
//! Fixtures use local-path child/parent repos (no network). Because git
//! 2.56 blocks the `file` transport by default (CVE-2022-39239), the
//! executor sets GIT_ALLOW_PROTOCOL=file — hermetic tests MUST do the
//! same.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// Raw git for fixtures (asserts success, returns stdout).
async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Child repo (the submodule source) + parent with it added at
/// `libs/child` (recorded gitlink, committed). Returns (tmp, child, parent).
async fn fixture_with_submodule(tmp: &TempDir) -> (PathBuf, PathBuf) {
    let child = tmp.path().join("child");
    std::fs::create_dir_all(&child).unwrap();
    git(&child, &["init", "-q", "-b", "main"]).await;
    git(&child, &["config", "user.name", "Test Author"]).await;
    git(&child, &["config", "user.email", "author@test.invalid"]).await;
    std::fs::write(child.join("c.txt"), "child").unwrap();
    git(&child, &["add", "-A"]).await;
    git(&child, &["commit", "-q", "-m", "child1"]).await;
    git(&child, &["tag", "v1"]).await;

    let parent = tmp.path().join("parent");
    std::fs::create_dir_all(&parent).unwrap();
    git(&parent, &["init", "-q", "-b", "main"]).await;
    git(&parent, &["config", "user.name", "Test Author"]).await;
    git(&parent, &["config", "user.email", "author@test.invalid"]).await;
    std::fs::write(parent.join("p.txt"), "parent").unwrap();
    git(&parent, &["add", "-A"]).await;
    git(&parent, &["commit", "-q", "-m", "parent1"]).await;
    git(&parent, &["-c", "protocol.file.allow=always", "submodule", "add", "../child", "libs/child"]).await;
    git(&parent, &["commit", "-q", "-m", "add submodule"]).await;
    // The checkout is a clone, and does not inherit the identity.
    let checkout = parent.join("libs/child");
    git(&checkout, &["config", "user.name", "Test Author"]).await;
    git(&checkout, &["config", "user.email", "author@test.invalid"]).await;
    (child, parent)
}

/// Executor for ops: file transport allowed, pinned editors.
fn exec() -> gud_git::GitExecutor {
    gud_git::GitExecutor::system()
        .with_env("GIT_EDITOR", "true")
        .with_env("GIT_SEQUENCE_EDITOR", "true")
        .with_env("GIT_ALLOW_PROTOCOL", "file")
}

#[tokio::test]
async fn repo_without_submodules_is_empty() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    let sms = gud_git::submodules(&exec(), &repo).await.unwrap();
    assert!(sms.is_empty());
}

#[tokio::test]
async fn add_shows_in_sync_with_describe() {
    let tmp = TempDir::new().unwrap();
    let (_, parent) = fixture_with_submodule(&tmp).await;

    let sms = gud_git::submodules(&exec(), &parent).await.unwrap();
    assert_eq!(sms.len(), 1, "{:?}", sms);
    let sm = &sms[0];
    assert_eq!(sm.path, "libs/child");
    assert_eq!(sm.state, gud_git::SubmoduleState::InSync);
    assert_eq!(sm.describe.as_deref(), Some("v1"));
    assert_eq!(sm.oid.len(), 40);
    // The recorded oid is the child's commit.
    let child_oid = git(&parent.join("libs/child"), &["rev-parse", "HEAD"]).await;
    assert_eq!(sm.oid, child_oid.trim());
}

#[tokio::test]
async fn fresh_clone_is_uninitialized_then_update_init_syncs() {
    let tmp = TempDir::new().unwrap();
    let (_, _parent) = fixture_with_submodule(&tmp).await;
    // Clone as a SIBLING of parent/child: the recorded submodule URL is
    // the relative path "../child", resolved against the clone's dir.
    let clone = tmp.path().join("clone");
    git(tmp.path(), &["clone", "-q", "parent", "clone"]).await;

    let sms = gud_git::submodules(&exec(), &clone).await.unwrap();
    assert_eq!(sms.len(), 1);
    assert_eq!(sms[0].state, gud_git::SubmoduleState::Uninitialized);
    assert_eq!(sms[0].describe, None);

    gud_git::submodule_update(&exec(), &clone, None, true, false, false).await.unwrap();
    let sms = gud_git::submodules(&exec(), &clone).await.unwrap();
    assert_eq!(sms[0].state, gud_git::SubmoduleState::InSync);
    assert!(clone.join("libs/child/c.txt").exists());
}

#[tokio::test]
async fn commit_inside_submodule_shows_modified_then_update_restores() {
    let tmp = TempDir::new().unwrap();
    let (_, parent) = fixture_with_submodule(&tmp).await;
    let sm_dir = parent.join("libs/child");

    // Commit inside the submodule: checked-out oid now differs from the
    // parent's recorded gitlink → '+' / Modified.
    std::fs::write(sm_dir.join("d.txt"), "d").unwrap();
    git(&sm_dir, &["add", "-A"]).await;
    git(&sm_dir, &["commit", "-q", "-m", "child2"]).await;

    let sms = gud_git::submodules(&exec(), &parent).await.unwrap();
    assert_eq!(sms[0].state, gud_git::SubmoduleState::Modified);

    // update (recorded-commit semantics) restores in-sync.
    gud_git::submodule_update(&exec(), &parent, None, false, false, false).await.unwrap();
    let sms = gud_git::submodules(&exec(), &parent).await.unwrap();
    assert_eq!(sms[0].state, gud_git::SubmoduleState::InSync);
}

#[tokio::test]
async fn update_targets_single_path() {
    let tmp = TempDir::new().unwrap();
    let (_, parent) = fixture_with_submodule(&tmp).await;
    let sm_dir = parent.join("libs/child");
    std::fs::write(sm_dir.join("d.txt"), "d").unwrap();
    git(&sm_dir, &["add", "-A"]).await;
    git(&sm_dir, &["commit", "-q", "-m", "child2"]).await;

    // Empty path (blank string) → treated as "all".
    gud_git::submodule_update(&exec(), &parent, Some(""), false, false, false).await.unwrap();
    let sms = gud_git::submodules(&exec(), &parent).await.unwrap();
    assert_eq!(sms[0].state, gud_git::SubmoduleState::InSync);
}
