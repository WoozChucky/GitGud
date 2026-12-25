//! A merge that stops, from the conflict to its end, as an interface does it.

mod common;

use common::{core, git, init_repo, text};
use gud_git::ops::{MergeText, StoppedKind};
use tempfile::TempDir;

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_merge_is_solved_or_ended() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp);
    let (core, _) = core();
    let path = text(&repo);
    let write = |file: &str, words: &str| std::fs::write(repo.join(file), words).unwrap();
    git(&repo, &["checkout", "-q", "-b", "side"]);
    write("src/a.txt", "theirs\n");
    write("clean.txt", "theirs\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "side"]);
    git(&repo, &["checkout", "-q", "main"]);
    write("src/a.txt", "ours\n");
    git(&repo, &["commit", "-q", "-a", "-m", "main"]);

    assert_eq!(core.repo_stopped(path.clone()).await.unwrap(), None);
    core.repo_merge(path.clone(), "side".into(), None).await.unwrap();
    let stopped = core.repo_stopped(path.clone()).await.unwrap().unwrap();
    assert_eq!((stopped.kind, stopped.message.as_str()), (StoppedKind::Merge, "Merge branch 'side'"));

    // It does not end while more would be lost than somebody agreed to.
    write("clean.txt", "changed further\n");
    git(&repo, &["add", "clean.txt"]);
    let lost = core.repo_stopped_loses(path.clone(), StoppedKind::Merge).await.unwrap();
    assert_eq!(lost, ["clean.txt"]);
    let error = core.repo_stopped_abort(path.clone(), StoppedKind::Merge, vec![]).await.err().unwrap();
    assert!(error.contains("clean.txt"), "{error}");
    core.repo_stopped_abort(path.clone(), StoppedKind::Merge, lost).await.unwrap();
    assert_eq!(core.repo_stopped(path.clone()).await.unwrap(), None);
    assert!(core.repo_stopped_skip(path.clone(), StoppedKind::Merge, vec![]).await.is_err());

    core.repo_merge(path.clone(), "side".into(), None).await.unwrap();
    let opened = core.repo_to_merge(path.clone(), "src/a.txt".into(), false).await.unwrap();
    let MergeText::Text(opened) = opened else { panic!("{opened:?}") };
    assert_eq!(opened.theirs.branch.as_deref(), Some("side"));
    let solved = Some("both\n".to_string());
    core.repo_resolve_conflict(path.clone(), "src/a.txt".into(), "manual".into(), solved).await.unwrap();
    let ended = core.repo_stopped_continue(path.clone(), StoppedKind::Merge).await.unwrap();
    assert_eq!(ended.code, Some(0), "{}", ended.stderr);
    assert_eq!(core.repo_stopped(path).await.unwrap(), None);
}
