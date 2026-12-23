//! Tag ops tests against real git (Phase 3 part 7).
//! Fixtures cover: empty list, lightweight vs annotated parsing,
//! explicit target, force re-tag, delete (incl. nonexistent), ordering,
//! and `push --tags` against a bare remote.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// Raw git for fixtures + assertions (asserts success, returns stdout).
async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Init + config a fresh repo with one commit ("c1").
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
    repo
}

/// Editors pinned hermetically (dev-shell GIT_EDITOR pollution).
fn exec() -> gud_git::GitExecutor {
    gud_git::GitExecutor::system().with_env("GIT_EDITOR", "true").with_env("GIT_SEQUENCE_EDITOR", "true")
}

// ---- list ----

#[tokio::test]
async fn fresh_repo_has_no_tags() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let ts = gud_git::tags(&exec(), &repo).await.unwrap();
    assert!(ts.is_empty());
}

#[tokio::test]
async fn lightweight_tag_resolves_to_commit() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let head = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();

    gud_git::create_tag(&exec(), &repo, "v1", None, None, false).await.unwrap();
    let ts = gud_git::tags(&exec(), &repo).await.unwrap();
    assert_eq!(ts.len(), 1);
    assert_eq!(ts[0].name, "v1");
    assert!(!ts[0].annotated, "lightweight tag");
    assert_eq!(ts[0].oid, head, "oid is the commit");
    assert_eq!(ts[0].subject, "c1", "subject is the commit's subject");
    assert!(ts[0].date.contains('-'), "date verbatim: {}", ts[0].date);
}

#[tokio::test]
async fn annotated_tag_carries_message() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;

    gud_git::create_tag(&exec(), &repo, "rel", None, Some("release notes"), false).await.unwrap();
    let ts = gud_git::tags(&exec(), &repo).await.unwrap();
    assert_eq!(ts.len(), 1);
    assert!(ts[0].annotated, "annotated tag");
    assert_eq!(ts[0].subject, "release notes");
    // The oid is the TAG object, not the commit.
    let commit = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    assert_ne!(ts[0].oid, commit, "oid is the tag object");
    // And the tag object really points at the commit.
    let peeled = git(&repo, &["rev-list", "-n", "1", ts[0].oid.as_str()]).await;
    assert_eq!(peeled.trim(), commit);
}

#[tokio::test]
async fn tag_from_explicit_target() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    git(&repo, &["checkout", "-q", "-b", "side"]).await;
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "b1"]).await;
    let side_head = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();

    gud_git::create_tag(&exec(), &repo, "vside", Some(&side_head), None, false).await.unwrap();
    let ts = gud_git::tags(&exec(), &repo).await.unwrap();
    assert_eq!(ts[0].oid, side_head);
    assert_eq!(ts[0].subject, "b1");
}

#[tokio::test]
async fn tags_are_sorted_by_name() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    for name in ["v2", "v10", "v1"] {
        gud_git::create_tag(&exec(), &repo, name, None, None, false).await.unwrap();
    }
    let ts = gud_git::tags(&exec(), &repo).await.unwrap();
    let names: Vec<&str> = ts.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, vec!["v1", "v10", "v2"], "for-each-ref refname order");
}

// ---- force / errors ----

#[tokio::test]
async fn retag_without_force_errors_with_force_ok() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;

    gud_git::create_tag(&exec(), &repo, "v1", None, None, false).await.unwrap();
    let err = gud_git::create_tag(&exec(), &repo, "v1", None, None, false).await.unwrap_err();
    assert!(err.to_string().contains("already exists"), "{err}");

    gud_git::create_tag(&exec(), &repo, "v1", None, None, true).await.unwrap();
}

// ---- delete ----

#[tokio::test]
async fn delete_removes_local_tag() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    gud_git::create_tag(&exec(), &repo, "v1", None, None, false).await.unwrap();

    gud_git::delete_tag(&exec(), &repo, "v1").await.unwrap();
    let ts = gud_git::tags(&exec(), &repo).await.unwrap();
    assert!(ts.is_empty());
}

#[tokio::test]
async fn delete_nonexistent_errors() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let err = gud_git::delete_tag(&exec(), &repo, "nosuch").await.unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("not found"), "{msg}");
}

// ---- push ----

#[tokio::test]
async fn push_tags_sends_all_to_remote() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let remote = tmp.path().join("remote.git");
    git(tmp.path(), &["init", "-q", "--bare", "-b", "main", remote.to_str().unwrap()]).await;
    git(&repo, &["remote", "add", "origin", remote.to_str().unwrap()]).await;

    gud_git::create_tag(&exec(), &repo, "v1", None, None, false).await.unwrap();
    gud_git::create_tag(&exec(), &repo, "rel", None, Some("notes"), false).await.unwrap();

    gud_git::push_tags(&exec(), &repo, "origin").await.unwrap();

    let remote_tags = git(&remote, &["tag", "-l"]).await;
    let names: Vec<&str> = remote_tags.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    assert_eq!(names, vec!["rel", "v1"], "both tags on the remote");
}
