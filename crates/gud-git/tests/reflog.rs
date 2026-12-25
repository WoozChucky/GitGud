//! Reflog ops tests against real git (Phase 3 part 8).
//! Fixtures cover: HEAD entries after commit/checkout/merge (selectors,
//! subjects, newest-first order), per-branch reflogs, bad target, and
//! the empty-repo error the UI tolerates.

use std::path::PathBuf;

use tempfile::TempDir;

/// Raw git for fixtures (asserts success, returns stdout).
async fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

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

fn exec() -> gud_git::GitExecutor {
    gud_git::GitExecutor::system().with_env("GIT_EDITOR", "true").with_env("GIT_SEQUENCE_EDITOR", "true")
}

#[tokio::test]
async fn head_reflog_records_actions_newest_first() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let c1 = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();

    // A second commit + a checkout round-trip add entries.
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c2"]).await;
    let c2 = git(&repo, &["rev-parse", "HEAD"]).await.trim().to_string();
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;

    let entries = gud_git::reflog(&exec(), &repo, None).await.unwrap();
    assert!(entries.len() >= 4, "got {:?}", entries.len());

    // Newest first: the checkout back to main is HEAD@{0}.
    assert_eq!(entries[0].selector, "HEAD@{0}");
    assert!(entries[0].subject.contains("checkout"), "{}", entries[0].subject);

    // The c2 commit entry carries c2's oid and a "commit:" subject.
    let c2_entry = entries.iter().find(|e| e.subject.starts_with("commit:")).expect("commit entry present");
    assert_eq!(c2_entry.oid, c2);

    // The initial commit entry exists too.
    assert!(
        entries.iter().any(|e| e.oid == c1 && e.subject.contains("c1")),
        "initial commit entry: {:?}",
        entries
    );

    // Dates are populated.
    assert!(entries[0].date.contains('-') && entries[0].date.contains(':'));
}

/// Going to an old commit happened now, and not when that was made.
#[tokio::test]
async fn an_entry_has_the_time_of_the_move() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let at = |time: &'static str| {
        let repo = repo.clone();
        move |args: &'static [&'static str]| {
            let mut git = std::process::Command::new("git");
            git.args(args).current_dir(&repo).env("GIT_AUTHOR_DATE", time).env("GIT_COMMITTER_DATE", time);
            assert!(git.output().unwrap().status.success(), "{args:?}");
        }
    };
    at("2001-02-03T04:05:06 +0100")(&["commit", "-q", "--allow-empty", "-m", "old"]);
    at("2002-02-03T04:05:06 +0100")(&["commit", "-q", "--allow-empty", "-m", "newer"]);
    at("2003-02-03T04:05:06 +0100")(&["checkout", "-q", "--detach", "HEAD~"]);
    // It says how dates look elsewhere, and must not change this.
    at("2003-02-03T04:05:06 +0100")(&["config", "log.date", "relative"]);

    let entries = gud_git::reflog(&exec(), &repo, None).await.unwrap();
    let told: Vec<_> = entries.iter().map(|entry| (entry.selector.as_str(), entry.date.as_str())).collect();
    assert_eq!(
        told[..3],
        [
            ("HEAD@{0}", "2003-02-03 04:05:06 +0100"),
            ("HEAD@{1}", "2002-02-03 04:05:06 +0100"),
            ("HEAD@{2}", "2001-02-03 04:05:06 +0100"),
        ]
    );
    assert_eq!(entries[0].oid, entries[2].oid);
}

#[tokio::test]
async fn branch_reflog_uses_branch_selectors() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;

    let entries = gud_git::reflog(&exec(), &repo, Some("feature")).await.unwrap();
    assert!(!entries.is_empty());
    assert_eq!(entries[0].selector, "feature@{0}");
    assert!(entries[0].subject.contains("f1"), "{}", entries[0].subject);
    // HEAD reflog is separate and does not use feature@ selectors.
    let head = gud_git::reflog(&exec(), &repo, None).await.unwrap();
    assert!(head.iter().all(|e| e.selector.starts_with("HEAD@")));
}

#[tokio::test]
async fn merge_entry_appears_in_head_reflog() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    git(&repo, &["checkout", "-q", "-b", "side"]).await;
    std::fs::write(repo.join("s.txt"), "s").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "s1"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("m.txt"), "m").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    git(&repo, &["merge", "-q", "--no-ff", "-m", "merge side", "side"]).await;

    let entries = gud_git::reflog(&exec(), &repo, None).await.unwrap();
    assert!(entries[0].subject.contains("merge"), "newest entry is the merge: {}", entries[0].subject);
}

#[tokio::test]
async fn bad_target_errors() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let err = gud_git::reflog(&exec(), &repo, Some("nosuchref")).await.unwrap_err();
    assert!(err.to_string().contains("bad revision"), "{err}");
}

#[tokio::test]
async fn empty_repo_errors() {
    // The UI treats this as "no reflog yet".
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    let err = gud_git::reflog(&exec(), &repo, None).await.unwrap_err();
    assert!(err.to_string().contains("bad revision"), "{err}");
}

/// Git does not know what is meant otherwise.
#[tokio::test]
async fn a_file_may_have_the_name_of_the_branch() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    git(&repo, &["branch", "same"]).await;
    std::fs::write(repo.join("same"), "x").unwrap();
    let entries = gud_git::reflog(&exec(), &repo, Some("same")).await.unwrap();
    assert_eq!(entries[0].selector, "same@{0}");
}
