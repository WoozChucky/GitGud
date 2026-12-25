//! The copies made before something is ended: they have everything, nobody
//! stumbles over them, and they come back. All with the real Git.

mod stops;

use std::path::Path;

use gud_git::ops::ending::{abort, loses, How};
use gud_git::ops::kept::{bring_back, kept, DAYS};
use gud_git::GitExecutor;
use gud_git::StoppedKind::{self, CherryPick, Merge, Rebase};
use stops::{commit, exec, git, read, run, run_with, write, World};

/// Aborts whatever is said, and gives the id of the copy.
async fn abort_all(repo: &Path, kind: StoppedKind) -> String {
    let losses = loses(&exec(), repo, kind, How::Abort).await.unwrap();
    let ended = abort(&exec(), repo, kind, Some(&losses.seen)).await.unwrap();
    assert_eq!(ended.run.code, Some(0), "{:?}", ended.run);
    ended.kept.unwrap()
}

#[tokio::test]
async fn everything_comes_back_as_it_was() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["config", "core.autocrlf", "true"]);
    world.stop(Merge);
    let bytes: Vec<u8> = (0..=255).collect();
    std::fs::create_dir(repo.join("ein ordner")).unwrap();
    std::fs::write(repo.join("ein ordner/[1] é.bin"), &bytes).unwrap();
    write(repo, "other.txt", "staged\r\n");
    git(repo, &["add", "."]);
    std::fs::remove_file(repo.join("ein ordner/[1] é.bin")).unwrap();
    // Neither of these is what Git would write.
    write(repo, "a.txt", "one\r\ntwo\nthree");
    write(repo, "clean.txt", "\u{feff}changed\n");
    git(repo, &["reset", "-q", "--", "a.txt"]);
    git(repo, &["add", "clean.txt"]);

    // The conflict has to be there again.
    git(repo, &["update-index", "--force-remove", "a.txt"]);
    let stages: String = [("1", "main~1"), ("2", "main"), ("3", "feature")]
        .map(|(stage, of)| {
            format!("100644 {} {stage}\ta.txt\n", git(repo, &["rev-parse", &format!("{of}:a.txt")]))
        })
        .concat();
    run_with(repo, &["update-index", "--index-info"], stages.as_bytes());

    let id = abort_all(repo, Merge).await;
    let to = repo.with_file_name("back ü");
    let back = bring_back(&exec(), repo, &id, &to).await.unwrap();
    assert_eq!(back.branch, None, "there was no commit");
    assert_eq!(std::fs::read(to.join("index/ein ordner/[1] é.bin")).unwrap(), bytes);
    for (file, expected) in [
        ("folder/a.txt", "one\r\ntwo\nthree"),
        // As it would be in the folder.
        ("index/other.txt", "staged\r\n"),
        ("conflict/base/a.txt", "base\r\n"),
        ("conflict/ours/a.txt", "main\r\n"),
        ("conflict/theirs/a.txt", "feature\r\n"),
    ] {
        assert_eq!(read(&to, file).as_deref(), Some(expected), "{file}");
    }
    let all = kept(&exec(), repo).await.unwrap();
    assert_eq!((all.len(), &all[0].id, &*all[0].kind), (1, &id, "merge"));
    assert_eq!((all[0].branch.as_deref(), all[0].commits.len()), (Some("main"), 0));
    assert_eq!(all[0].files, ["a.txt", "clean.txt", "ein ordner/[1] é.bin", "new.txt", "other.txt"]);

    // It is never written over something.
    let error = bring_back(&exec(), repo, &id, &to).await.unwrap_err().to_string();
    assert!(error.contains("is not empty"), "{error}");
    // Without GitGud, too.
    let archive = to.join("kept.zip").to_string_lossy().into_owned();
    git(repo, &["archive", "--format=zip", "-o", &archive, &format!("refs/gitgud/kept/{id}")]);
}

/// Commits are in there with their ids, even after Git has tidied up.
#[tokio::test]
async fn commits_come_back_after_git_has_removed_them() {
    for is_tidied in [false, true] {
        let world = World::new();
        let repo = &world.repo;
        world.topic();
        world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
        commit(repo, &[("extra.txt", "first\n")], "An own one\n\nWith more words: é");
        commit(repo, &[("dir/more.txt", "second\n")], "Another one");
        let oid = git(repo, &["rev-parse", "HEAD"]);
        let id = abort_all(repo, Rebase).await;
        if is_tidied {
            for entry in std::fs::read_dir(repo.join(".git/logs")).unwrap() {
                let entry = entry.unwrap().path();
                if entry.is_file() {
                    std::fs::remove_file(entry).unwrap();
                }
            }
            git(repo, &["reflog", "expire", "--expire=now", "--all"]);
            std::fs::remove_file(repo.join(".git/ORIG_HEAD")).ok();
            git(repo, &["gc", "-q", "--prune=now"]);
            assert!(!run(repo, &["cat-file", "-e", &oid]).0);
        }
        let all = kept(&exec(), repo).await.unwrap();
        let subjects: Vec<_> =
            all[0].commits.iter().map(|commit| commit.subject.as_deref().unwrap()).collect();
        assert_eq!(subjects, ["Another one", "An own one"]);
        assert_eq!(all[0].branch.as_deref(), Some("topic"));
        for _ in 0..2 {
            let to = repo.with_file_name("back");
            let back = bring_back(&exec(), repo, &id, &to).await.unwrap();
            std::fs::remove_dir_all(to).unwrap();
            let branch = back.branch.unwrap();
            assert_eq!(git(repo, &["rev-parse", &branch]), oid);
            assert_eq!(git(repo, &["show", &format!("{branch}:dir/more.txt")]), "second");
            assert_eq!(git(repo, &["show", &format!("{branch}:extra.txt")]), "first");
        }
        git(repo, &["fsck", "--no-dangling"]);
    }
}

/// Everything that an interface or somebody at a prompt looks at.
fn sight(repo: &Path) -> Vec<String> {
    [
        &["log", "--all", "--format=%H"][..],
        &["rev-list", "--all"],
        &["branch", "-a"],
        &["tag"],
        &["stash", "list"],
        &["status", "--porcelain=v2", "--ignored"],
        &["ls-files", "-s", "-u"],
        &["for-each-ref", "refs/heads", "refs/remotes", "refs/tags", "refs/stash"],
        &["ls-files", "--resolve-undo"],
    ]
    .map(|args| git(repo, args))
    .into()
}

#[tokio::test]
async fn nobody_stumbles_over_a_copy() {
    // The same thing once with Git alone.
    let mut seen = Vec::new();
    for is_ours in [false, true] {
        // The ids of commits have the time in them.
        let world = World::with(|repo| {
            git(repo, &["config", "user.useConfigOnly", "true"]);
        });
        let repo = &world.repo;
        world.stop(Merge);
        write(repo, "a.txt", "solved\n");
        let before = sight(repo);
        if is_ours {
            abort_all(repo, Merge).await;
        } else {
            git(repo, &["merge", "--abort"]);
        }
        let after = sight(repo);
        assert_eq!(before[..5], after[..5], "ours: {is_ours}");
        seen.push(after[5..].iter().map(|text| text.lines().count()).collect::<Vec<_>>());
        if is_ours {
            let clone = repo.with_file_name("clone");
            git(repo, &["clone", "-q", "--no-local", ".", &clone.to_string_lossy()]);
            assert_eq!(git(&clone, &["for-each-ref", "refs/gitgud"]), "");
            git(repo, &["fsck", "--strict", "--no-dangling"]);
        }
    }
    assert_eq!(seen[0], seen[1]);
}

/// When there is no copy, nothing is ended, and nothing is taken out of the index.
#[tokio::test]
async fn without_a_copy_nothing_is_ended() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    write(repo, "a.txt", "solved\n");
    write(repo, "own.txt", "own\n");
    git(repo, &["add", "own.txt"]);
    let state = |repo: &Path| [git(repo, &["status", "--porcelain=v2"]), git(repo, &["ls-files", "-s"])];
    let before = state(repo);
    let losses = loses(&exec(), repo, Merge, How::Abort).await.unwrap();

    // A file where the folder of the refs would be.
    std::fs::write(repo.join(".git/refs/gitgud"), "").unwrap();
    assert!(abort(&exec(), repo, Merge, Some(&losses.seen)).await.is_err());
    assert_eq!(state(repo), before);
    std::fs::remove_file(repo.join(".git/refs/gitgud")).unwrap();

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let mut open = std::fs::OpenOptions::new();
        let open = open.read(true).share_mode(0).open(repo.join("a.txt")).unwrap();
        assert!(abort(&exec(), repo, Merge, Some(&losses.seen)).await.is_err());
        assert!(gud_git::cherry_pick_abort(&exec(), repo).await.is_err());
        drop(open);
        assert_eq!(state(repo), before);
    }
    assert_eq!(kept(&exec(), repo).await.unwrap(), []);
    abort_all(repo, Merge).await;
}

/// A copy with a commit missing would be believed to have all of them.
#[cfg(windows)]
#[tokio::test]
async fn a_commit_that_cannot_be_read_ends_nothing() {
    let world = World::new();
    let repo = &world.repo;
    world.topic();
    world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
    let own = commit(repo, &[("extra.txt", "own\n")], "An own one");
    let losses = loses(&exec(), repo, Rebase, How::Abort).await.unwrap();
    let odd = repo.with_file_name("git.cmd");
    let script =
        "@echo %*| findstr /e /c:\"cat-file --batch\" >nul && (echo x missing& exit /b 0)\r\n@git %*\r\n";
    std::fs::write(&odd, script).unwrap();
    let error = abort(&GitExecutor::with_bin(odd), repo, Rebase, Some(&losses.seen)).await.unwrap_err();
    assert!(error.to_string().contains("could not be read for the copy"), "{error}");
    assert_eq!((git(repo, &["rev-parse", "HEAD"]), kept(&exec(), repo).await.unwrap()), (own, vec![]));
    assert!(gud_git::stopped(&exec(), repo).await.unwrap().is_some());
}

/// They could change what is kept, or do anything else.
#[tokio::test]
async fn no_hook_runs_and_no_filter_changes_the_copy() {
    let world = World::with(|repo| write(repo, ".gitattributes", "*.up filter=up\n"));
    let repo = &world.repo;
    git(repo, &["config", "filter.up.clean", "tr a-z A-Z"]);
    git(repo, &["config", "filter.up.smudge", "cat"]);
    world.stop(Merge);
    write(repo, "own.up", "small\n");
    git(repo, &["add", "own.up"]);
    write(repo, "own.up", "small letters\n");
    write(repo, "a.txt", "solved\n");
    let hook = "#!/bin/sh\necho \"$0\" >> hooks-ran\n";
    for name in ["post-index-change", "reference-transaction", "pre-commit"] {
        write(repo, &format!(".git/hooks/{name}"), hook);
    }
    let losses = loses(&exec(), repo, Merge, How::Abort).await.unwrap();
    std::fs::remove_file(repo.join("hooks-ran")).ok();
    // Git refuses, as the file has changed again: so only the copy is made.
    let ended = abort(&exec(), repo, Merge, Some(&losses.seen)).await.unwrap();
    assert_ne!(ended.run.code, Some(0));
    let ran = read(repo, "hooks-ran").unwrap_or_default();
    assert!(!ran.contains("reference-transaction"), "{ran}");
    let to = repo.with_file_name("back");
    bring_back(&exec(), repo, &ended.kept.unwrap(), &to).await.unwrap();
    assert_eq!(read(&to, "folder/own.up").as_deref(), Some("small letters\n"));
}

#[tokio::test]
async fn what_is_too_large_is_said_before() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["config", "core.compression", "0"]);
    world.stop(Merge);
    let large = |size: usize| "x".repeat(size * 1024 * 1024);
    write(repo, "b.txt", &large(17));
    write(repo, "other.txt", "changed\n");
    let losses = loses(&exec(), repo, Merge, How::Abort).await.unwrap();
    // It stays, but nobody could bring it back if that were wrong.
    assert_eq!((losses.files.len(), &losses.not_kept[..]), (0, &["b.txt".to_owned()][..]));
    let error = abort(&exec(), repo, Merge, None).await.unwrap_err().to_string();
    assert!(error.contains("Too large for a copy:\nb.txt"), "{error}");
    let ended = abort(&exec(), repo, Merge, Some(&losses.seen)).await.unwrap();
    assert_eq!(ended.run.code, Some(0));
    assert_eq!(read(repo, "b.txt").map(|text| text.len()), Some(17 * 1024 * 1024));
    assert_eq!(kept(&exec(), repo).await.unwrap()[0].files, ["a.txt", "clean.txt", "new.txt", "other.txt"]);

    // All together can be too much as well. The small ones are kept.
    let world = World::new();
    let repo = &world.repo;
    world.stop(Rebase);
    for (at, file) in ["b.txt", "clean.txt", "new.txt", "other.txt", "a.txt"].iter().enumerate() {
        write(repo, file, &large(11 + at));
    }
    let losses = loses(&exec(), repo, Rebase, How::Abort).await.unwrap();
    assert_eq!((losses.files.len(), &losses.not_kept[..]), (5, &["a.txt".to_owned()][..]));
}

#[tokio::test]
async fn an_old_copy_goes_with_the_next_one() {
    let world = World::new();
    let repo = &world.repo;
    let tree = git(repo, &["rev-parse", "HEAD^{tree}"]);
    let day = |days: i64| {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let at = format!("@{} +0000", at - days * 24 * 60 * 60);
        // Git can write a time in any form.
        let args = ["-c", "user.name=x", "-c", "user.email=x", "commit-tree", "-m", "x", &tree];
        let mut git = std::process::Command::new("git");
        let out = git.args(args).env("GIT_COMMITTER_DATE", &at).current_dir(repo).output().unwrap();
        let oid = String::from_utf8(out.stdout).unwrap();
        let format = "--date=format-local:%Y%m%d-%H%M%S";
        let mut git = std::process::Command::new("git");
        let git = git.args(["log", "-1", format, "--format=%cd", oid.trim()]).env("TZ", "UTC");
        String::from_utf8(git.current_dir(repo).output().unwrap().stdout).unwrap().trim().to_owned()
    };
    let days = DAYS as i64;
    let names = [days + 1, days - 1].map(|days| format!("{}-abcdef", day(days)));
    for name in &names {
        git(repo, &["update-ref", &format!("refs/gitgud/kept/{name}"), &tree]);
    }
    // Something else of GitGud is not touched.
    git(repo, &["update-ref", "refs/gitgud/other", &tree]);
    world.stop(CherryPick);
    let id = abort_all(repo, CherryPick).await;
    let ids: Vec<_> = kept(&exec(), repo).await.unwrap().into_iter().map(|kept| kept.id).collect();
    assert_eq!(ids, [id, names[1].clone()]);
    git(repo, &["rev-parse", "--verify", "refs/gitgud/other"]);
}

/// The refs are for all worktrees, and the files are of this one.
#[tokio::test]
async fn a_linked_worktree_has_its_copies_too() {
    let mut world = World::new();
    let main = world.repo.clone();
    let linked = main.with_file_name("linked");
    git(&main, &["checkout", "-q", "--detach"]);
    git(&main, &["worktree", "add", "-q", &linked.to_string_lossy(), "main"]);
    world.repo = linked.clone();
    world.stop(Merge);
    write(&linked, "a.txt", "solved\n");
    let id = abort_all(&linked, Merge).await;
    for repo in [&main, &linked] {
        let all = kept(&exec(), repo).await.unwrap();
        assert_eq!((all.len(), Path::new(&all[0].folder)), (1, &*linked));
    }
    let to = main.with_file_name("back");
    bring_back(&exec(), &main, &id, &to).await.unwrap();
    assert_eq!(read(&to, "folder/a.txt").as_deref(), Some("solved\n"));
}

/// A repository with other ids, and one with all refs in tables.
#[tokio::test]
async fn other_kinds_of_repositories_have_copies_too() {
    for init in ["--object-format=sha256", "--ref-format=reftable"] {
        let world = World::fill(tempfile::TempDir::new().unwrap(), &[init], |_| ());
        let repo = &world.repo;
        world.topic();
        world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
        commit(repo, &[("extra.txt", "own\n")], "An own one");
        write(repo, "new-one.txt", "new\n");
        git(repo, &["add", "."]);
        let id = abort_all(repo, Rebase).await;
        assert_eq!(read(repo, "new-one.txt").as_deref(), Some("new\n"));
        let to = repo.with_file_name("back");
        let back = bring_back(&exec(), repo, &id, &to).await.unwrap();
        assert_eq!(read(&to, "index/new-one.txt").as_deref(), Some("new\n"));
        assert_eq!(git(repo, &["show", &format!("{}:extra.txt", back.branch.unwrap())]), "own");
    }
}

#[tokio::test]
async fn an_id_from_elsewhere_reads_nothing_else() {
    let world = World::new();
    let to = world.repo.with_file_name("back");
    for id in ["", "../../heads/main", "nothing", "20260101-000000-abcdef", "-x"] {
        assert!(bring_back(&GitExecutor::system(), &world.repo, id, &to).await.is_err(), "{id}");
        assert!(!to.exists());
    }
}
