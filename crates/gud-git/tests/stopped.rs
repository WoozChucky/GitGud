//! What waits after a conflict, what its sides are called, and how it goes on.
//! How it ends is in `ending.rs`. All with the real Git.

mod stops;

use std::path::Path;

use gud_git::ops::ending::skip;
use gud_git::ops::stopped::go_on;
use gud_git::StoppedKind::{CherryPick, Merge, Rebase, Revert};
use gud_git::{CommitOptions, Named, ResolveStrategy, Stopped};
use stops::{commit, exec, git, run, write, World, KINDS};

async fn stopped(repo: &Path) -> Option<Stopped> {
    gud_git::stopped(&exec(), repo).await.unwrap()
}

async fn solve(repo: &Path, strategy: ResolveStrategy) {
    let run = gud_git::resolve_conflict(&exec(), repo, "a.txt", strategy).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
}

fn ends(run: Result<gud_git::GitRun, gud_git::GitError>) {
    let run = run.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
}

#[tokio::test]
async fn each_stopped_operation_is_known_and_ends() {
    for is_linked in [false, true] {
        for kind in KINDS {
            let mut world = World::new();
            if is_linked {
                let linked = world.repo.with_file_name("linked");
                git(&world.repo, &["checkout", "-q", "--detach"]);
                git(&world.repo, &["worktree", "add", "-q", &linked.to_string_lossy(), "main"]);
                world.repo = linked;
            }
            let repo = &world.repo;
            assert_eq!(stopped(repo).await, None);
            world.stop(kind);
            let found = stopped(repo).await.unwrap();
            assert_eq!((found.kind, found.oid.as_ref()), (kind, Some(&world.feature)));
            assert!(!found.is_empty);
            let title = match kind {
                Merge => "Merge branch 'feature'",
                Revert => "Revert \"Change it all\"",
                CherryPick | Rebase => "Change it all",
            };
            assert_eq!(found.message.lines().next(), Some(title));
            assert!(!found.message.contains('#'), "without Git's remarks: {}", found.message);

            // It does not go on with a conflict, and Git says why.
            let run = go_on(&exec(), repo, kind).await.unwrap();
            assert_ne!(run.code, Some(0));
            assert!(run.stderr.contains("unmerged") || run.stdout.contains("needs merge"), "{run:?}");

            solve(repo, ResolveStrategy::Manual("both\n".into())).await;
            // Only a rebase may ask for a message: a later step can want one.
            let quiet = exec().with_env("GIT_EDITOR", if kind == Rebase { ":" } else { "false" });
            ends(go_on(&quiet, repo, kind).await);
            assert_eq!(stopped(repo).await, None);
            assert_eq!(git(repo, &["log", "-1", "--format=%B"]), found.message);
            assert_eq!(git(repo, &["show", "HEAD:a.txt"]), "both");
            assert_eq!(git(repo, &["status", "--short"]), "");
        }
    }
}

#[tokio::test]
async fn a_repository_with_all_refs_in_tables_is_understood_too() {
    let tmp = tempfile::TempDir::new().unwrap();
    let world = World::fill(tmp, &["--ref-format=reftable"], |_| ());
    world.stop(CherryPick);
    let found = stopped(&world.repo).await.unwrap();
    assert_eq!((found.kind, found.oid.as_ref()), (CherryPick, Some(&world.feature)));
    let status = gud_git::cherry_pick_status(&exec(), &world.repo).await.unwrap();
    assert_eq!((status.in_progress, status.picked_oid.as_ref()), (true, Some(&world.feature)));
}

#[tokio::test]
async fn a_rebase_names_its_sides_the_other_way_round() {
    let name = |named: &Named| (named.branch.clone(), named.subject.clone());
    let of = |branch: Option<&str>, subject: &str| (branch.map(String::from), Some(subject.to_owned()));

    let world = World::new();
    // Another branch at the same commit does not count.
    git(&world.repo, &["branch", "also-main", "main"]);
    world.stop(Rebase);
    let found = stopped(&world.repo).await.unwrap();
    assert_eq!(name(&found.ours), of(Some("main"), "Main goes on"));
    assert_eq!(name(&found.theirs), of(Some("feature"), "Change it all"));
    assert_eq!(found.theirs.oid.as_ref(), Some(&world.feature));

    let world = World::new();
    git(&world.repo, &["branch", "a-first", "feature"]);
    world.stop(Merge);
    let found = stopped(&world.repo).await.unwrap();
    assert_eq!(name(&found.ours), of(Some("main"), "Main goes on"));
    assert_eq!(name(&found.theirs), of(Some("feature"), "Change it all"));

    let world = World::new();
    git(&world.repo, &["checkout", "-q", "--detach"]);
    world.stop(CherryPick);
    let found = stopped(&world.repo).await.unwrap();
    assert_eq!(name(&found.ours), of(None, "Main goes on"));
    assert_eq!(name(&found.theirs), of(None, "Change it all"));
}

#[tokio::test]
async fn a_pick_or_revert_that_became_empty_can_be_skipped() {
    for kind in [CherryPick, Revert] {
        let world = World::new();
        let repo = &world.repo;
        let before = if kind == Revert { "feature" } else { "main" };
        world.stop(kind);
        // Everything as it was before.
        git(repo, &["checkout", "-q", before, "--", "clean.txt"]);
        if kind == CherryPick {
            git(repo, &["checkout", "-q", "main", "--", "gone.txt"]);
            git(repo, &["rm", "-q", "-f", "new.txt"]);
        } else {
            git(repo, &["checkout", "-q", "feature", "--", "new.txt"]);
            git(repo, &["rm", "-q", "-f", "gone.txt"]);
        }
        assert!(!stopped(repo).await.unwrap().is_empty, "a conflict is something");
        solve(repo, ResolveStrategy::Ours).await;
        assert!(stopped(repo).await.unwrap().is_empty, "{kind:?}");
        let run = go_on(&exec(), repo, kind).await.unwrap();
        assert_ne!(run.code, Some(0), "Git does not commit nothing");

        write(repo, "own.txt", "own, and new\n");
        git(repo, &["add", "own.txt"]);
        let head = git(repo, &["rev-parse", "HEAD"]);
        ends(skip(&exec(), repo, kind, None).await.map(|ended| ended.run));
        assert_eq!(stops::read(repo, "own.txt").as_deref(), Some("own, and new\n"), "it is a reset too");
        assert_eq!((stopped(repo).await, git(repo, &["rev-parse", "HEAD"])), (None, head));
    }
    for kind in [Merge, Rebase] {
        assert!(skip(&exec(), &World::new().repo, kind, None).await.is_err());
    }
}

#[tokio::test]
async fn several_picks_wait_for_each_other() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "feature"]);
    commit(repo, &[("later.txt", "later\n")], "Later");
    git(repo, &["checkout", "-q", "main"]);
    let main = git(repo, &["rev-parse", "HEAD"]);
    assert!(!run(repo, &["cherry-pick", "feature~1", "feature"]).0);
    solve(repo, ResolveStrategy::Theirs).await;
    // Committed by hand, so the next one waits and is not there yet.
    git(repo, &["commit", "-q", "-m", "By hand"]);
    let found = stopped(repo).await.unwrap();
    assert_eq!((found.kind, found.oid, found.is_empty), (CherryPick, None, true));
    ends(go_on(&exec(), repo, CherryPick).await);
    assert_eq!(git(repo, &["log", "--format=%s", &format!("{main}..")]), "Later\nBy hand");
    assert_eq!(stopped(repo).await, None);
}

#[tokio::test]
async fn a_merge_that_took_only_ours_can_be_committed() {
    for by_hand in [false, true] {
        let world = World::new();
        let repo = &world.repo;
        git(repo, &["checkout", "-q", "feature"]);
        git(repo, &["checkout", "-q", "main", "--", "clean.txt", "gone.txt"]);
        git(repo, &["rm", "-q", "-f", "new.txt"]);
        commit(repo, &[("a.txt", "feature\n")], "Only one file is left");
        git(repo, &["checkout", "-q", "main"]);
        world.stop(Merge);
        solve(repo, ResolveStrategy::Ours).await;
        let found = stopped(repo).await.unwrap();
        assert!(found.is_empty);
        if by_hand {
            ends(gud_git::commit(&exec(), repo, "In my words", &CommitOptions::default()).await);
        } else {
            ends(go_on(&exec(), repo, Merge).await);
        }
        assert_eq!(git(repo, &["log", "-1", "--format=%P"]).split(' ').count(), 2, "it is a merge");
        assert_eq!((git(repo, &["diff", "HEAD^1"]), stopped(repo).await), (String::new(), None));
    }
}

/// Git does not commit only some files of a merge.
#[tokio::test]
async fn a_merge_with_part_of_the_files_staged() {
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    solve(repo, ResolveStrategy::Theirs).await;
    write(repo, "other.txt", "not part of it\n");
    let (worked, words) = run(repo, &["commit", "-m", "x", "--", "a.txt"]);
    assert!(!worked && words.contains("partial commit"), "{words}");
    // All that is staged goes, and what is not stays as it is.
    ends(go_on(&exec(), repo, Merge).await);
    assert_eq!(git(repo, &["diff", "--name-only", "HEAD^1", "HEAD"]), "a.txt\nclean.txt\ngone.txt\nnew.txt");
    assert_eq!(git(repo, &["status", "--short"]), " M other.txt");
}

/// Patches from a mailbox use the folder of a rebase.
#[tokio::test]
async fn applying_mails_is_no_rebase() {
    let world = World::new();
    git(&world.repo, &["format-patch", "-1", "-q", "-o", "../mails", "feature"]);
    let mail = std::fs::read_dir(world.repo.with_file_name("mails")).unwrap().next().unwrap().unwrap().path();
    assert!(!run(&world.repo, &["am", &mail.to_string_lossy()]).0);
    assert!(world.repo.join(".git/rebase-apply").exists());
    assert_eq!(stopped(&world.repo).await, None);
}

fn branches(found: &Stopped) -> (Option<&str>, Option<&str>) {
    (found.ours.branch.as_deref(), found.theirs.branch.as_deref())
}

/// Several branches can be at one commit, and only one of them was meant.
#[tokio::test]
async fn no_other_branch_is_named_in_place_of_the_right_one() {
    // The one that was merged has moved on, and there is another where it was.
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    git(repo, &["branch", "a-first", "feature"]);
    git(repo, &["branch", "-q", "-f", "feature", "main"]);
    assert_eq!(branches(&stopped(repo).await.unwrap()), (Some("main"), Some("feature")));

    let world = World::new();
    let repo = &world.repo;
    world.stop(Rebase);
    git(repo, &["branch", "a-first", "main"]);
    git(repo, &["branch", "-q", "-f", "main", "main~1"]);
    assert_eq!(branches(&stopped(repo).await.unwrap()), (Some("main"), Some("feature")));

    // From a server, where the branch is called as the own one.
    let world = World::new();
    let server = &world.repo;
    let repo = &server.with_file_name("clone");
    git(server, &["clone", "-q", ".", &repo.to_string_lossy()]);
    git(repo, &["config", "core.autocrlf", "false"]);
    git(repo, &["config", "user.name", "Test"]);
    git(repo, &["config", "user.email", "test@test.invalid"]);
    commit(repo, &[("a.txt", "mine\n")], "Mine");
    commit(server, &[("a.txt", "server\n")], "Server");
    git(repo, &["fetch", "-q"]);
    git(repo, &["branch", "--no-track", "a-first", "origin/main"]);
    for (how, kind, expected) in [
        ("--no-rebase", Merge, (Some("main"), Some("origin/main"))),
        ("--rebase", Rebase, (Some("origin/main"), Some("main"))),
    ] {
        assert!(!run(repo, &["pull", how]).0);
        assert_eq!(branches(&stopped(repo).await.unwrap()), expected, "{how}");
        git(repo, &[stops::command(kind), "--abort"]);
    }
}

/// The own branch can be at the commit it is rebased onto. It is the other side.
#[tokio::test]
async fn the_own_branch_is_not_what_it_is_rebased_onto() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "-b", "a-first", "main"]);
    world.rebase_onto(&git(repo, &["rev-parse", "main"]), "break\n");
    assert_eq!(branches(&stopped(repo).await.unwrap()), (Some("main"), Some("a-first")));
}

/// Git merges one branch after the other, so nothing is said for all of it.
#[tokio::test]
async fn a_merge_of_several_branches_has_no_single_other_side() {
    let world = World::new();
    world.stop_with_several();
    let found = stopped(&world.repo).await.unwrap();
    assert_eq!((found.kind, branches(&found)), (Merge, (Some("main"), None)));
    assert_eq!(found.theirs, Named::default());
}

/// A rebase that merges again: the sides are those of that merge, and only the
/// rebase can go on.
#[tokio::test]
async fn a_merge_in_a_rebase_has_its_own_sides() {
    let world = World::new();
    let repo = &world.repo;
    git(repo, &["checkout", "-q", "-b", "topic", "main~1"]);
    git(repo, &["checkout", "-q", "-b", "side"]);
    commit(repo, &[("b.txt", "side\n")], "On the side");
    git(repo, &["checkout", "-q", "topic"]);
    commit(repo, &[("b.txt", "topic\n")], "On topic");
    assert!(!run(repo, &["merge", "side"]).0);
    commit(repo, &[("b.txt", "both\n")], "Merge branch 'side' into topic");
    assert!(!run(repo, &["rebase", "--rebase-merges", "main"]).0);
    let found = stopped(repo).await.unwrap();
    assert_eq!((found.kind, branches(&found)), (Rebase, (Some("topic"), Some("side"))));
    assert_eq!(found.ours.oid, Some(git(repo, &["rev-parse", "HEAD"])));
    assert_eq!(found.theirs.oid, Some(git(repo, &["rev-parse", "MERGE_HEAD"])));
    assert_eq!((&found.oid, found.theirs.subject.as_deref()), (&found.theirs.oid, Some("On the side")));

    solve_file(repo, "b.txt", "both\n").await;
    let error = go_on(&exec(), repo, Merge).await.unwrap_err().to_string();
    assert!(error.contains("a rebase is in progress"), "{error}");
    ends(go_on(&exec().with_env("GIT_EDITOR", ":"), repo, Rebase).await);
    assert_eq!(stopped(repo).await, None);
}

async fn solve_file(repo: &Path, file: &str, text: &str) {
    let text = ResolveStrategy::Manual(text.into());
    assert_eq!(gud_git::resolve_conflict(&exec(), repo, file, text).await.unwrap().code, Some(0));
}
