//! An ending goes on only when everything it takes away is proven to be in the
//! copy, or was named and agreed to. What cannot be proven stops it.

mod stops;

use std::path::Path;

use gud_git::ops::ending::{abort, loses, Ended, How, Losses, Work};
use gud_git::ops::kept::{bring_back, kept};
use gud_git::StoppedKind::{self, CherryPick, Merge, Rebase};
use gud_git::{cherry_pick_abort, rebase_abort, GitError, GitExecutor};
use stops::{commit, exec, git, read, run, state, write, World};
use How::Abort;

fn names(losses: &Losses) -> Vec<(&str, Work)> {
    losses.files.iter().map(|file| (&*file.path, file.work)).collect()
}

fn unkept(losses: &Losses) -> Vec<&str> {
    losses.not_kept.iter().map(|file| &*file.path).collect()
}

/// As the interface of now does it, without a question.
async fn old_abort(exec: &GitExecutor, repo: &Path, kind: StoppedKind) -> Result<Ended, GitError> {
    match kind {
        Rebase => rebase_abort(exec, repo).await,
        _ => cherry_pick_abort(exec, repo).await,
    }
}

/// Whether one of the copies has this text.
fn is_kept(repo: &Path, text: &str) -> bool {
    let refs = git(repo, &["for-each-ref", "--format=%(refname)", "refs/gitgud/kept"]);
    refs.lines().any(|name| run(repo, &["grep", "-q", "-F", text, name]).0)
}

fn large(start: &str, megabytes: usize) -> String {
    format!("{start}{}\n", "x".repeat(megabytes * 1024 * 1024))
}

/// Nobody was asked there, so it may only take away what is in the copy.
#[tokio::test]
async fn a_command_without_a_question_does_not_lose_what_is_too_large() {
    for (kind, file) in [(Rebase, "b.txt"), (CherryPick, "a.txt")] {
        let world = World::new();
        let repo = &world.repo;
        git(repo, &["config", "core.compression", "0"]);
        world.stop(kind);
        write(repo, file, &large("HOURS", 17));
        write(repo, "own.txt", "own\n");
        git(repo, &["add", "own.txt"]);
        let before = state(repo);
        let error = old_abort(&exec(), repo, kind).await.unwrap_err().to_string();
        let first = error.lines().next().unwrap();
        assert!(first.contains(file) && !error.contains("own.txt"), "{error}");
        assert_eq!(state(repo), before);
        assert_eq!(kept(&exec(), repo).await.unwrap(), []);
    }
    // One that stays where it is does not stop anything.
    let world = World::new();
    let repo = &world.repo;
    world.stop(CherryPick);
    write(repo, "b.txt", &large("HOURS", 17));
    let ended = old_abort(&exec(), repo, CherryPick).await.unwrap();
    assert_eq!(ended.run.code, Some(0), "{:?}", ended.run);
    assert!(read(repo, "b.txt").unwrap().starts_with("HOURS"));
}

/// Somebody goes on working while the copy is being made.
#[cfg(windows)]
#[tokio::test]
async fn what_changes_while_a_rebase_ends_is_not_lost() {
    what_changes_while_it_ends_is_not_lost(Rebase, 0).await;
}

#[cfg(windows)]
#[tokio::test]
async fn what_changes_while_a_merge_ends_is_not_lost() {
    what_changes_while_it_ends_is_not_lost(Merge, 1).await;
}

#[cfg(windows)]
#[tokio::test]
async fn what_changes_while_a_cherry_pick_ends_is_not_lost() {
    what_changes_while_it_ends_is_not_lost(CherryPick, 2).await;
}

#[cfg(windows)]
async fn what_changes_while_it_ends_is_not_lost(kind: StoppedKind, first_file: usize) {
    let steps = ["fast-import", "write-tree", "ls-tree", "update-ref", "update-index"];
    let files = ["a.txt", "b.txt", "own.txt"];
    // The three kinds together have every file with every step.
    for (at, file) in steps.into_iter().zip(files.iter().cycle().skip(first_file)) {
        let world = World::new();
        let repo = &world.repo;
        world.stop(kind);
        write(repo, "a.txt", "seen\n");
        write(repo, "own.txt", "own\n");
        git(repo, &["add", "own.txt"]);
        let what = format!("{kind:?}: {file} before {at}");
        let odd = stops::once_before(repo, at, &format!("echo HOURS>{file}"));
        let shown = loses(&exec(), repo, kind, Abort).await.unwrap();
        let ended = abort(&odd, repo, kind, Some(&shown.seen)).await;
        assert!(read(repo, file).is_some_and(|text| text.contains("HOURS")), "{what}: {ended:?}");
        if ended.is_err() {
            assert!(git(repo, &["ls-files", "-s"]).contains("own.txt"), "{what}: it is staged again");
            assert_eq!(kept(&exec(), repo).await.unwrap(), [], "{what}");
        }
        if kind != Merge {
            // Without a question it goes round again, and then the copy has it.
            let odd = stops::once_before(repo, at, &format!("echo HOURS AGAIN>{file}"));
            if gud_git::stopped(&exec(), repo).await.unwrap().is_none() {
                continue;
            }
            let ended = old_abort(&odd, repo, kind).await.unwrap();
            assert_eq!(ended.run.code, Some(0), "{what}: {:?}", ended.run);
            let is_there = read(repo, file).is_some_and(|text| text.contains("HOURS AGAIN"));
            assert!(is_there || is_kept(repo, "HOURS AGAIN"), "{what}: {ended:?}");
            assert_eq!(kept(&exec(), repo).await.unwrap().len(), 1, "{what}: only the last copy");
        }
    }
}

/// The same with things that are done with Git.
#[cfg(windows)]
#[tokio::test]
async fn what_is_done_with_git_while_it_ends_is_not_lost() {
    for (what, is_there) in [
        ("git commit -q --allow-empty -m Meanwhile", "log -1 --format=%s HEAD|Meanwhile"),
        ("echo HOURS>own.txt& git add own.txt& del own.txt", "show :own.txt|HOURS"),
        ("echo HOURS>new-one.txt& git add new-one.txt& del new-one.txt", "show :new-one.txt|HOURS"),
    ] {
        for at in ["fast-import", "update-ref"] {
            let world = World::new();
            let repo = &world.repo;
            world.topic();
            world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
            write(repo, "own.txt", "own\n");
            git(repo, &["add", "own.txt"]);
            let odd = stops::once_before(repo, at, what);
            let shown = loses(&exec(), repo, Rebase, Abort).await.unwrap();
            let ended = abort(&odd, repo, Rebase, Some(&shown.seen)).await;
            let (args, text) = is_there.split_once('|').unwrap();
            let (_, words) = run(repo, &args.split(' ').collect::<Vec<_>>());
            assert!(ended.is_err() && words.contains(text), "{what} before {at}: {ended:?} {words}");
        }
    }
}

/// Git says that it cannot have `.git` in a commit, and that all went well.
#[tokio::test]
async fn a_repository_in_the_way_is_named_as_one() {
    for (kind, folder) in [(Merge, "lib"), (Rebase, "lib"), (Merge, "lib/deep/er"), (Rebase, "lib/deep/er")] {
        let world = World::with(|repo| write(repo, "lib", "a file\n"));
        let repo = &world.repo;
        git(repo, &["checkout", "-q", "feature"]);
        git(repo, &["rm", "-q", "lib"]);
        git(repo, &["commit", "-q", "-m", "No lib"]);
        git(repo, &["checkout", "-q", "main"]);
        std::fs::write(repo.join(".git/info/exclude"), "lib/\n").unwrap();
        if kind == Rebase {
            // Back to a branch that has the file.
            git(repo, &["checkout", "-q", "-b", "own", "main"]);
            assert!(!run(repo, &["rebase", "feature"]).0);
        } else {
            world.stop_again(kind);
        }
        std::fs::create_dir_all(repo.join(folder)).unwrap();
        git(repo, &["init", "-q", folder]);
        let inner = repo.join(folder);
        git(&inner, &["config", "user.name", "Test"]);
        git(&inner, &["config", "user.email", "test@test.invalid"]);
        commit(&inner, &[("x.txt", "NESTED\n")], "Inner");
        write(repo, "lib/loose.txt", "loose\n");
        let losses = loses(&exec(), repo, kind, Abort).await.unwrap();
        assert_eq!(unkept(&losses), [folder], "{losses:?}");
        assert!(losses.files.iter().any(|file| file.path == folder && file.work == Work::InTheWay));
        if kind == Rebase {
            let error = old_abort(&exec(), repo, kind).await.unwrap_err().to_string();
            assert!(error.contains(folder), "{error}");
        }
        let error = abort(&exec(), repo, kind, None).await.unwrap_err().to_string();
        assert!(error.contains(folder), "{error}");
        assert_eq!(git(&inner, &["log", "--format=%s"]), "Inner");
        let ended = abort(&exec(), repo, kind, Some(&losses.seen)).await.unwrap();
        assert_eq!((ended.run.code, read(repo, "lib").as_deref()), (Some(0), Some("a file\n")));
        assert_eq!(is_kept(repo, "loose"), folder != "lib");
    }
}

/// Where the operation has put a submodule, somebody can have worked in it. Git
/// removes it without a word when there was a file before.
#[tokio::test]
async fn work_in_a_submodule_that_goes_is_named() {
    for kind in [Merge, Rebase] {
        let world = World::with(|repo| write(repo, "sub", "a file\n"));
        let repo = &world.repo;
        let module = repo.with_file_name("module");
        std::fs::create_dir(&module).unwrap();
        git(&module, &["init", "-q"]);
        git(&module, &["config", "user.name", "Test"]);
        git(&module, &["config", "user.email", "test@test.invalid"]);
        commit(&module, &[("s.txt", "s\n")], "s");
        git(repo, &["checkout", "-q", "feature"]);
        git(repo, &["rm", "-q", "sub"]);
        let add = ["-c", "protocol.file.allow=always", "submodule", "--quiet", "add"];
        git(repo, &[&add[..], &[&module.to_string_lossy(), "sub"]].concat());
        git(repo, &["commit", "-q", "-m", "A submodule"]);
        git(repo, &["checkout", "-q", "-f", "main"]);
        let _ = std::fs::remove_dir_all(repo.join("sub"));
        git(repo, &["checkout", "-q", "--", "sub"]);
        let onto = if kind == Rebase { ["rebase", "feature"] } else { ["merge", "feature"] };
        assert!(!run(repo, &onto).0);
        git(repo, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "update", "--init"]);
        write(repo, "sub/work.txt", "WORK\n");
        let losses = loses(&exec(), repo, kind, Abort).await.unwrap();
        assert_eq!(unkept(&losses), ["sub"], "{kind:?} {losses:?}");
        assert!(abort(&exec(), repo, kind, None).await.is_err());
        assert!(repo.join("sub/work.txt").exists());
    }
}

/// Names that Windows has for its devices, and that Git refuses there.
#[cfg(windows)]
#[tokio::test]
async fn a_file_with_a_name_that_git_refuses_is_in_the_copy() {
    let world = World::with(|repo| write(repo, "lib", "a file\n"));
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "feature"]);
    git(repo, &["rm", "-q", "lib"]);
    git(repo, &["commit", "-q", "-m", "No lib"]);
    git(repo, &["checkout", "-q", "main"]);
    std::fs::write(repo.join(".git/info/exclude"), "lib/\n").unwrap();
    world.stop_again(Merge);
    let lib = std::path::PathBuf::from(format!(r"\\?\{}\lib", repo.display()));
    std::fs::create_dir(&lib).unwrap();
    let odd = ["aux", "con.txt", "end.", "space ", "git~1"];
    odd.iter().for_each(|name| std::fs::write(lib.join(name), format!("in {name}!")).unwrap());
    let losses = loses(&exec(), repo, Merge, Abort).await.unwrap();
    assert_eq!((losses.files.len(), unkept(&losses).len()), (odd.len(), 0), "{losses:?}");
    let ended = abort(&exec(), repo, Merge, Some(&losses.seen)).await.unwrap();
    // Git cannot remove some of them, and stops half way. So the copy stays.
    odd.iter().for_each(|name| assert!(is_kept(repo, &format!("in {name}!")), "{name}"));
    let to = repo.with_file_name("back");
    bring_back(&exec(), repo, &ended.kept.unwrap(), &to).await.unwrap();
    let count = std::fs::read_dir(to.join("folder/lib")).unwrap().count();
    assert_eq!(count, odd.len());
}

/// Git says that all went well, and has left a file out. No version of today does
/// that with a name that a file here can have, so this one is told to.
#[cfg(windows)]
#[tokio::test]
async fn a_file_that_git_leaves_out_of_the_copy_is_named() {
    let leaves_out = |at: &str, file: &str| {
        format!("@echo %* | findstr /c:\"{at}\" >nul && git update-index --force-remove folder/{file}")
    };
    let world = World::new();
    let repo = &world.repo;
    std::fs::write(repo.join(".git/info/exclude"), "gone.txt\n").unwrap();
    world.stop(CherryPick);
    write(repo, "gone.txt", "HOURS\n");
    let odd = stops::odd_git(repo, &leaves_out("ls-files -z", "gone.txt"));
    let losses = loses(&odd, repo, CherryPick, Abort).await.unwrap();
    assert_eq!((names(&losses).len(), unkept(&losses)), (1, vec!["gone.txt"]), "{losses:?}");
    let error = old_abort(&odd, repo, CherryPick).await.unwrap_err().to_string();
    assert!(error.contains("gone.txt") && read(repo, "gone.txt").is_some(), "{error}");

    // The copy is looked through as well.
    let odd = stops::odd_git(repo, &leaves_out("write-tree", "gone.txt"));
    let losses = loses(&odd, repo, CherryPick, Abort).await.unwrap();
    assert!(unkept(&losses).is_empty());
    let before = state(repo);
    let error = abort(&odd, repo, CherryPick, Some(&losses.seen)).await.unwrap_err().to_string();
    assert!(error.contains("folder/gone.txt could not be copied"), "{error}");
    assert_eq!((state(repo), read(repo, "gone.txt").as_deref()), (before, Some("HOURS\n")));
    assert_eq!(kept(&exec(), repo).await.unwrap(), []);
}

/// Then nobody knows which files Git would replace, so all of them count.
#[cfg(windows)]
#[tokio::test]
async fn when_git_cannot_say_what_is_ignored_the_file_is_named() {
    let world = World::new();
    let repo = &world.repo;
    std::fs::write(repo.join(".git/info/exclude"), "gone.txt\n").unwrap();
    world.stop(Merge);
    write(repo, "gone.txt", "HOURS\n");
    let fails = "@echo %* | findstr /c:\"check-ignore\" >nul && (echo no>&2& exit /b 128)";
    let losses = loses(&stops::odd_git(repo, fails), repo, Merge, Abort).await.unwrap();
    assert_eq!(names(&losses), [("gone.txt", Work::InTheWay)]);
}

/// Notebooks are often set up like this: Git never sees the outputs.
fn with_a_filter() -> World {
    let world = World::with(|repo| {
        write(repo, ".gitattributes", "*.nb filter=strip\n");
        write(repo, "x.nb", "code\n");
        write(repo, "y.nb", "code\n");
        git(repo, &["config", "filter.strip.clean", "grep -v ^output"]);
    });
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "feature"]);
    commit(repo, &[("x.nb", "code 2\n")], "Notebook");
    git(repo, &["checkout", "-q", "main"]);
    world
}

#[tokio::test]
async fn what_a_filter_takes_out_is_named_and_kept() {
    for (kind, is_refreshed) in [(Rebase, false), (Rebase, true), (Merge, true)] {
        let world = with_a_filter();
        let repo = &world.repo;
        // Of the size that Git has noted, so that it does not say it is changed.
        let size = |text: &str| write(repo, "x.nb", &format!("code 2\noutput {text}\n"));
        if kind == Rebase {
            git(repo, &["checkout", "-q", "feature"]);
            assert!(!run(repo, &["rebase", "main"]).0);
        } else {
            world.stop_again(kind);
        }
        size("ONE");
        if is_refreshed {
            git(repo, &["add", "x.nb"]);
            size("TWO");
            std::thread::sleep(std::time::Duration::from_millis(1100));
            git(repo, &["add", "x.nb"]);
            git(repo, &["status"]);
            let status = git(repo, &["status", "--porcelain", "x.nb"]);
            assert!(["", "M  x.nb"].contains(&&*status), "{status}");
        } else {
            size("TWO");
        }
        let losses = loses(&exec(), repo, kind, Abort).await.unwrap();
        assert_eq!(names(&losses), [("x.nb", Work::Changed)], "{kind:?} {is_refreshed}");
        let ended = abort(&exec(), repo, kind, Some(&losses.seen)).await.unwrap();
        let is_there = read(repo, "x.nb").is_some_and(|text| text.contains("TWO"));
        assert!(is_there || is_kept(repo, "output TWO"), "{kind:?} {is_refreshed} {ended:?}");
    }
}

/// Own files are taken out of the index first, and somebody stages one again.
#[cfg(windows)]
#[tokio::test]
async fn what_is_staged_again_while_it_ends_is_not_lost() {
    for kind in [Rebase, Merge] {
        let world = World::new();
        let repo = &world.repo;
        world.stop(kind);
        write(repo, "own.txt", "own\n");
        git(repo, &["add", "own.txt"]);
        let odd = stops::once_before(repo, "--refresh", "git add own.txt");
        let shown = loses(&exec(), repo, kind, Abort).await.unwrap();
        assert!(!names(&shown).iter().any(|(path, _)| *path == "own.txt"));
        let ended = abort(&odd, repo, kind, Some(&shown.seen)).await;
        assert_eq!(read(repo, "own.txt").as_deref(), Some("own\n"), "{kind:?}: {ended:?}");
    }
}

/// Whatever Git has that looks the same: a side of a conflict, and what was there
/// before in a file that is ignored now.
#[tokio::test]
async fn what_a_filter_takes_out_of_a_known_text_is_named_too() {
    let world = with_a_filter();
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "feature"]);
    git(repo, &["rm", "-q", "y.nb"]);
    git(repo, &["commit", "-q", "-m", "No y"]);
    git(repo, &["checkout", "-q", "main"]);
    commit(repo, &[("x.nb", "code 3\n")], "Notebook");
    std::fs::write(repo.join(".git/info/exclude"), "y.nb\n").unwrap();
    world.stop_again(Merge);
    assert!(loses(&exec(), repo, Merge, Abort).await.unwrap().is_nothing());
    write(repo, "x.nb", "code 2\r\n");
    write(repo, "y.nb", "code\r\n");
    git(repo, &["checkout", "-q", "--theirs", "--", "x.nb"]);
    assert_eq!(names(&loses(&exec(), repo, Merge, Abort).await.unwrap()), []);
    write(repo, "x.nb", "code 2\noutput X\n");
    write(repo, "y.nb", "code\noutput Y\n");
    let losses = loses(&exec(), repo, Merge, Abort).await.unwrap();
    assert_eq!(names(&losses), [("x.nb", Work::Solution), ("y.nb", Work::InTheWay)]);
    abort(&exec(), repo, Merge, Some(&losses.seen)).await.unwrap();
    assert!(is_kept(repo, "output X") && is_kept(repo, "output Y"));
}

/// A rebase writes every file again of which the time differs, also when nobody
/// has committed anything in it.
#[tokio::test]
async fn what_a_filter_takes_out_of_an_untouched_file_is_named_too() {
    let world = with_a_filter();
    let repo = &world.repo;
    write(repo, "y.nb", "code\noutput ONE\n");
    git(repo, &["add", "y.nb"]);
    git(repo, &["checkout", "-q", "feature"]);
    assert!(!run(repo, &["rebase", "main"]).0);
    // As large as before.
    write(repo, "y.nb", "code\noutput TWO\n");
    assert_eq!(git(repo, &["status", "--porcelain", "y.nb"]), "");
    // Git looks at whole seconds.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    write(repo, "y.nb", "code\noutput TRE\n");
    let losses = loses(&exec(), repo, Rebase, Abort).await.unwrap();
    assert_eq!(names(&losses), [("y.nb", Work::Changed)]);
    let ended = abort(&exec(), repo, Rebase, Some(&losses.seen)).await.unwrap();
    assert_eq!(ended.run.code, Some(0), "{:?}", ended.run);
    assert!(read(repo, "y.nb").unwrap().contains("TRE") || is_kept(repo, "output TRE"));
}

/// Nobody has to be asked about line ends, but the copy has them as they were.
#[tokio::test]
async fn other_line_ends_are_kept_and_not_named() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["config", "core.autocrlf", "true"]);
    world.stop(Rebase);
    std::fs::write(repo.join("b.txt"), "b\n").unwrap();
    std::fs::write(repo.join("other.txt"), "o\r\n").unwrap();
    write(repo, "a.txt", "solved\n");
    git(repo, &["add", "b.txt"]);
    std::fs::write(repo.join("b.txt"), "b\r\n").unwrap();
    let losses = loses(&exec(), repo, Rebase, Abort).await.unwrap();
    assert_eq!(names(&losses), [("a.txt", Work::Solution)]);
    let ended = abort(&exec(), repo, Rebase, Some(&losses.seen)).await.unwrap();
    let to = repo.with_file_name("back");
    bring_back(&exec(), repo, &ended.kept.unwrap(), &to).await.unwrap();
    for (file, text) in [("b.txt", "b\r\n"), ("other.txt", "o\r\n"), ("a.txt", "solved\n")] {
        assert_eq!(std::fs::read(to.join("folder").join(file)).unwrap(), text.as_bytes(), "{file}");
    }
}

/// Together they are too much for a copy, and work comes before line ends.
#[tokio::test]
async fn line_ends_take_no_room_from_own_work() {
    let line = "x".repeat(10 * 1024 * 1024);
    let own = ["1.txt", "2.txt", "3.txt", "4.txt"];
    let world = World::with(|repo| {
        git(repo, &["config", "core.compression", "0"]);
        write(repo, "ends.txt", &format!("{line}\n"));
        own.iter().for_each(|file| write(repo, file, "small\n"));
    });
    let repo = &world.repo;
    git(repo, &["config", "core.autocrlf", "true"]);
    world.stop(Rebase);
    std::fs::write(repo.join("ends.txt"), format!("{line}\r\n")).unwrap();
    own.iter().for_each(|file| write(repo, file, &large("HOURS", 15)));
    let losses = loses(&exec(), repo, Rebase, Abort).await.unwrap();
    assert_eq!((names(&losses).len(), unkept(&losses).len()), (own.len(), 0), "{losses:?}");
    abort(&exec(), repo, Rebase, Some(&losses.seen)).await.unwrap();
    assert!(own.iter().all(|file| kept_files(repo).contains(&format!("folder/{file}"))));
    assert!(!kept_files(repo).contains(&"folder/ends.txt".to_owned()));
}

fn kept_files(repo: &Path) -> Vec<String> {
    let copy = git(repo, &["for-each-ref", "--format=%(refname)", "refs/gitgud/kept"]);
    git(repo, &["ls-tree", "-r", "--name-only", &copy]).lines().map(String::from).collect()
}

/// One file of several is open in another program.
#[cfg(windows)]
#[tokio::test]
async fn a_conflict_that_cannot_be_read_does_not_hide_the_others() {
    use std::os::windows::fs::OpenOptionsExt;
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "feature"]);
    commit(repo, &[("b.txt", "feature\n")], "Another one");
    git(repo, &["checkout", "-q", "main"]);
    commit(repo, &[("b.txt", "main\n")], "Another one");
    world.stop_again(Merge);
    let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(repo.join("a.txt")).unwrap();
    let files = gud_git::conflict_files(&exec(), repo).await.unwrap();
    assert_eq!(files.iter().map(|file| &*file.path).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
    assert!(files[0].worktree.is_none() && files[0].error.as_deref().unwrap().contains("a.txt"));
    assert_eq!(files[1].error, None);
    assert!(files[1].worktree.as_deref().unwrap().contains("<<<<<<<"));
    drop(open);
}

/// When Git refuses and nothing is different, nobody needs a copy.
#[tokio::test]
async fn an_ending_that_was_refused_leaves_no_copy() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    write(repo, "clean.txt", "more\n");
    write(repo, "own.txt", "own\n");
    git(repo, &["add", "own.txt"]);
    let before = state(repo);
    for _ in 0..2 {
        let losses = loses(&exec(), repo, Merge, Abort).await.unwrap();
        let ended = abort(&exec(), repo, Merge, Some(&losses.seen)).await.unwrap();
        assert!(ended.run.code != Some(0) && ended.kept.is_none(), "{ended:?}");
        assert_eq!(state(repo), before);
    }
    assert_eq!(kept(&exec(), repo).await.unwrap(), []);
}

/// Everything there is of a commit or of Git's own merge.
#[tokio::test]
async fn there_is_no_copy_when_nobody_has_done_anything() {
    for kind in stops::KINDS {
        let world = World::new();
        world.stop(kind);
        let ended = abort(&exec(), &world.repo, kind, None).await.unwrap();
        assert_eq!((ended.run.code, ended.kept), (Some(0), None), "{kind:?}");
        assert_eq!(kept(&exec(), &world.repo).await.unwrap(), []);
    }
}

/// It stays, so it is nobody's business. A file like this often has a password.
#[tokio::test]
async fn a_hidden_file_that_stays_is_in_no_copy() {
    for flag in ["--assume-unchanged", "--skip-worktree"] {
        let world = World::new();
        let repo = &world.repo;
        git(repo, &["update-index", flag, "other.txt"]);
        write(repo, "other.txt", "PASSWORD=1\n");
        world.stop(Merge);
        write(repo, "a.txt", "solved\n");
        let losses = loses(&exec(), repo, Merge, Abort).await.unwrap();
        let ended = abort(&exec(), repo, Merge, Some(&losses.seen)).await.unwrap();
        assert!(ended.kept.is_some() && !is_kept(repo, "PASSWORD"), "{flag}");
        assert_eq!(read(repo, "other.txt").as_deref(), Some("PASSWORD=1\n"));
    }
    // A rebase leaves only the second kind.
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["update-index", "--assume-unchanged", "other.txt"]);
    git(repo, &["update-index", "--skip-worktree", "b.txt"]);
    write(repo, "other.txt", "PASSWORD=1\n");
    write(repo, "b.txt", "PASSWORD=2\n");
    world.stop(Rebase);
    let losses = loses(&exec(), repo, Rebase, Abort).await.unwrap();
    assert_eq!(names(&losses), [("other.txt", Work::Changed)]);
    abort(&exec(), repo, Rebase, Some(&losses.seen)).await.unwrap();
    assert!(is_kept(repo, "PASSWORD=1") && !is_kept(repo, "PASSWORD=2"));
    assert_eq!(read(repo, "b.txt").as_deref(), Some("PASSWORD=2\n"));
}

/// To agree to one large file is not to agree to another one.
#[tokio::test]
async fn consent_covers_what_is_not_in_the_copy() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["config", "core.compression", "0"]);
    world.stop(Merge);
    write(repo, "a.txt", "solved\n");
    let shown = loses(&exec(), repo, Merge, Abort).await.unwrap();
    write(repo, "b.txt", &large("HOURS", 17));
    let now = loses(&exec(), repo, Merge, Abort).await.unwrap();
    assert_eq!((names(&now), unkept(&now)), (names(&shown), vec!["b.txt"]));
    assert!(abort(&exec(), repo, Merge, Some(&shown.seen)).await.is_err());
}

/// Git can say that it went well and have done nothing.
#[cfg(windows)]
#[tokio::test]
async fn an_abort_that_did_nothing_is_no_success() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    let odd = stops::odd_git(repo, "@echo %* | findstr /c:\"--abort\" >nul && exit /b 0");
    let ended = abort(&odd, repo, Merge, None).await.unwrap();
    assert!(ended.run.code != Some(0) && ended.run.stderr.contains("still in progress"), "{ended:?}");
}

/// The file is in the way of a whole folder.
#[tokio::test]
async fn an_ignored_file_where_a_folder_comes_back_is_named() {
    let world = World::with(|repo| write(repo, "lib/deep/x.txt", "x\n"));
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "feature"]);
    git(repo, &["rm", "-q", "-r", "lib"]);
    git(repo, &["commit", "-q", "-m", "No lib"]);
    git(repo, &["checkout", "-q", "main"]);
    std::fs::write(repo.join(".git/info/exclude"), "lib\n").unwrap();
    world.stop_again(Merge);
    write(repo, "lib", "HOURS\n");
    let losses = loses(&exec(), repo, Merge, Abort).await.unwrap();
    assert_eq!(names(&losses), [("lib", Work::InTheWay)]);
    abort(&exec(), repo, Merge, Some(&losses.seen)).await.unwrap();
    assert_eq!(read(repo, "lib/deep/x.txt").as_deref(), Some("x\n"));
    assert!(is_kept(repo, "HOURS"));
}
