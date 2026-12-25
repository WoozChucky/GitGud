//! What waits after a conflict, what its sides are called, and that ending it
//! keeps what is not part of it. All with the real Git.

use std::path::{Path, PathBuf};
use std::process::Command;

use gud_git::ops::stopped::{abort, go_on, loses, skip};
use gud_git::{CommitOptions, GitExecutor, ResolveStrategy, Stopped, StoppedKind};
use tempfile::TempDir;
use StoppedKind::{CherryPick, Merge, Rebase, Revert};

const KINDS: [StoppedKind; 4] = [Merge, Revert, CherryPick, Rebase];

fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let mut git = Command::new("git");
    git.args(args).current_dir(dir).env("GIT_EDITOR", ":").env("GIT_SEQUENCE_EDITOR", ":");
    let out = git.output().unwrap();
    let words = [&out.stdout[..], &out.stderr].concat();
    (out.status.success(), String::from_utf8_lossy(&words).into_owned())
}

fn git(dir: &Path, args: &[&str]) -> String {
    let (worked, words) = run(dir, args);
    assert!(worked, "git {args:?}: {words}");
    words.trim_end().to_owned()
}

fn write(repo: &Path, file: &str, text: &str) {
    std::fs::write(repo.join(file), text).unwrap();
}

fn read(repo: &Path, file: &str) -> Option<String> {
    std::fs::read_to_string(repo.join(file)).ok()
}

fn commit(repo: &Path, files: &[(&str, &str)], message: &str) -> String {
    files.iter().for_each(|(file, text)| write(repo, file, text));
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", message]);
    git(repo, &["rev-parse", "HEAD"])
}

fn exec() -> GitExecutor {
    // If Git asked for a message where it should not, this would fail.
    GitExecutor::system().with_env("GIT_EDITOR", "false").with_env("GIT_SEQUENCE_EDITOR", ":")
}

/// `main` and `feature` both change `a.txt`. `feature` also changes
/// `clean.txt`, deletes `gone.txt` and adds `new.txt`, which merge without a
/// conflict; `other.txt` is the same everywhere.
struct World {
    _tmp: TempDir,
    repo: PathBuf,
    feature: String,
}

impl World {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        Self::fill(tmp, repo, &[])
    }

    fn fill(tmp: TempDir, repo: PathBuf, init: &[&str]) -> Self {
        git(&repo, &[&["init", "-q", "-b", "main"], init].concat());
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@test.invalid"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            git(&repo, &["config", key, value]);
        }
        let base =
            [("a.txt", "base\n"), ("clean.txt", "base\n"), ("gone.txt", "gone\n"), ("other.txt", "o\n")];
        commit(&repo, &base, "base");
        git(&repo, &["checkout", "-q", "-b", "feature"]);
        std::fs::remove_file(repo.join("gone.txt")).unwrap();
        let files = [("a.txt", "feature\n"), ("clean.txt", "feature\n"), ("new.txt", "new\n")];
        let feature = commit(&repo, &files, "Change it all");
        git(&repo, &["checkout", "-q", "main"]);
        commit(&repo, &[("a.txt", "main\n")], "Main goes on");
        Self { _tmp: tmp, repo, feature }
    }

    /// Runs into the conflict. For a revert, `feature` is a commit in between.
    fn stop(&self, kind: StoppedKind) {
        let repo = &self.repo;
        let (worked, words) = match kind {
            Merge => run(repo, &["merge", "feature"]),
            CherryPick => run(repo, &["cherry-pick", "feature"]),
            Rebase => {
                git(repo, &["checkout", "-q", "feature"]);
                run(repo, &["rebase", "main"])
            }
            Revert => {
                git(repo, &["reset", "-q", "--hard", "feature"]);
                commit(repo, &[("a.txt", "main\n")], "Main goes on");
                run(repo, &["revert", "--no-edit", "feature"])
            }
        };
        assert!(!worked && words.contains("CONFLICT"), "{kind:?}: {words}");
    }
}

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
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_owned();
    let world = World::fill(tmp, repo, &["--ref-format=reftable"]);
    world.stop(CherryPick);
    let found = stopped(&world.repo).await.unwrap();
    assert_eq!((found.kind, found.oid.as_ref()), (CherryPick, Some(&world.feature)));
    let status = gud_git::cherry_pick_status(&exec(), &world.repo).await.unwrap();
    assert_eq!((status.in_progress, status.picked_oid.as_ref()), (true, Some(&world.feature)));
}

#[tokio::test]
async fn a_rebase_names_its_sides_the_other_way_round() {
    let name = |named: &gud_git::Named| (named.branch.clone(), named.subject.clone());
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

/// Changes that somebody had before, or made while it waits.
fn own_work(repo: &Path) {
    write(repo, "own.txt", "own, and new\n");
    write(repo, "named.txt", "only its name is staged\n");
    git(repo, &["add", "own.txt"]);
    git(repo, &["add", "-N", "named.txt"]);
    write(repo, "untracked.txt", "untracked\n");
}

fn keeps_own_work(repo: &Path, what: &str) {
    assert_eq!(read(repo, "own.txt").as_deref(), Some("own, and new\n"), "{what}");
    assert_eq!(read(repo, "named.txt").as_deref(), Some("only its name is staged\n"), "{what}");
    assert_eq!(read(repo, "untracked.txt").as_deref(), Some("untracked\n"), "{what}");
}

#[tokio::test]
async fn aborting_brings_back_what_was_there() {
    for kind in KINDS {
        for is_solved in [false, true] {
            let world = World::new();
            let repo = &world.repo;
            // A rebase does not begin with such a change.
            let has_change = kind != Rebase;
            world.stop(kind);
            git(repo, &[command(kind), "--abort"]);
            let before = git(repo, &["rev-parse", "HEAD"]);
            if has_change {
                write(repo, "other.txt", "o\nchanged before\n");
            }
            let again = match kind {
                Merge => run(repo, &["merge", "feature"]),
                CherryPick => run(repo, &["cherry-pick", "feature"]),
                Rebase => run(repo, &["rebase", "main"]),
                Revert => run(repo, &["revert", "--no-edit", "feature"]),
            };
            assert!(!again.0);
            own_work(repo);
            if is_solved {
                solve(repo, ResolveStrategy::Manual("both\n".into())).await;
            }
            // Everything is staged, as before a commit.
            if has_change {
                git(repo, &["add", "other.txt"]);
            }
            let what = format!("{kind:?}, solved: {is_solved}");
            assert_eq!(loses(&exec(), repo, kind).await.unwrap(), [""; 0], "{what}");
            ends(abort(&exec(), repo, kind, &[]).await);
            keeps_own_work(repo, &what);
            let expected = if has_change { "o\nchanged before\n" } else { "o\n" };
            assert_eq!(read(repo, "other.txt").as_deref(), Some(expected), "{what}");
            assert_eq!(git(repo, &["rev-parse", "HEAD"]), before);
            assert_eq!(stopped(repo).await, None);
            // And nothing of the operation is left behind.
            let status = git(repo, &["status", "--short"]);
            let expected = if has_change { " M other.txt\n" } else { "" };
            assert_eq!(status, format!("{expected}?? named.txt\n?? own.txt\n?? untracked.txt"), "{what}");
        }
    }
}

fn command(kind: StoppedKind) -> &'static str {
    match kind {
        Merge => "merge",
        Revert => "revert",
        CherryPick => "cherry-pick",
        Rebase => "rebase",
    }
}

#[tokio::test]
async fn aborting_refuses_to_lose_a_change_that_nobody_agreed_to() {
    for kind in KINDS {
        let world = World::new();
        let repo = &world.repo;
        world.stop(kind);
        // More was done in a file that had merged without a conflict.
        write(repo, "clean.txt", "changed further\n");
        git(repo, &["add", "clean.txt"]);
        let mut lost = vec!["clean.txt".to_string()];
        if kind == Rebase {
            write(repo, "other.txt", "made while it waits\n");
            lost.push("other.txt".into());
        }
        assert_eq!(loses(&exec(), repo, kind).await.unwrap(), lost, "{kind:?}");
        let error = abort(&exec(), repo, kind, &lost[..lost.len() - 1]).await.unwrap_err().to_string();
        assert!(error.contains(&lost[lost.len() - 1]), "{error}");
        assert_eq!(read(repo, "clean.txt").as_deref(), Some("changed further\n"), "{kind:?}");
        assert!(stopped(repo).await.is_some(), "nothing was done");
        ends(abort(&exec(), repo, kind, &lost).await);
        assert_eq!(git(repo, &["status", "--short"]), "");
    }
}

/// Windows has no such names, but a commit from elsewhere can.
#[tokio::test]
async fn a_name_that_is_not_utf8_is_named_as_well_as_it_goes() {
    use std::io::Write;
    let world = World::new();
    let repo = &world.repo;
    world.stop(Merge);
    let oid = git(repo, &["rev-parse", "HEAD:other.txt"]);
    let mut index = Command::new("git");
    index.args(["update-index", "-z", "--index-info"]).current_dir(repo).stdin(std::process::Stdio::piped());
    let mut index = index.spawn().unwrap();
    let entry = [format!("100644 {oid} 0\tcaf").as_bytes(), b"\xe9.txt\0"].concat();
    index.stdin.take().unwrap().write_all(&entry).unwrap();
    assert!(index.wait().unwrap().success());
    let lost = ["caf\u{fffd}.txt".to_string()];
    assert_eq!(loses(&exec(), repo, Merge).await.unwrap(), lost);
    assert!(abort(&exec(), repo, Merge, &[]).await.is_err());
    ends(abort(&exec(), repo, Merge, &lost).await);
}

#[tokio::test]
async fn git_itself_refuses_when_a_file_of_the_operation_was_changed_and_not_staged() {
    for kind in [Merge, Revert, CherryPick] {
        let world = World::new();
        world.stop(kind);
        write(&world.repo, "clean.txt", "changed further\n");
        assert_eq!(loses(&exec(), &world.repo, kind).await.unwrap(), [""; 0]);
        let run = abort(&exec(), &world.repo, kind, &[]).await.unwrap();
        assert!(run.code != Some(0) && run.stderr.contains("clean.txt"), "{run:?}");
        assert_eq!(read(&world.repo, "clean.txt").as_deref(), Some("changed further\n"));
    }
}

/// An older Git does not note what it has written.
#[tokio::test]
async fn without_a_note_of_git_it_says_what_could_be_lost() {
    for kind in KINDS {
        let world = World::new();
        world.stop(kind);
        std::fs::remove_file(world.repo.join(".git/AUTO_MERGE")).unwrap();
        assert_eq!(loses(&exec(), &world.repo, kind).await.unwrap(), [""; 0], "{kind:?}");
        own_work(&world.repo);
        let lost = ["named.txt", "own.txt"].map(String::from);
        assert_eq!(loses(&exec(), &world.repo, kind).await.unwrap(), lost, "{kind:?}");
        assert!(abort(&exec(), &world.repo, kind, &[]).await.is_err());
        keeps_own_work(&world.repo, "nothing was done");
    }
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
        assert!(!run(repo, &[command(kind), "--autostash", onto]).0);
        assert_eq!(read(repo, "other.txt").as_deref(), Some("o\n"));
        ends(abort(&exec(), repo, kind, &[]).await);
        assert_eq!(read(repo, "other.txt").as_deref(), Some("changed before\n"), "{kind:?}");
    }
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

        own_work(repo);
        let head = git(repo, &["rev-parse", "HEAD"]);
        ends(skip(&exec(), repo, kind, &[]).await);
        keeps_own_work(repo, "skipping is a reset too");
        assert_eq!((stopped(repo).await, git(repo, &["rev-parse", "HEAD"])), (None, head));
    }
    for kind in [Merge, Rebase] {
        assert!(skip(&exec(), &World::new().repo, kind, &[]).await.is_err());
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

#[tokio::test]
async fn something_else_that_waits_by_now_is_not_ended() {
    let world = World::new();
    world.stop(Merge);
    for kind in [CherryPick, Rebase] {
        let error = abort(&exec(), &world.repo, kind, &[]).await.unwrap_err().to_string();
        assert!(error.contains("a merge is in progress"), "{error}");
    }
    ends(abort(&exec(), &world.repo, Merge, &[]).await);
    let run = abort(&exec(), &world.repo, Merge, &[]).await.unwrap();
    assert!(run.stderr.contains("no merge to abort"), "{run:?}");
}

/// The commands of now have no question, and save what they can.
#[tokio::test]
async fn aborting_without_a_question_keeps_new_files() {
    for kind in [CherryPick, Rebase] {
        let world = World::new();
        world.stop(kind);
        own_work(&world.repo);
        ends(match kind {
            Rebase => gud_git::rebase_abort(&exec(), &world.repo).await,
            _ => gud_git::cherry_pick_abort(&exec(), &world.repo).await,
        });
        keeps_own_work(&world.repo, "it was staged meanwhile");
    }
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
