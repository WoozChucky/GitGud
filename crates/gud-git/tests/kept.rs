//! The copies made before something is ended: they have everything, nobody
//! stumbles over them, and they come back. All with the real Git.

mod stops;

use std::path::Path;

use gud_git::ops::ending::{abort, loses, How, NotKept, Why};
use gud_git::ops::kept::{bring_back, delete, kept, way_back, DAYS, MORE_DAYS};
use gud_git::GitExecutor;
use gud_git::StoppedKind::{self, CherryPick, Merge, Rebase};
use stops::{commit, exec, git, read, run, run_with, state, write, World};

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
}

/// The commands that are in the log for whoever has no GitGud any more.
#[tokio::test]
async fn a_copy_can_be_got_without_gitgud() {
    let world = World::with(|repo| write(repo, ".gitattributes", "other.txt export-ignore\n"));
    let repo = &world.repo;
    world.stop(Merge);
    write(repo, "a.txt", "solved\n");
    // `git archive` would leave these out.
    write(repo, ".gitattributes", "*.txt export-ignore\n");
    write(repo, "other.txt", "mine\n");
    git(repo, &["add", ".gitattributes", "other.txt"]);
    write(repo, "other.txt", "mine, and more\n");
    git(repo, &["checkout-index", "-f", "other.txt"]);
    let id = abort_all(repo, Merge).await;
    let before = state(repo);
    for command in way_back(&id).lines() {
        let words: Vec<_> = command.split(' ').collect();
        let out = std::process::Command::new(if words[0] == "mkdir" { "cmd" } else { words[0] })
            .args(if words[0] == "mkdir" { &["/c", "mkdir"][..] } else { &[] })
            .args(&words[1..])
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "{command}: {}", String::from_utf8_lossy(&out.stderr));
    }
    let to = repo.join(format!("kept-{id}"));
    assert_eq!(read(&to, "folder/a.txt").as_deref(), Some("solved\n"));
    assert_eq!(read(&to, "index/other.txt").as_deref(), Some("mine\n"));
    std::fs::remove_dir_all(to).unwrap();
    assert_eq!(state(repo), before);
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
    let world = World::with(|repo| {
        write(repo, ".gitattributes", "*.up filter=up\n");
        write(repo, "own.up", "O\n");
    });
    let repo = &world.repo;
    git(repo, &["config", "filter.up.clean", "tr a-z A-Z"]);
    git(repo, &["config", "filter.up.smudge", "cat"]);
    world.stop(Rebase);
    write(repo, "own.up", "small letters\n");
    write(repo, "a.txt", "solved\n");
    let hook = "#!/bin/sh\necho \"$0\" >> hooks-ran\n";
    for name in ["post-index-change", "reference-transaction", "pre-commit"] {
        write(repo, &format!(".git/hooks/{name}"), hook);
    }
    // Git cannot abort then, so only what is done before could run one.
    let lock = repo.join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    let losses = loses(&exec(), repo, Rebase, How::Abort).await.unwrap();
    std::fs::remove_file(repo.join("hooks-ran")).ok();
    let ended = abort(&exec(), repo, Rebase, Some(&losses.seen)).await.unwrap();
    assert_ne!(ended.run.code, Some(0));
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(read(repo, "hooks-ran"), None);
    let ended = abort(&exec(), repo, Rebase, Some(&losses.seen)).await.unwrap();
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
    let large_one = |path: &str| [NotKept { path: path.into(), why: Why::TooLarge }];
    assert_eq!((losses.files.len(), &losses.not_kept[..]), (0, &large_one("b.txt")[..]));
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
    assert_eq!((losses.files.len(), &losses.not_kept[..]), (5, &large_one("a.txt")[..]));
}

/// A name as a copy gets it, made so many days ago.
fn made_before(repo: &Path, days: i64) -> String {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let at = format!("@{} +0000", at - days * 24 * 60 * 60);
    // Git can write a time in any form.
    let tree = git(repo, &["rev-parse", "HEAD^{tree}"]);
    let args = ["-c", "user.name=x", "-c", "user.email=x", "commit-tree", "-m", "x", &tree];
    let mut git = std::process::Command::new("git");
    let out = git.args(args).env("GIT_COMMITTER_DATE", &at).current_dir(repo).output().unwrap();
    let oid = String::from_utf8(out.stdout).unwrap();
    let format = "--date=format-local:%Y%m%d-%H%M%S";
    let mut git = std::process::Command::new("git");
    let git = git.args(["log", "-1", format, "--format=%cd", oid.trim()]).env("TZ", "UTC");
    String::from_utf8(git.current_dir(repo).output().unwrap().stdout).unwrap().trim().to_owned()
}

fn refs(repo: &Path) -> Vec<String> {
    let refs = git(repo, &["for-each-ref", "--format=%(refname)", "refs/gitgud"]);
    refs.lines().map(|name| name.trim_start_matches("refs/gitgud/").to_owned()).collect()
}

#[tokio::test]
async fn an_old_copy_goes_some_time_after_it_was_found_to_be_old() {
    let world = World::new();
    let repo = &world.repo;
    let tree = git(repo, &["rev-parse", "HEAD^{tree}"]);
    let days = DAYS as i64;
    let more = MORE_DAYS as i64;
    let name = |days: i64, unique: &str| format!("{}-{unique}", made_before(repo, days));
    let [young, old, waits, goes] = [
        name(days - 1, "aaaaaa"),
        name(days + 1, "bbbbbb"),
        name(days + 90, "cccccc"),
        name(days + 90, "dddddd"),
    ];
    // From a clock that was years ahead or behind, now or then.
    let [ahead, behind] = [name(-900, "eeeeee"), "20010101-000000-ffffff".to_owned()];
    let set = |name: &str| drop(git(repo, &["update-ref", &format!("refs/gitgud/{name}"), &tree]));
    [&young, &old, &waits, &goes, &ahead, &behind].iter().for_each(|id| set(&format!("kept/{id}")));
    set(&format!("old/{waits}/{}", made_before(repo, more - 1)));
    set(&format!("old/{goes}/{}", made_before(repo, more + 1)));
    // It was only old while the clock was wrong, and this one was found in the future.
    set(&format!("old/{young}/{}", made_before(repo, more + 1)));
    set(&format!("old/{behind}/{}", made_before(repo, -900)));
    // Whatever others have there is theirs.
    let others = ["other", "kept/0-mine", "kept/2-notes", "kept/20200101-000000-XXXXXX", "old/notes"];
    others.iter().for_each(|name| set(name));
    world.stop(CherryPick);
    write(repo, "a.txt", "mine\n");
    let id = abort_all(repo, CherryPick).await;
    let now = refs(repo);
    for (name, is_there, is_marked) in [
        (&id, true, false),
        (&young, true, false),
        (&old, true, true),
        (&waits, true, true),
        (&goes, false, false),
        (&ahead, true, false),
        (&behind, true, true),
    ] {
        assert_eq!(now.contains(&format!("kept/{name}")), is_there, "{name} {now:?}");
        let marks: Vec<_> = now.iter().filter(|mark| mark.starts_with(&format!("old/{name}/"))).collect();
        assert_eq!(marks.len(), usize::from(is_marked), "{name} {now:?}");
        // In the past by now.
        assert!(marks.iter().all(|mark| ***mark < *format!("old/{name}/{}", made_before(repo, -1))));
    }
    others.iter().for_each(|name| assert!(now.contains(&(*name).to_owned()), "{name} {now:?}"));
    // They are not in the list and do not stop it.
    git(repo, &["update-ref", "refs/gitgud/kept/zz", "HEAD:a.txt"]);
    git(repo, &["update-ref", "refs/gitgud/kept/20260101-000000-abcdef", "HEAD:a.txt"]);
    assert_eq!(kept(&exec(), repo).await.unwrap().len(), 6);
}

#[tokio::test]
async fn a_copy_can_be_deleted() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    write(repo, "a.txt", "PASSWORD=1\n");
    let id = abort_all(repo, Merge).await;
    git(
        repo,
        &["update-ref", &format!("refs/gitgud/old/{id}/20260101-000000"), &format!("refs/gitgud/kept/{id}")],
    );
    git(repo, &["update-ref", "refs/gitgud/kept/zz", "HEAD^{tree}"]);
    for wrong in ["zz", "", "../../heads/main", "20260101-000000-abcdef"] {
        assert!(delete(&exec(), repo, wrong).await.is_err(), "{wrong}");
    }
    delete(&exec(), repo, &id).await.unwrap();
    assert_eq!(refs(repo), ["kept/zz"]);
    git(repo, &["gc", "-q", "--prune=now"]);
    let objects = git(repo, &["cat-file", "--batch-all-objects", "--batch"]);
    assert!(!objects.contains("PASSWORD"));
    assert!(delete(&exec(), repo, &id).await.is_err());
}

// ---- bringing back ----

/// All files below a folder.
fn listed(folder: &Path) -> Vec<String> {
    fn add(top: &Path, folder: &Path, all: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).into_iter().flatten() {
            let path = entry.unwrap().path();
            match path.symlink_metadata().unwrap().is_dir() {
                true => add(top, &path, all),
                false => all.push(path.strip_prefix(top).unwrap().to_string_lossy().replace('\\', "/")),
            }
        }
    }
    let mut all = Vec::new();
    add(folder, folder, &mut all);
    all.sort();
    all
}

/// Makes a copy that has this tree as its part `index` and `folder`.
fn crafted(repo: &Path, entries: &[(&str, &str)]) -> String {
    let made = |text: &str| run_with(repo, &["mktree", "-z"], text.as_bytes()).1.trim().to_owned();
    let mut entries = entries.to_vec();
    entries.sort();
    let tree: String = entries.iter().map(|(name, of)| format!("{of}\t{name}\0")).collect();
    let tree = made(&tree);
    let about = git(repo, &["hash-object", "-w", "a.txt"]);
    let top = format!("100644 blob {about}\tabout\0040000 tree {tree}\tfolder\0040000 tree {tree}\tindex\0");
    let id = "20261225-000000-abcdef";
    git(repo, &["update-ref", &format!("refs/gitgud/kept/{id}"), &made(&top)]);
    id.into()
}

/// What is not in the folder that was asked for is a file of somebody else.
#[tokio::test]
async fn nothing_is_written_outside_of_the_folder() {
    let world = World::new();
    let repo = &world.repo;
    write(repo, "evil", "EVIL\n");
    let blob = format!("100644 blob {}", git(repo, &["hash-object", "-w", "evil"]));
    let tree = |name: &str| {
        let (_, tree) = run_with(repo, &["mktree"], format!("{blob}\t{name}\n").as_bytes());
        format!("040000 tree {}", tree.trim())
    };
    let outside = repo.parent().unwrap();
    let before = listed(outside).len();
    let top = outside.join("back");
    for (name, of) in [
        ("..", blob.clone()),
        ("..", tree("evil")),
        (".", tree("evil")),
        (".git", tree("config")),
        (".GIT", tree("config")),
        (".git ", tree("config")),
        (".git::$INDEX_ALLOCATION", tree("config")),
        ("deep", tree("..")),
        ("deep", tree(".git")),
    ] {
        let id = crafted(repo, &[(name, &of)]);
        let error = bring_back(&exec(), repo, &id, &top.join("x")).await.unwrap_err().to_string();
        assert!(error.contains("cannot be in a folder"), "{name}: {error}");
        assert!(!top.exists());
    }
    for part in ["..", ".git", "aux", "mine"] {
        let (_, tree) = run_with(repo, &["mktree"], format!("{}\t{part}\n", tree("config")).as_bytes());
        let (_, top_tree) =
            run_with(repo, &["mktree"], format!("040000 tree {}\tconflict\n", tree.trim()).as_bytes());
        let id = "20261225-000000-abcdef";
        git(repo, &["update-ref", &format!("refs/gitgud/kept/{id}"), top_tree.trim()]);
        let error = bring_back(&exec(), repo, id, &top).await.unwrap_err().to_string();
        assert!(error.contains("cannot be in a folder") && !top.exists(), "{part}: {error}");
    }
    // These can be names of files on other systems.
    if cfg!(windows) {
        let names = ["..\\evil", "C:evil", "a:hidden", "NUL", "aux.txt", "a.", "b ", "what?"];
        let id = crafted(repo, &names.map(|name| (name, &*blob)));
        let back = bring_back(&exec(), repo, &id, &top).await.unwrap();
        let own =
            ["%2E", "..%5Cevil", "C%3Aevil", "_NUL", "_aux.txt", "a%2E", "a%3Ahidden", "b%20", "what%3F"];
        for part in ["folder", "index"] {
            assert_eq!(listed(&top.join(part)), own[1..], "{part}");
            assert!(own[1..].iter().all(|name| read(&top.join(part), name).as_deref() == Some("EVIL\n")));
        }
        let of = back.renamed.iter().find(|renamed| renamed.path == "index/NUL").unwrap();
        assert_eq!((of.to.as_str(), back.renamed.len()), ("index/_NUL", 2 * names.len()));
        std::fs::remove_dir_all(&top).unwrap();
    }
    // Loose objects are new in the repository.
    let others = |path: &String| !path.contains(".git/objects/") && !path.contains(".git/refs/gitgud/");
    let now: Vec<_> = listed(outside).into_iter().filter(others).collect();
    assert!(now.len() <= before, "{now:?}");
}

/// A link in a copy is a text. Nothing goes through it.
#[tokio::test]
async fn a_link_leads_nowhere() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["config", "core.symlinks", "true"]);
    let outside = repo.with_file_name("outside");
    std::fs::create_dir(&outside).unwrap();
    let to = run_with(repo, &["hash-object", "-w", "--stdin"], outside.to_string_lossy().as_bytes()).1;
    let blob = format!("100644 blob {}", git(repo, &["hash-object", "-w", "a.txt"]));
    let (_, tree) = run_with(repo, &["mktree"], format!("{blob}\tevil\n").as_bytes());
    let link = format!("120000 blob {}", to.trim());
    let id = crafted(repo, &[("Link", &link), ("link", &format!("040000 tree {}", tree.trim()))]);
    let top = repo.with_file_name("back");
    bring_back(&exec(), repo, &id, &top).await.unwrap();
    assert_eq!(listed(&outside), Vec::<String>::new());
    assert_eq!(read(&top, "index/Link").as_deref(), Some(&*outside.to_string_lossy()));
}

#[tokio::test]
async fn names_that_differ_only_in_case_come_back_both() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    git(repo, &["config", "core.ignorecase", "false"]);
    for (name, text) in
        [("Case.txt", "UPPER\n"), ("case.txt", "lower\n"), ("Dir", "file\n"), ("dir/x", "in it\n")]
    {
        let oid = run_with(repo, &["hash-object", "-w", "--stdin"], text.as_bytes()).1;
        git(repo, &["update-index", "--add", "--cacheinfo", &format!("100644,{},{name}", oid.trim())]);
    }
    let id = abort_all(repo, Merge).await;
    let to = repo.with_file_name("back");
    let back = bring_back(&exec(), repo, &id, &to).await.unwrap();
    let texts: Vec<_> = listed(&to).iter().map(|path| read(&to, path).unwrap()).collect();
    for text in ["UPPER\n", "lower\n", "file\n", "in it\n"] {
        assert!(texts.iter().any(|other| other == text), "{text} {:?}", listed(&to));
    }
    if cfg!(windows) {
        assert_eq!(back.renamed.len(), 2, "{back:?}");
        assert_eq!((&*back.renamed[0].path, &*back.renamed[0].to), ("index/case.txt", "index (2)/case.txt"));
    }
}

#[tokio::test]
async fn long_paths_and_a_branch_called_kept_are_no_obstacle() {
    let world = World::new();
    let repo = &world.repo;
    world.topic();
    world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
    let own = commit(repo, &[("extra.txt", "mine\n")], "An own one");
    let long = format!("{}/{}.txt", "d".repeat(60), "f".repeat(60));
    write(repo, &long, "LONG\n");
    git(repo, &["add", "."]);
    write(repo, &long, "LONG, too\n");
    let id = abort_all(repo, Rebase).await;
    git(repo, &["branch", "kept", "main"]);
    // Somebody has used the branch of the last time.
    git(repo, &["branch", &format!("kept-{id}"), "main"]);
    let to = repo.with_file_name("b".repeat(120));
    let back = bring_back(&exec(), repo, &id, &to).await.unwrap();
    assert_eq!(read(&to, &format!("index/{long}")).as_deref(), Some("LONG\n"));
    assert_eq!(read(&to, &format!("folder/{long}")).as_deref(), Some("LONG, too\n"));
    assert_eq!(git(repo, &["rev-parse", &back.branch.unwrap()]), own);
}

#[tokio::test]
async fn a_copy_comes_back_only_to_a_full_path_away_from_gits_own_files() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    write(repo, "a.txt", "mine\n");
    let id = abort_all(repo, Merge).await;
    let bare = repo.with_file_name("bare");
    git(repo, &["init", "-q", "--bare", &bare.to_string_lossy()]);
    let before = (state(repo), listed(&repo.join(".git")).len(), listed(&bare).len());
    let here = listed(&std::env::current_dir().unwrap()).len();
    for to in [
        Path::new("").to_owned(),
        "back".into(),
        "../back".into(),
        repo.join(".git"),
        repo.join(".git/new"),
        repo.join(".git/refs/heads/x"),
        repo.join(".GIT/deep/er"),
        repo.join("nothing/../.git/x"),
        bare.join("hooks/x"),
        repo.join("a.txt"),
        repo.join("a.txt/x"),
        repo.to_owned(),
    ] {
        assert!(bring_back(&exec(), repo, &id, &to).await.is_err(), "{to:?}");
    }
    #[cfg(windows)]
    {
        let link = repo.with_file_name("link");
        let mut cmd = std::process::Command::new("cmd");
        cmd.args(["/c", "mklink", "/J"]).arg(&link).arg(repo.join(".git").join("hooks"));
        assert!(cmd.output().unwrap().status.success());
        assert!(bring_back(&exec(), repo, &id, &link.join("x")).await.is_err());
        std::fs::remove_dir(&link).unwrap();
    }
    assert_eq!((state(repo), listed(&repo.join(".git")).len(), listed(&bare).len()), before);
    assert_eq!(listed(&std::env::current_dir().unwrap()).len(), here);
    // An empty folder is as good as none.
    for to in ["there", "not/there/yet"].map(|to| repo.with_file_name(to)) {
        if to.ends_with("there") {
            std::fs::create_dir(&to).unwrap();
        }
        bring_back(&exec(), repo, &id, &to).await.unwrap();
        assert_eq!(read(&to, "folder/a.txt").as_deref(), Some("mine\n"));
    }
}

/// The next try has to find everything as the first one did.
#[cfg(windows)]
#[tokio::test]
async fn when_bringing_back_fails_nothing_is_left() {
    let world = World::new();
    let repo = &world.repo;
    world.topic();
    world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
    commit(repo, &[("extra.txt", "mine\n")], "An own one");
    write(repo, "f.txt", "mine\n");
    write(repo, "own.txt", "own\n");
    git(repo, &["add", "own.txt"]);
    let id = abort_all(repo, Rebase).await;
    let around = repo.parent().unwrap();
    let all = || {
        let mut names: Vec<_> =
            std::fs::read_dir(around).unwrap().map(|entry| entry.unwrap().path()).collect();
        names.retain(|path| !path.ends_with("odd git.cmd"));
        (names, git(repo, &["branch", "--list"]))
    };
    let empty = around.join("empty");
    std::fs::create_dir(&empty).unwrap();
    let before = all();
    for at in ["ls-tree", "cat-file --batch", "branch --no-track"] {
        let odd = stops::odd_git(repo, &format!("@echo %* | findstr /c:\"{at}\" >nul && exit /b 128"));
        for to in [around.join("a/b"), empty.clone()] {
            assert!(bring_back(&odd, repo, &id, &to).await.is_err(), "{at}");
            assert_eq!(all(), before, "{at}");
            assert_eq!(listed(&empty), Vec::<String>::new());
        }
    }
    // Something has come into the folder meanwhile.
    let block = format!(
        "@echo %* | findstr /c:\"branch --no-track\" >nul && (mkdir \"{0}\\index\"& echo x>\"{0}\\index\\x\")",
        empty.display()
    );
    let odd = stops::odd_git(repo, &block);
    assert!(bring_back(&odd, repo, &id, &empty).await.is_err());
    assert_eq!(all(), before);
    assert_eq!(listed(&empty), ["index/x"]);
    std::fs::remove_dir_all(empty.join("index")).unwrap();
    // A filter that is gone does not stop anything.
    std::fs::write(repo.join(".git/info/attributes"), "*.txt filter=gone\n").unwrap();
    git(repo, &["config", "filter.gone.smudge", "no-such-program"]);
    git(repo, &["config", "filter.gone.required", "true"]);
    bring_back(&exec(), repo, &id, &empty).await.unwrap();
    assert_eq!(read(&empty, "index/own.txt").as_deref(), Some("own\n"));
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
