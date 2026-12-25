//! A merge that stops, from the conflict to its end, as an interface does it.

mod common;

use common::{core, git, init_repo, text};
use gud_git::ops::{How, MergeText, StoppedKind};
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
    let kind = StoppedKind::Merge;
    let losses = core.repo_stopped_loses(path.clone(), kind, How::Abort).await.unwrap();
    assert_eq!(losses.files.iter().map(|file| &*file.path).collect::<Vec<_>>(), ["clean.txt"]);
    let error = core.repo_stopped_abort(path.clone(), kind, None).await.err().unwrap();
    assert!(error.contains("clean.txt"), "{error}");
    let ended = core.repo_stopped_abort(path.clone(), kind, Some(losses.seen)).await.unwrap();
    assert_eq!(core.repo_stopped(path.clone()).await.unwrap(), None);
    assert!(core.repo_stopped_skip(path.clone(), kind, None).await.is_err());

    // It was agreed to, and there is a way back all the same.
    let kept = core.repo_kept(path.clone()).await.unwrap();
    assert_eq!(ended.kept.as_ref(), Some(&kept[0].id));
    // Each time into a folder of its own, so nothing is ever written over.
    let into = tmp.path().join("back");
    std::fs::create_dir(&into).unwrap();
    let name = format!("{}-kept-{}", repo.file_name().unwrap().to_string_lossy(), kept[0].id);
    for name in [name.clone(), format!("{name}-2")] {
        let back = core.repo_kept_bring_back(path.clone(), kept[0].id.clone(), text(&into)).await.unwrap();
        assert_eq!(back.folder, text(&into.join(name)));
        let staged = std::path::Path::new(&back.folder).join("index/clean.txt");
        assert_eq!(std::fs::read_to_string(staged).unwrap().trim_end(), "changed further");
    }
    let noted = gud_app::problems::recent_problems();
    let commands = gud_git::ops::kept::way_back(&kept[0].id);
    assert!(commands.lines().all(|command| noted.contains(command)) && !noted.contains(&path), "{noted}");
    core.repo_kept_delete(path.clone(), kept[0].id.clone()).await.unwrap();
    assert_eq!(core.repo_kept(path.clone()).await.unwrap(), []);

    core.repo_merge(path.clone(), "side".into(), None).await.unwrap();
    let opened = core.repo_to_merge(path.clone(), "src/a.txt".into(), false).await.unwrap();
    let MergeText::Text(opened) = opened else { panic!("{opened:?}") };
    assert_eq!(opened.theirs.branch.as_deref(), Some("side"));
    let solved = Some("both\n".to_string());
    core.repo_resolve_conflict(path.clone(), "src/a.txt".into(), "manual".into(), solved, None)
        .await
        .unwrap();
    let ended = core.repo_stopped_continue(path.clone(), StoppedKind::Merge).await.unwrap();
    assert_eq!(ended.code, Some(0), "{}", ended.stderr);
    assert_eq!(core.repo_stopped(path).await.unwrap(), None);
}
