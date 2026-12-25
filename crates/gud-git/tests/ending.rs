//! Ending a merge, revert, cherry-pick or rebase. Whatever somebody has made is
//! there afterwards, or was named before, and is in the copy in any case. All
//! with the real Git.

mod stops;

use std::collections::BTreeMap;
use std::path::Path;

use gud_git::ops::ending::{abort, loses, skip, How, Losses, Work};
use gud_git::ops::kept::{bring_back, kept};
use gud_git::ops::stopped::go_on;
use gud_git::{GitExecutor, StoppedKind};
use stops::{commit, exec, git, read, run, run_with, state, write, World, KINDS};
use How::{Abort, Skip};
use StoppedKind::{CherryPick, Merge, Rebase, Revert};
use Work::{Changed, Deleted, InTheWay, Solution, Staged};

/// Where a text is, outside of the copy.
fn is_there(repo: &Path, text: &str) -> bool {
    fn is_in(folder: &Path, text: &str, is_top: bool) -> bool {
        std::fs::read_dir(folder).unwrap().any(|entry| {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => !(is_top && path.ends_with(".git")) && is_in(&path, text, false),
                false => std::fs::read(&path)
                    .is_ok_and(|bytes| bytes.windows(text.len()).any(|part| part == text.as_bytes())),
            }
        })
    }
    let found = |args: &[&str]| run(repo, &[&["grep", "-q", "-F", text], args].concat()).0;
    let is_stashed = || run(repo, &["rev-parse", "-q", "--verify", "refs/stash"]).0 && found(&["stash"]);
    // In this form, any name is only a name.
    is_in(&repo.canonicalize().unwrap(), text, true)
        || found(&["--cached"])
        || found(&["HEAD"])
        || is_stashed()
}

fn names(losses: &Losses) -> Vec<(&str, Work)> {
    losses.files.iter().map(|file| (&*file.path, file.work)).collect()
}

/// Ends it as an interface does: ask, show, agree. `own` is what somebody has
/// made, with the file or the commit it is in. Nothing of it may go unnamed, and
/// all of it can be brought back.
async fn end(repo: &Path, kind: StoppedKind, how: How, own: &[(&str, &str)]) -> Losses {
    let before = state(repo);
    let losses = loses(&exec(), repo, kind, how).await.unwrap();
    assert_eq!(state(repo), before, "to ask changes nothing");
    let end = async |agreed: Option<&str>| match how {
        Abort => abort(&exec(), repo, kind, agreed).await,
        Skip => skip(&exec(), repo, kind, agreed).await,
    };
    if !losses.is_nothing() {
        for wrong in [None, Some("something else")] {
            let error = end(wrong).await.unwrap_err().to_string();
            assert!(error.contains("would be lost"), "{error}");
        }
        assert_eq!(state(repo), before, "nothing was done");
        assert_eq!(kept(&exec(), repo).await.unwrap(), []);
    }
    let ended = end(Some(&losses.seen)).await.unwrap();
    assert_eq!(ended.run.code, Some(0), "{:?}", ended.run);
    for (text, at) in own {
        let is_named = losses.files.iter().any(|file| file.path == *at)
            || losses.commits.iter().any(|commit| commit.subject.as_deref() == Some(at));
        assert!(is_named || is_there(repo, text), "{text} of {at} went without a word: {losses:?}");
    }
    let copies = kept(&exec(), repo).await.unwrap();
    assert_eq!(copies.first().map(|copy| &copy.id), ended.kept.as_ref());
    if !own.is_empty() {
        let to = repo.with_file_name("brought back");
        let back = bring_back(&exec(), repo, &ended.kept.unwrap(), &to).await.unwrap();
        for (text, at) in own {
            let is_committed = |branch: &String| run(repo, &["grep", "-q", "-F", text, branch]).0;
            let is_there = is_in_folder(&to, text) || back.branch.as_ref().is_some_and(is_committed);
            assert!(is_there, "{text} of {at} is not in the copy");
        }
        std::fs::remove_dir_all(to).unwrap();
        back.branch.iter().for_each(|branch| drop(git(repo, &["branch", "-q", "-D", branch])));
    }
    losses
}

fn is_in_folder(folder: &Path, text: &str) -> bool {
    std::fs::read_dir(folder).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            return is_in_folder(&path, text);
        }
        std::fs::read(path).is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(text))
    })
}

#[tokio::test]
async fn new_files_and_changes_from_before_stay() {
    for kind in KINDS {
        for is_solved in [false, true] {
            let world = World::new();
            let repo = &world.repo;
            world.stop(kind);
            git(repo, &[stops::command(kind), "--abort"]);
            let head = git(repo, &["rev-parse", "HEAD"]);
            // A rebase does not begin with such a change.
            let has_change = kind != Rebase;
            if has_change {
                write(repo, "other.txt", "o\nchanged before\n");
            }
            world.stop_again(kind);
            write(repo, "own.txt", "own, and new\n");
            write(repo, "named.txt", "only its name is staged\n");
            git(repo, &["add", "own.txt"]);
            git(repo, &["add", "-N", "named.txt"]);
            write(repo, "untracked.txt", "untracked\n");
            let mut own = vec![("own, and new", "own.txt"), ("only its name", "named.txt")];
            if is_solved {
                write(repo, "a.txt", "both\n");
                git(repo, &["add", "a.txt"]);
                own.push(("both", "a.txt"));
            }
            // Everything is staged, as before a commit.
            if has_change {
                git(repo, &["add", "other.txt"]);
                own.push(("changed before", "other.txt"));
            }
            let what = format!("{kind:?}, solved: {is_solved}");
            let losses = end(repo, kind, Abort, &own).await;
            let expected = if is_solved { vec![("a.txt", Solution)] } else { vec![] };
            assert_eq!((names(&losses), losses.commits.len()), (expected, 0), "{what}");
            // All of it is there, and nothing of the operation is left behind.
            let expected = if has_change { " M other.txt\n" } else { "" };
            let expected = format!("{expected}?? named.txt\n?? own.txt\n?? untracked.txt");
            assert_eq!(git(repo, &["status", "--short"]), expected, "{what}");
            assert_eq!(git(repo, &["rev-parse", "HEAD"]), head);
            assert_eq!(gud_git::stopped(&exec(), repo).await.unwrap(), None);
        }
    }
}

/// Only taking a whole side is no work of somebody: it is still in a commit.
#[tokio::test]
async fn a_side_that_was_taken_is_not_named() {
    for kind in KINDS {
        for strategy in [gud_git::ResolveStrategy::Ours, gud_git::ResolveStrategy::Theirs] {
            let world = World::new();
            world.stop(kind);
            gud_git::resolve_conflict(&exec(), &world.repo, "a.txt", strategy).await.unwrap();
            assert!(loses(&exec(), &world.repo, kind, Abort).await.unwrap().is_nothing());
        }
    }
}

/// A conflict that somebody has begun to solve in the folder.
#[tokio::test]
async fn a_solution_that_is_not_staged_is_named_too() {
    for kind in KINDS {
        let world = World::new();
        world.stop(kind);
        write(&world.repo, "a.txt", "half of a solution\n");
        let losses = end(&world.repo, kind, Abort, &[("half of a solution", "a.txt")]).await;
        assert_eq!(names(&losses), [("a.txt", Solution)]);
    }
}

#[tokio::test]
async fn a_file_of_the_operation_that_was_changed_further_is_named() {
    for kind in KINDS {
        for has_note in [true, false] {
            let world = World::new();
            let repo = &world.repo;
            world.stop(kind);
            if !has_note {
                // An older Git does not note what it has written.
                std::fs::remove_file(repo.join(".git/AUTO_MERGE")).unwrap();
            }
            write(repo, "clean.txt", "changed further\n");
            write(repo, "own.txt", "own, and new\n");
            git(repo, &["add", "clean.txt", "own.txt"]);
            let own = [("changed further", "clean.txt"), ("own, and new", "own.txt")];
            let losses = end(repo, kind, Abort, &own).await;
            let mut expected = vec![("clean.txt", Changed)];
            if !has_note {
                // Nobody can tell whether this is what Git wrote.
                expected.insert(0, ("a.txt", Solution));
            }
            assert_eq!(names(&losses), expected, "{kind:?}");
            assert_eq!(git(repo, &["status", "--short"]), "?? own.txt");
        }
    }
}

/// Git notes nothing here either, and has two others to compare with.
#[tokio::test]
async fn a_merge_of_several_branches_names_what_nobody_can_tell() {
    let world = World::new();
    let repo = &world.repo;
    world.stop_with_several();
    write(repo, "one", "changed further\n");
    write(repo, "own.txt", "own, and new\n");
    git(repo, &["add", "one", "own.txt"]);
    let own = [("changed further", "one"), ("own, and new", "own.txt")];
    let losses = end(repo, Merge, Abort, &own).await;
    assert_eq!(names(&losses), [("b.txt", Solution), ("one", Changed)]);
    assert_eq!(git(repo, &["status", "--short"]), "?? own.txt");
}

/// The index can have the only copy: the file is gone, or has other text by now.
#[tokio::test]
async fn what_is_only_in_the_index_is_named() {
    for kind in KINDS {
        for how in [Abort, Skip] {
            if how == Skip && !matches!(kind, CherryPick | Revert) {
                continue;
            }
            let world = World::new();
            let repo = &world.repo;
            world.stop(kind);
            write(repo, "mine.txt", "only staged\n");
            write(repo, "other.txt", "staged change\n");
            git(repo, &["add", "mine.txt", "other.txt"]);
            std::fs::remove_file(repo.join("mine.txt")).unwrap();
            std::fs::remove_file(repo.join("other.txt")).unwrap();
            let own = [("only staged", "mine.txt"), ("staged change", "other.txt")];
            let losses = end(repo, kind, how, &own).await;
            assert_eq!(names(&losses), [("mine.txt", Staged), ("other.txt", Staged)]);
        }
    }
}

/// Git refuses this itself, and taking own files out of the index first must not
/// take that away. After a rebase it does not refuse.
#[tokio::test]
async fn a_file_that_is_staged_and_changed_again_is_not_lost() {
    for (file, kind) in ["other.txt", "mine.txt"].into_iter().flat_map(|file| KINDS.map(|kind| (file, kind)))
    {
        let world = World::new();
        let repo = &world.repo;
        world.stop(kind);
        write(repo, file, "the staged one\n");
        write(repo, "more.txt", "more\n");
        git(repo, &["add", file, "more.txt"]);
        write(repo, file, "a later one\n");
        if kind == Rebase {
            let own = [("the staged one", file), ("a later one", file), ("more", "more.txt")];
            assert_eq!(names(&end(repo, kind, Abort, &own).await).len(), 1);
            continue;
        }
        let before = state(repo);
        let losses = loses(&exec(), repo, kind, Abort).await.unwrap();
        assert!(losses.is_nothing(), "{losses:?}");
        let ended = abort(&exec(), repo, kind, None).await.unwrap();
        assert!(ended.run.code != Some(0) && ended.run.stderr.contains(file), "{:?}", ended.run);
        assert_eq!(state(repo), before, "the others are staged again");
        // The same with the command that asks nothing.
        if kind == CherryPick {
            let ended = gud_git::cherry_pick_abort(&exec(), repo).await.unwrap();
            assert!(ended.run.code != Some(0));
            assert_eq!(state(repo), before);
        }
    }
}

/// What was taken out of the index goes back when Git then refuses, with
/// deletions, modes and files of which only the name is staged.
#[tokio::test]
async fn an_ending_that_git_refuses_changes_nothing() {
    for kind in [Merge, Revert, CherryPick] {
        let world = World::new();
        let repo = &world.repo;
        world.stop(kind);
        write(repo, "clean.txt", "changed, not staged\n");
        write(repo, "own [1].txt", "own\n");
        write(repo, "named.txt", "name\n");
        git(repo, &["add", "own [1].txt"]);
        git(repo, &["update-index", "--chmod=+x", "own [1].txt"]);
        git(repo, &["add", "-N", "named.txt"]);
        git(repo, &["rm", "-q", "other.txt"]);
        // With the flags that somebody has given them.
        write(repo, "hidden.txt", "hidden\n");
        write(repo, "skipped.txt", "skipped\n");
        git(repo, &["add", "hidden.txt", "skipped.txt"]);
        git(repo, &["update-index", "--assume-unchanged", "hidden.txt"]);
        git(repo, &["update-index", "--skip-worktree", "skipped.txt"]);
        let before = state(repo);
        // A new file does not keep its mode on Windows, so that is named.
        let losses = loses(&exec(), repo, kind, Abort).await.unwrap();
        assert_eq!(losses.files.len(), usize::from(cfg!(windows)), "{losses:?}");
        let ended = abort(&exec(), repo, kind, Some(&losses.seen)).await.unwrap();
        assert!(ended.run.code != Some(0) && ended.run.stderr.contains("clean.txt"), "{:?}", ended.run);
        assert_eq!(state(repo), before);
    }
}

/// `edit` stops after the commit, and Git leaves no note of what it wrote.
#[tokio::test]
async fn work_at_an_edit_stop_is_named() {
    for is_staged in [false, true] {
        let world = World::new();
        let repo = &world.repo;
        world.topic();
        world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
        write(repo, "f.txt", "amended\n");
        write(repo, "other.txt", "changed\n");
        if is_staged {
            git(repo, &["add", "f.txt", "other.txt"]);
        }
        let own = [("amended", "f.txt"), ("changed", "other.txt")];
        let losses = end(repo, Rebase, Abort, &own).await;
        assert_eq!(names(&losses), [("f.txt", Changed), ("other.txt", Changed)]);
        assert_eq!(losses.commits, [], "the commit so far is only a copy");
    }
}

/// The branch has a file of that name, so an own new one cannot stay there.
#[tokio::test]
async fn a_new_file_where_the_rebase_goes_back_to_another_is_named() {
    let world = World::new();
    let repo = &world.repo;
    world.topic();
    world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
    write(repo, "h.txt", "own, and new\n");
    git(repo, &["add", "h.txt"]);
    let losses = end(repo, Rebase, Abort, &[("own, and new", "h.txt")]).await;
    assert_eq!(names(&losses), [("h.txt", Changed)]);
    assert_eq!(read(repo, "h.txt").as_deref(), Some("h\n"));
}

/// The record of a solved conflict stays in the index after its commit.
#[tokio::test]
async fn new_work_in_a_file_that_was_in_conflict_before_is_named() {
    for step in ["break", "exec false"] {
        for is_staged in [false, true] {
            let world = World::new();
            let repo = &world.repo;
            git(repo, &["checkout", "-q", "feature"]);
            world.rebase_with(&format!("pick {}\n{step}\n", world.feature));
            write(repo, "a.txt", "solved\n");
            git(repo, &["add", "a.txt"]);
            run(repo, &["rebase", "--continue"]);
            assert!(git(repo, &["ls-files", "--resolve-undo"]).contains("a.txt"));
            write(repo, "a.txt", "new work\n");
            if is_staged {
                git(repo, &["add", "a.txt"]);
            }
            let own = [("new work", "a.txt"), ("solved", "Change it all")];
            let losses = end(repo, Rebase, Abort, &own).await;
            assert_eq!(names(&losses), [("a.txt", Changed)]);
            assert_eq!(losses.commits.len(), 1, "a conflict was solved in it");
        }
    }
}

/// Git does not count a file as precious when it is ignored.
#[tokio::test]
async fn an_ignored_file_in_the_way_is_named() {
    for kind in [Merge, CherryPick, Revert] {
        let world = World::new();
        let repo = &world.repo;
        world.stop(kind);
        // The operation has deleted this one.
        let gone = if kind == Revert { "new.txt" } else { "gone.txt" };
        std::fs::write(repo.join(".git/info/exclude"), format!("{gone}\nfolder.txt\n")).unwrap();
        write(repo, gone, "mine, and ignored\n");
        // A folder where a file goes, and one that Git leaves alone.
        for file in ["clean.txt", "other.txt"] {
            git(repo, &["rm", "-q", "-f", "--cached", file]);
            std::fs::remove_file(repo.join(file)).unwrap();
            write(repo, &format!("{file}/folder.txt"), &format!("in {file}\n"));
        }
        let own = [("mine, and ignored", gone), ("in clean.txt", "clean.txt/folder.txt")];
        let mut losses = names(&end(repo, kind, Abort, &own).await)
            .into_iter()
            .map(|(at, work)| (at.to_owned(), work))
            .collect::<Vec<_>>();
        losses.retain(|(_, work)| *work != Deleted);
        assert_eq!(losses, [("clean.txt/folder.txt".into(), InTheWay), (gone.to_owned(), InTheWay)]);
        // This one stays, so the copy does not need it: it could have a password.
        assert_eq!(read(repo, "other.txt/folder.txt").as_deref(), Some("in other.txt\n"));
        let copy = &kept(&exec(), repo).await.unwrap()[0];
        assert!(!copy.files.contains(&"other.txt/folder.txt".to_owned()));
    }
}

/// One that is not ignored is safe: Git refuses.
#[tokio::test]
async fn an_untracked_file_in_the_way_is_left_to_git() {
    let world = World::new();
    world.stop(Merge);
    write(&world.repo, "gone.txt", "mine\n");
    let ended = abort(&exec(), &world.repo, Merge, None).await.unwrap();
    assert!(ended.run.stderr.contains("Untracked working tree file 'gone.txt'"), "{:?}", ended.run);
    assert_eq!(read(&world.repo, "gone.txt").as_deref(), Some("mine\n"));
}

#[tokio::test]
async fn own_commits_are_named() {
    let world = World::new();
    let repo = &world.repo;
    world.topic();
    world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
    commit(repo, &[("extra.txt", "committed meanwhile\n")], "An own one");
    let losses = end(repo, Rebase, Abort, &[("committed meanwhile", "An own one")]).await;
    assert_eq!((losses.files.len(), losses.commits.len()), (0, 1));

    // Only its message was changed.
    let world = World::new();
    let repo = &world.repo;
    world.topic();
    world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
    git(repo, &["commit", "-q", "--amend", "-m", "Better words"]);
    let losses = end(repo, Rebase, Abort, &[]).await;
    assert_eq!(losses.commits.len(), 1);

    // It is on another branch as well, so it stays.
    let world = World::new();
    let repo = &world.repo;
    world.topic();
    world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
    commit(repo, &[("extra.txt", "committed meanwhile\n")], "An own one");
    git(repo, &["branch", "saved"]);
    assert!(loses(&exec(), repo, Rebase, Abort).await.unwrap().is_nothing());
}

/// It was there before, and the rebase has only put something on top of it.
#[tokio::test]
async fn a_commit_without_a_branch_that_was_rebased_onto_is_no_own_one() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "--detach", "main"]);
    let loose = commit(repo, &[("b.txt", "loose\n")], "Without a branch");
    git(repo, &["checkout", "-q", "feature"]);
    assert!(!run(repo, &["rebase", &loose]).0);
    assert!(loses(&exec(), repo, Rebase, Abort).await.unwrap().is_nothing());
}

/// On Windows a file in the folder does not say that it is a program.
#[tokio::test]
async fn a_program_that_nobody_has_touched_is_not_named() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["config", "core.fileMode", "false"]);
    git(repo, &["checkout", "-q", "feature"]);
    git(repo, &["update-index", "--chmod=+x", "a.txt"]);
    git(repo, &["commit", "-q", "-m", "It is a program"]);
    git(repo, &["checkout", "-q", "main"]);
    world.stop(Merge);
    assert!(git(repo, &["ls-files", "-u"]).contains("\n100755 "));
    let losses = loses(&exec(), &world.repo, Merge, Abort).await.unwrap();
    assert!(losses.is_nothing(), "{losses:?}");
}

/// Two picks that both have a conflict in `a.txt`.
fn two_picks(world: &World) {
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "-b", "source", "main~1"]);
    commit(repo, &[("a.txt", "one\n"), ("b.txt", "picked\n")], "First");
    commit(repo, &[("a.txt", "two\n")], "Second");
    git(repo, &["checkout", "-q", "main"]);
    assert!(!run(repo, &["cherry-pick", "source~1", "source"]).0);
}

#[tokio::test]
async fn picks_of_a_series_that_are_done_are_named() {
    let world = World::new();
    let repo = &world.repo;
    two_picks(&world);
    let before = git(repo, &["rev-parse", "main"]);
    write(repo, "a.txt", "solved with care\n");
    git(repo, &["add", "a.txt"]);
    go_on(&exec(), repo, CherryPick).await.unwrap();
    // To leave out the second one does not touch the first.
    let losses = loses(&exec(), repo, CherryPick, Skip).await.unwrap();
    assert!(losses.is_nothing(), "{losses:?}");
    // This one is of the first pick, so it cannot stay without it.
    write(repo, "b.txt", "changed\n");
    git(repo, &["add", "b.txt"]);
    let own = [("solved with care", "First"), ("changed", "b.txt")];
    let losses = end(repo, CherryPick, Abort, &own).await;
    assert_eq!((names(&losses), losses.commits.len()), (vec![("b.txt", Changed)], 1));
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), before);
}

/// Git only warns then, does nothing and says it went well.
#[tokio::test]
async fn aborting_a_series_after_a_commit_by_hand_goes_back_to_its_start() {
    let world = World::new();
    let repo = &world.repo;
    two_picks(&world);
    let before = git(repo, &["rev-parse", "main"]);
    write(repo, "a.txt", "by hand\n");
    write(repo, "own.txt", "own\n");
    git(repo, &["add", "a.txt"]);
    git(repo, &["commit", "-q", "-m", "By hand"]);
    git(repo, &["add", "own.txt"]);
    let own = [("by hand", "By hand"), ("own", "own.txt")];
    let losses = end(repo, CherryPick, Abort, &own).await;
    assert_eq!((names(&losses), losses.commits.len()), (vec![], 1));
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), before);
    assert_eq!(git(repo, &["status", "--short"]), "?? own.txt");
    assert_eq!(gud_git::stopped(&exec(), repo).await.unwrap(), None);
}

/// The place to go back to is on another branch then, and this one must not go
/// there.
#[tokio::test]
async fn aborting_a_series_on_another_branch_leaves_that_branch() {
    let world = World::new();
    let repo = &world.repo;
    two_picks(&world);
    write(repo, "a.txt", "by hand\n");
    git(repo, &["add", "a.txt"]);
    git(repo, &["commit", "-q", "-m", "By hand"]);
    git(repo, &["checkout", "-q", "feature"]);
    let losses = end(repo, CherryPick, Abort, &[]).await;
    assert!(losses.is_nothing(), "{losses:?}");
    assert_eq!(git(repo, &["rev-parse", "feature"]), world.feature);
    assert_eq!(git(repo, &["log", "-1", "--format=%s", "main"]), "By hand");
    assert_eq!(gud_git::stopped(&exec(), repo).await.unwrap(), None);
}

/// The next commit stops then. That is no refusal, and what is in the index is
/// of that one.
#[tokio::test]
async fn skipping_to_the_next_conflict_leaves_own_files_unstaged() {
    let world = World::new();
    let repo = &world.repo;
    two_picks(&world);
    write(repo, "own.txt", "own\n");
    git(repo, &["add", "own.txt"]);
    let first = gud_git::stopped(&exec(), repo).await.unwrap().unwrap();
    let ended = skip(&exec(), repo, CherryPick, None).await.unwrap();
    assert_ne!(ended.run.code, Some(0));
    let second = gud_git::stopped(&exec(), repo).await.unwrap().unwrap();
    assert_ne!(first.oid, second.oid);
    assert_eq!(git(repo, &["status", "--short"]), "UU a.txt\n?? own.txt");
}

/// `git status` says nothing about these.
#[tokio::test]
async fn a_change_that_git_was_told_not_to_see_is_named() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Rebase);
    git(repo, &["update-index", "--assume-unchanged", "clean.txt", "other.txt"]);
    write(repo, "clean.txt", "hidden\n");
    let losses = end(repo, Rebase, Abort, &[("hidden", "clean.txt")]).await;
    assert_eq!(names(&losses), [("clean.txt", Changed)]);
}

/// Two picks, and only the first one has a conflict.
fn a_late_pick(world: &World) {
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "-b", "source", "main~1"]);
    commit(repo, &[("a.txt", "one\n"), ("b.txt", "picked\n")], "First");
    let late = [("late.txt", "late\n"), ("same.txt", "same\n"), ("ignored.txt", "late\n")];
    commit(repo, &late, "Second");
    git(repo, &["checkout", "-q", "main"]);
    assert!(!run(repo, &["cherry-pick", "source~1", "source"]).0);
}

/// Git tells by size and time whether a hidden file was changed, and does not look
/// into it. So it refuses to replace one, but not always.
#[tokio::test]
async fn a_hidden_change_that_git_cannot_see_is_named() {
    for (flag, how) in [("--skip-worktree", Skip), ("--assume-unchanged", Skip), ("--skip-worktree", Abort)] {
        let world = World::new();
        let repo = &world.repo;
        a_late_pick(&world);
        git(repo, &["update-index", flag, "b.txt"]);
        let file = std::fs::File::options().write(true).open(repo.join("b.txt")).unwrap();
        let time = file.metadata().unwrap().modified().unwrap();
        std::io::Write::write_all(&mut &file, b"hidden").unwrap();
        file.set_modified(time).unwrap();
        drop(file);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        // It notes the new time of this one, and the index is newer than `b.txt` then.
        let text = read(repo, "other.txt").unwrap();
        write(repo, "other.txt", &text);
        git(repo, &["status"]);
        let losses = end(repo, CherryPick, how, &[("hidden", "b.txt")]).await;
        assert!(names(&losses).contains(&("b.txt", Changed)), "{flag} {how:?}: {losses:?}");
    }
}

/// To leave one out is to go on with the others.
#[tokio::test]
async fn an_ignored_file_that_the_next_pick_would_write_is_named() {
    let world = World::new();
    let repo = &world.repo;
    a_late_pick(&world);
    std::fs::write(repo.join(".git/info/exclude"), "late.txt\nsame.txt\nfree.txt\n").unwrap();
    for (file, text) in [("late.txt", "own late\n"), ("same.txt", "same\n"), ("free.txt", "free\n")] {
        write(repo, file, text);
    }
    // Going back does not get there.
    assert_eq!(names(&loses(&exec(), repo, CherryPick, Abort).await.unwrap()), []);
    // It is staged, and only the folder has it when it is not staged any more.
    git(repo, &["add", "-f", "late.txt"]);
    for _ in 0..2 {
        let losses = loses(&exec(), repo, CherryPick, Skip).await.unwrap();
        assert_eq!(names(&losses), [("late.txt", InTheWay)]);
        git(repo, &["rm", "-q", "--cached", "--ignore-unmatch", "late.txt"]);
    }
    let losses = end(repo, CherryPick, Skip, &[("own late", "late.txt")]).await;
    assert_eq!(names(&losses), [("late.txt", InTheWay)]);
    assert_eq!(
        (read(repo, "late.txt").as_deref(), read(repo, "free.txt").as_deref()),
        (Some("late\n"), Some("free\n"))
    );
}

/// With this setting, a reset goes into submodules and takes changes there.
#[tokio::test]
async fn changes_in_a_submodule_stay() {
    for kind in KINDS {
        let world = World::with(add_module);
        let repo = &world.repo;
        world.stop(kind);
        git(repo, &["config", "submodule.recurse", "true"]);
        write(repo, "sub/s.txt", "changed in there\n");
        end(repo, kind, Abort, &[]).await;
        assert_eq!(read(repo, "sub/s.txt").as_deref(), Some("changed in there\n"), "{kind:?}");
    }
}

/// Git can be told to say nothing about a submodule, and this is a change.
#[tokio::test]
async fn another_commit_of_a_submodule_that_was_staged_is_not_lost() {
    for kind in KINDS {
        let world = World::with(add_module);
        let repo = &world.repo;
        world.stop(kind);
        git(repo, &["config", "submodule.sub.ignore", "all"]);
        let module = repo.join("sub");
        let oid = commit(&module, &[("s.txt", "more\n")], "more");
        git(repo, &["update-index", "sub"]);
        assert!(git(repo, &["ls-files", "-s", "sub"]).contains(&oid));
        let losses = end(repo, kind, Abort, &[]).await;
        // Its folder stays there, but nobody would see what was staged.
        let expected = if kind == Rebase { vec![("sub", Changed)] } else { vec![] };
        assert_eq!(names(&losses), expected, "{kind:?}");
        assert_eq!(git(&module, &["rev-parse", "HEAD"]), oid);
    }
}

/// Two things were done with it, as with a file that is staged and changed again.
#[tokio::test]
async fn a_submodule_that_went_on_after_it_was_staged_stays_staged() {
    let world = World::with(add_module);
    let repo = &world.repo;
    world.stop(Merge);
    git(repo, &["config", "submodule.sub.ignore", "all"]);
    commit(&repo.join("sub"), &[("s.txt", "more\n")], "more");
    git(repo, &["update-index", "sub"]);
    let before = git(repo, &["ls-files", "-s"]);
    commit(&repo.join("sub"), &[("s.txt", "even more\n")], "even more");
    let losses = loses(&exec(), repo, Merge, Abort).await.unwrap();
    let ended = abort(&exec(), repo, Merge, Some(&losses.seen)).await.unwrap();
    let is_named = losses.files.iter().any(|file| file.path == "sub");
    let is_same = ended.run.code != Some(0) && git(repo, &["ls-files", "-s"]) == before;
    assert!(is_named || is_same, "{losses:?} {:?}", ended.run);
}

fn add_module(repo: &Path) {
    let module = repo.with_file_name("module");
    std::fs::create_dir(&module).unwrap();
    git(&module, &["init", "-q"]);
    set_user(&module);
    commit(&module, &[("s.txt", "s\n")], "s");
    let args = ["-c", "protocol.file.allow=always", "submodule", "--quiet", "add"];
    git(repo, &[&args[..], &[&module.to_string_lossy(), "sub"]].concat());
    set_user(&repo.join("sub"));
}

fn set_user(repo: &Path) {
    git(repo, &["config", "user.name", "Test"]);
    git(repo, &["config", "user.email", "test@test.invalid"]);
}

#[tokio::test]
async fn what_autostash_put_away_comes_back() {
    for kind in [Merge, Rebase] {
        let world = World::new();
        let repo = &world.repo;
        if kind == Rebase {
            git(repo, &["checkout", "-q", "feature"]);
        }
        write(repo, "other.txt", "changed before\n");
        let onto = if kind == Rebase { "main" } else { "feature" };
        assert!(!run(repo, &[stops::command(kind), "--autostash", onto]).0);
        assert_eq!(read(repo, "other.txt").as_deref(), Some("o\n"));
        end(repo, kind, Abort, &[]).await;
        assert_eq!(read(repo, "other.txt").as_deref(), Some("changed before\n"), "{kind:?}");
    }
}

/// Consent is for what was shown. A name alone would also cover what came later.
#[tokio::test]
async fn what_changed_since_the_question_has_to_be_asked_again() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    write(repo, "a.txt", "first try\n");
    let shown = loses(&exec(), repo, Merge, Abort).await.unwrap();
    write(repo, "a.txt", "hours of work\n");
    let error = abort(&exec(), repo, Merge, Some(&shown.seen)).await.unwrap_err().to_string();
    assert!(error.contains("a.txt"), "{error}");
    // And for this way to end it.
    let world = World::new();
    world.stop(CherryPick);
    write(&world.repo, "a.txt", "first try\n");
    let shown = loses(&exec(), &world.repo, CherryPick, Skip).await.unwrap();
    assert!(abort(&exec(), &world.repo, CherryPick, Some(&shown.seen)).await.is_err());
}

#[tokio::test]
async fn something_else_that_waits_by_now_is_not_ended() {
    let world = World::new();
    world.stop(Merge);
    for kind in [CherryPick, Rebase] {
        for error in [
            abort(&exec(), &world.repo, kind, None).await.unwrap_err(),
            go_on(&exec(), &world.repo, kind).await.unwrap_err(),
        ] {
            assert!(error.to_string().contains("a merge is in progress"), "{error}");
        }
    }
    end(&world.repo, Merge, Abort, &[]).await;
    let ended = abort(&exec(), &world.repo, Merge, None).await.unwrap();
    assert!(ended.run.stderr.contains("no merge to abort"), "{:?}", ended.run);
}

/// The commands of now have no question. Nothing is lost for good with them.
#[tokio::test]
async fn aborting_without_a_question_keeps_a_copy() {
    for kind in [CherryPick, Rebase] {
        let world = World::new();
        let repo = &world.repo;
        world.stop(kind);
        write(repo, "own.txt", "own, and new\n");
        write(repo, "clean.txt", "changed further\n");
        write(repo, "a.txt", "a solution\n");
        git(repo, &["add", "own.txt", "clean.txt"]);
        let ended = match kind {
            Rebase => gud_git::rebase_abort(&exec(), repo).await.unwrap(),
            _ => gud_git::cherry_pick_abort(&exec(), repo).await.unwrap(),
        };
        assert_eq!(ended.run.code, Some(0), "{:?}", ended.run);
        assert_eq!(read(repo, "own.txt").as_deref(), Some("own, and new\n"));
        let to = repo.with_file_name("back");
        bring_back(&exec(), repo, &ended.kept.unwrap(), &to).await.unwrap();
        assert!(["changed further", "a solution", "own, and new"].iter().all(|text| is_in_folder(&to, text)));
    }
}

/// Windows has no such names, but a commit from elsewhere can.
#[tokio::test]
async fn a_name_that_is_not_utf8_is_named_as_well_as_it_goes() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    let oid = git(repo, &["hash-object", "-w", "a.txt"]);
    let entry = [format!("100644 {oid} 0\tcaf").as_bytes(), b"\xe9.txt\0"].concat();
    run_with(repo, &["update-index", "-z", "--index-info"], &entry);
    let losses = loses(&exec(), repo, Merge, Abort).await.unwrap();
    assert_eq!(names(&losses), [("caf\u{fffd}.txt", Staged)]);
    let ended = abort(&exec(), repo, Merge, Some(&losses.seen)).await.unwrap();
    assert_eq!(ended.run.code, Some(0));
    assert_eq!(
        kept(&exec(), repo).await.unwrap()[0].files,
        ["a.txt", "caf\u{fffd}.txt", "clean.txt", "new.txt"]
    );
}

// ---- somebody who does anything ----

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end.max(1) as u64) as usize
    }
}

const FILES: [&str; 12] = [
    "a.txt",
    "clean.txt",
    "gone.txt",
    "new.txt",
    "other.txt",
    "b.txt",
    "mine [1].txt",
    "ignored.txt",
    "dir/é.txt",
    // A filter takes some lines out of this one, and `lib` is a file on one side.
    "x.nb",
    "lib/in.txt",
    "lib/deep/x.txt",
];

/// What somebody has made: a text that is nowhere else, and the file it is in.
type Texts = BTreeMap<String, String>;

/// Does something somebody could do while an operation waits, or ends.
fn do_something(random: &mut Random, repo: &Path, count: usize, own: &mut Texts) -> String {
    let file = FILES[random.below(FILES.len())];
    let text = format!("own-{count}-");
    let can_have = |file: &str| {
        !repo.join(file).is_dir() && !file.match_indices('/').any(|(at, _)| repo.join(&file[..at]).is_file())
    };
    // What of Git's commands does not work here says so, and nothing happened.
    match random.below(17) {
        0..=4 => {
            if !can_have(file) {
                return "nothing".into();
            }
            let before = read(repo, file).filter(|_| random.below(2) == 0).unwrap_or_default();
            let line = if file == "x.nb" { "output " } else { "" };
            write(repo, file, &format!("{before}{line}{text}\n"));
            own.insert(text, file.into());
            format!("write {file}")
        }
        5..=7 => format!("add {file}: {}", run(repo, &["add", "-f", "--", file]).0),
        8 => format!("name {file}: {}", run(repo, &["add", "-f", "-N", "--", file]).0),
        9 => format!("rm --cached {file}: {}", run(repo, &["rm", "-q", "-f", "--cached", "--", file]).0),
        10 => {
            // Whoever deletes a file knows that it is gone.
            if let Some(gone) = read(repo, file) {
                let is_staged = |text: &String| run(repo, &["grep", "-q", "--cached", "-F", text]).0;
                own.retain(|text, at| at != file || !gone.contains(text.as_str()) || is_staged(text));
                std::fs::remove_file(repo.join(file)).unwrap();
            }
            format!("delete {file}")
        }
        11 => format!("hide {file}: {}", run(repo, &["update-index", "--assume-unchanged", "--", file]).0),
        12 => format!("skip {file}: {}", run(repo, &["update-index", "--skip-worktree", "--", file]).0),
        13 => {
            if !can_have(file) {
                return "nothing".into();
            }
            write(repo, file, &format!("{text}{}\n", "x".repeat(17 * 1024 * 1024)));
            own.insert(text, file.into());
            format!("write {file}, large")
        }
        14 => {
            // A repository of its own where a file can come back.
            let folder = ["lib/inner", "lib", "dir"][random.below(3)];
            let has_file = |part: &str| repo.join(part).is_file();
            let is_free = !folder.split('/').next().is_some_and(has_file) && !has_file(folder);
            if !is_free || repo.join(folder).join(".git").exists() {
                return "nothing".into();
            }
            std::fs::create_dir_all(repo.join(folder)).unwrap();
            git(repo, &["init", "-q", folder]);
            write(repo, &format!("{folder}/.git/{text}.txt"), &format!("{text}\n"));
            own.insert(text, format!("{folder}/.git"));
            format!("init {folder}")
        }
        15 => {
            // Windows needs to be told that this is only a name.
            let name = ["aux", "con.txt", "end.", "git~1", ".gitmodules"][random.below(5)];
            // `git~1` is what Windows calls a `.git` that is there.
            if !can_have("lib/x") || repo.join("lib/.git").exists() {
                return "nothing".into();
            }
            std::fs::create_dir_all(repo.join("lib")).unwrap();
            std::fs::write(repo.join("lib").canonicalize().unwrap().join(name), format!("{text}\n")).unwrap();
            own.insert(text, format!("lib/{name}"));
            format!("write lib/{name}")
        }
        _ => {
            let is_committed = run(repo, &["commit", "-q", "-m", &text]).0;
            format!("commit {text}: {is_committed}")
        }
    }
}

/// While an ending runs its commands, something is done right before one of them.
/// Gives what it was.
#[cfg(windows)]
fn meanwhile<T>(
    repo: &Path,
    before: &str,
    what: impl FnOnce() -> T + Send,
    ends: impl FnOnce(GitExecutor, &std::sync::atomic::AtomicBool) + Send,
) -> Option<T>
where
    T: Send,
{
    use std::sync::atomic::{AtomicBool, Ordering};
    let [stops, goes_on] = ["stops", "goes on"].map(|name| repo.with_file_name(name));
    let script = format!(
        "@echo off\r\necho %* | findstr /c:\"{before}\" >nul || goto run\r\n\
         if exist \"{0}\" goto run\r\necho x>\"{0}\"\r\n\
         :wait\r\nif not exist \"{1}\" goto wait\r\n:run",
        stops.display(),
        goes_on.display()
    );
    let exec = stops::odd_git(repo, &script);
    let is_over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let somebody = scope.spawn(|| {
            while !stops.exists() {
                if is_over.load(Ordering::SeqCst) {
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let done = what();
            std::fs::write(&goes_on, "").unwrap();
            Some(done)
        });
        ends(exec, &is_over);
        is_over.store(true, Ordering::SeqCst);
        somebody.join().unwrap()
    })
}

/// The commands before the last look at everything. What is done in the short time
/// after that can be lost, as `ending.rs` says.
#[cfg(windows)]
const COMMANDS: [&str; 13] = [
    "rev-parse HEAD",
    "status",
    "ls-files -v",
    "diff-tree",
    "hash-object",
    "check-attr",
    "check-ignore",
    "fast-import",
    "write-tree",
    "ls-tree",
    "update-ref",
    "update-index -z --index-info",
    "--refresh",
];

fn random_world(random: &mut Random) -> (World, StoppedKind) {
    let world = World::with(|repo| {
        write(repo, ".gitattributes", "*.nb filter=strip\n");
        write(repo, "x.nb", "code\n");
        write(repo, "lib", "a file\n");
        git(repo, &["config", "filter.strip.clean", "sed /^output/d"]);
        git(repo, &["config", "core.compression", "0"]);
    });
    let repo = &world.repo;
    // Now a folder can be there, and a file comes back.
    git(repo, &["checkout", "-q", "feature"]);
    write(repo, "x.nb", "code 2\n");
    git(repo, &["rm", "-q", "lib"]);
    git(repo, &["commit", "-q", "-a", "--amend", "-m", "Change it all"]);
    git(repo, &["checkout", "-q", "main"]);
    let ignored = "ignored.txt\ngone.txt\nnew.txt\nlib/\n";
    std::fs::write(repo.join(".git/info/exclude"), ignored).unwrap();
    let kind = match random.below(7) {
        0 => {
            if random.below(2) == 0 {
                two_picks(&world)
            } else {
                a_late_pick(&world)
            }
            CherryPick
        }
        1 => {
            world.topic();
            world.rebase_with("edit topic~2\npick topic~1\npick topic\n");
            Rebase
        }
        2 => {
            // Goes back to a branch that has the file.
            git(repo, &["checkout", "-q", "-b", "own"]);
            assert!(!run(repo, &["rebase", "feature"]).0);
            Rebase
        }
        at => {
            world.stop(KINDS[at - 3]);
            KINDS[at - 3]
        }
    };
    if random.below(4) == 0 {
        let _ = std::fs::remove_file(repo.join(".git/AUTO_MERGE"));
    }
    (world, kind)
}

/// Whether the copy has the text.
fn is_kept(repo: &Path, kept: Option<&String>, text: &str) -> bool {
    kept.is_some_and(|id| run(repo, &["grep", "-q", "-F", text, &format!("refs/gitgud/kept/{id}")]).0)
}

async fn whatever_somebody_does(seed: u64) {
    let mut random = Random((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let (world, kind) = random_world(&mut random);
    let repo = &world.repo;
    let mut own = Texts::new();
    let mut did: Vec<_> =
        (0..1 + random.below(9)).map(|count| do_something(&mut random, repo, count, &mut own)).collect();
    // What was replaced by somebody's own hand is not there to be lost.
    own.retain(|text, _| is_there(repo, text));
    let how = if kind == CherryPick && random.below(3) == 0 { Skip } else { Abort };
    let losses = loses(&exec(), repo, kind, how).await.unwrap();
    let before = state(repo);
    // The commands of now do not ask.
    let is_asked = how == Skip || !matches!(kind, CherryPick | Rebase) || random.below(3) > 0;
    let end = async |exec: &GitExecutor| match how {
        _ if !is_asked && kind == Rebase => gud_git::rebase_abort(exec, repo).await,
        _ if !is_asked => gud_git::cherry_pick_abort(exec, repo).await,
        Abort => abort(exec, repo, kind, Some(&losses.seen)).await,
        Skip => skip(exec, repo, kind, Some(&losses.seen)).await,
    };
    let mut is_disturbed = false;
    #[cfg(windows)]
    let ended = if random.below(3) > 0 {
        let at = COMMANDS[random.below(COMMANDS.len())];
        let mut ended = None;
        let runtime = tokio::runtime::Handle::current();
        let (random, texts) = (&mut random, &mut own);
        let done = tokio::task::block_in_place(|| {
            let what = move || {
                let did: Vec<_> = (0..1 + random.below(3))
                    .map(|count| do_something(random, repo, 100 + count, texts))
                    .collect();
                texts.retain(|text, _| is_there(repo, text));
                did
            };
            meanwhile(repo, at, what, |odd, _| ended = Some(runtime.block_on(end(&odd))))
        });
        is_disturbed = done.is_some();
        did.extend(done.into_iter().flatten().map(|what| format!("before {at}: {what}")));
        ended.unwrap()
    } else {
        end(&exec()).await
    };
    #[cfg(not(windows))]
    let ended = end(&exec()).await;

    let what = format!("run {seed}: {kind:?} {how:?} asked: {is_asked} {did:?}\n{losses:?}\n{ended:?}");
    let unkept: Vec<_> = losses.not_kept.iter().map(|one| &*one.path).collect();
    let is_below = |file: &str, of: &str| {
        file.strip_prefix(of).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let copies = kept(&exec(), repo).await.unwrap();
    let ended = match ended {
        Ok(ended) => ended,
        Err(error) => {
            // A new question, or something that is in no copy and nobody was asked
            // about. Nothing has gone.
            let is_right = is_disturbed || (!is_asked && !unkept.is_empty());
            assert!(is_right, "{error} {what}");
            assert!(is_disturbed || state(repo) == before, "{what}");
            own.keys().for_each(|text| assert!(is_there(repo, text), "{text} is gone: {what}"));
            // Whoever commits a pick has ended it that way.
            let is_committed = |what: &String| what.contains(": commit") && what.ends_with("true");
            let still_waits = gud_git::stopped(&exec(), repo).await.unwrap().is_some();
            assert!(still_waits || did.iter().any(is_committed), "{what}");
            assert_eq!(copies, [], "{what}");
            return;
        }
    };
    assert_eq!(copies.first().map(|copy| &copy.id), ended.kept.as_ref(), "{what}");
    let still = gud_git::stopped(&exec(), repo).await.unwrap();
    if ended.run.code != Some(0) && how == Abort && ended.kept.is_none() && !is_disturbed {
        assert_eq!(state(repo), before, "Git refused, and something is different: {what}");
    }
    assert!(ended.run.code != Some(0) || how == Skip || still.is_none(), "{what}");
    for (text, file) in &own {
        if is_there(repo, text) {
            continue;
        }
        let is_unkept = unkept.iter().any(|path| is_below(file, path));
        let is_named = losses.files.iter().any(|lost| is_below(file, &lost.path))
            || losses
                .commits
                .iter()
                .any(|commit| run(repo, &["grep", "-q", "-F", text, commit.oid.as_ref().unwrap()]).0);
        assert!(is_named || !is_asked, "{text} of {file} went without a word: {what}");
        let is_kept = is_kept(repo, ended.kept.as_ref(), text);
        assert!(is_kept || (is_asked && is_unkept), "{text} of {file} is not in the copy: {what}");
    }
    if let Some(id) = &ended.kept {
        let to = repo.with_file_name("back");
        let back = bring_back(&exec(), repo, id, &to).await.unwrap();
        for (text, file) in own.iter().filter(|(text, _)| is_kept(repo, Some(id), text)) {
            let is_committed =
                |branch: &String| !git(repo, &["log", "--format=%H", "-S", text, branch]).is_empty();
            let is_back = is_in_folder(&to, text) || back.branch.as_ref().is_some_and(is_committed);
            assert!(is_back, "{text} of {file} does not come back: {what}");
        }
    }
}

async fn whatever_somebody_does_meanwhile(part: u64) {
    let of = |name: &str| std::env::var(name).ok().and_then(|value| value.parse().ok());
    let first = part * 1_000_000 + of("FIRST").unwrap_or(0);
    for seed in first..first + of("RUNS").unwrap_or(5) {
        whatever_somebody_does(seed).await;
    }
}

// In parts, as each run takes some seconds.

#[tokio::test(flavor = "multi_thread")]
async fn whatever_somebody_does_meanwhile_nothing_goes_without_a_word_1() {
    whatever_somebody_does_meanwhile(1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whatever_somebody_does_meanwhile_nothing_goes_without_a_word_2() {
    whatever_somebody_does_meanwhile(2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whatever_somebody_does_meanwhile_nothing_goes_without_a_word_3() {
    whatever_somebody_does_meanwhile(3).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whatever_somebody_does_meanwhile_nothing_goes_without_a_word_4() {
    whatever_somebody_does_meanwhile(4).await;
}

#[tokio::test]
async fn an_executor_of_an_interface_works_too() {
    let world = World::new();
    world.stop(Merge);
    write(&world.repo, "a.txt", "mine\n");
    let exec: GitExecutor = exec().for_reading();
    assert_eq!(names(&loses(&exec, &world.repo, Merge, Abort).await.unwrap()), [("a.txt", Solution)]);
}
