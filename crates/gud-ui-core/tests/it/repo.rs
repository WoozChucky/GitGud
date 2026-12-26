use gud_git::ops::{SolvedFile, Stages};
use gud_git::{BranchInfo, GraphFeed, GraphRow, RemoteBranchInfo, RemoteInfo, StashEntry, StatusReport};
use gud_i18n::Texts;
use gud_ui_core::changes::{OpenFile, Side};
use gud_ui_core::repo::*;
use gud_ui_core::Label;
use serde_json::{json, Value};

use crate::{modified, oid, status};

fn text(label: &Label) -> String {
    label.text(&Texts::new("en"))
}

fn branch(name: &str, upstream: Option<&str>, ahead: i32) -> BranchInfo {
    BranchInfo {
        name: name.into(),
        oid: oid(1),
        upstream: upstream.map(str::to_owned),
        ahead,
        behind: 0,
        is_current: false,
        subject: String::new(),
    }
}

fn remotes(names: &[&str]) -> Vec<RemoteInfo> {
    names.iter().map(|name| RemoteInfo { name: name.to_string(), url: format!("https://x/{name}") }).collect()
}

fn remote_branch(remote: &str, name: &str, at: u64) -> RemoteBranchInfo {
    RemoteBranchInfo { name: name.into(), oid: oid(at), remote: remote.into(), subject: String::new() }
}

#[test]
fn the_text_before_the_first_commit_is_no_commit() {
    let at = |head: Option<&str>| StatusReport { head_oid: head.map(str::to_owned), ..status(vec![]) };
    assert_eq!(head(&at(Some("(initial)"))), None);
    assert_eq!(head(&at(None)), None);
    assert_eq!(head(&at(Some("abc"))), Some("abc"));
}

mod refreshing {
    use std::time::Instant;

    use super::*;

    #[test]
    fn one_at_a_time_and_one_more_for_all_that_asked_meanwhile() {
        let (files, all) = (|| Wanted::now(Scope::Files), || Wanted::now(Scope::All));
        let mut refresh = Refresh::default();
        assert_eq!(refresh.ask(files(), 1), Some(Scope::Files));
        assert_eq!(refresh.ask(files(), 2), None);
        assert_eq!(refresh.ask(all(), 3), None);
        assert_eq!(refresh.ask(files(), 4), None);
        // What 2 to 4 wait for may have changed after the first one had read it.
        assert_eq!(refresh.done(true), (vec![1], Some(Scope::All)));
        assert_eq!(refresh.ask(files(), 5), None);
        assert_eq!(refresh.done(true), (vec![2, 3, 4], Some(Scope::Files)));
        assert_eq!(refresh.done(true), (vec![5], None));
        assert_eq!(refresh.ask(all(), 6), Some(Scope::All));
    }

    /// GitGud reads after its own command, and then hears of the files that
    /// command has changed.
    #[test]
    fn what_a_refresh_has_seen_is_not_read_again() {
        let changed = |scope, changed: Instant| Wanted { scope, changed };
        let mut refresh = Refresh::default();
        let before = Instant::now();
        assert_eq!(refresh.ask(changed(Scope::All, before), 1), Some(Scope::All));
        assert_eq!(refresh.ask(changed(Scope::Files, before), 2), None);
        assert_eq!(refresh.done(true), (vec![1, 2], None), "while it runs");
        assert_eq!(refresh.ask(changed(Scope::All, before), 3), None, "after it");
        assert_eq!(refresh.ask(Wanted::now(Scope::Files), 4), Some(Scope::Files), "that is later");
        let between = Instant::now();
        assert_eq!(refresh.done(true), (vec![4], None));
        assert_eq!(refresh.ask(changed(Scope::All, before), 5), None, "all of it is still known");
        let _ = refresh.ask(changed(Scope::Files, between), 6);
        assert_eq!(refresh.done(true), (vec![6], None));
        assert_eq!(refresh.ask(changed(Scope::Files, between), 7), None, "staged by GitGud itself");
        assert_eq!(refresh.ask(changed(Scope::All, between), 8), Some(Scope::All));

        // Only the files were read, only part of it, or it is wrong by now.
        let mut refresh = Refresh::default();
        let _ = refresh.ask(changed(Scope::Files, before), 1);
        assert_eq!(refresh.ask(changed(Scope::All, before), 2), None);
        assert_eq!(refresh.done(true), (vec![1], Some(Scope::All)));
        assert_eq!(refresh.ask(changed(Scope::All, before), 3), None);
        assert_eq!(refresh.done(false), (vec![2], Some(Scope::All)));
        assert_eq!(refresh.done(false), (vec![3], None));
        assert_eq!(refresh.ask(changed(Scope::Files, before), 4), Some(Scope::Files));
        assert_eq!(refresh.done(true), (vec![4], None));
        assert_eq!(refresh.ask(changed(Scope::Files, before), 5), None);
        refresh.forget();
        assert_eq!(refresh.ask(changed(Scope::Files, before), 6), Some(Scope::Files));
    }

    #[test]
    fn of_all_that_was_asked_meanwhile_the_latest_change_counts() {
        let before = Instant::now();
        let earlier = Wanted { scope: Scope::Files, changed: before };
        for later_first in [true, false] {
            let mut refresh = Refresh::default();
            let _ = refresh.ask(earlier, 1);
            let mut meanwhile = [Wanted::now(Scope::Files), earlier];
            if !later_first {
                meanwhile.reverse();
            }
            for wanted in meanwhile {
                assert_eq!(refresh.ask(wanted, 2), None);
            }
            assert_eq!(refresh.done(true), (vec![1], Some(Scope::Files)), "{later_first}");
        }
    }

    #[test]
    fn now_and_then_everything_is_read_again() {
        let now = Instant::now();
        let mut refresh = Refresh::default();
        assert!(refresh.is_due(now), "nothing was read yet");
        let _ = refresh.ask(Wanted::now(Scope::All), 1);
        assert!(!refresh.is_due(now), "it is on its way");
        let _ = refresh.done(true);
        assert!(!refresh.is_due(now) && refresh.is_due(now + FULL_AGAIN * 2));
        let _ = refresh.ask(Wanted::now(Scope::Files), 2);
        let _ = refresh.done(true);
        assert!(refresh.is_due(now + FULL_AGAIN * 2), "the files are not everything");
    }

    #[test]
    fn what_is_missing_is_tried_once_more_and_then_not_before_long() {
        let now = Instant::now();
        let mut refresh = Refresh::default();
        let read = |refresh: &mut Refresh<i32>, scope, well| {
            let _ = refresh.ask(Wanted::now(scope), 1);
            let _ = refresh.done(well);
        };
        read(&mut refresh, Scope::All, false);
        assert!(refresh.is_due(now));
        read(&mut refresh, Scope::All, false);
        assert!(!refresh.is_due(now), "it may never be there");
        assert_eq!(
            refresh.ask(Wanted { scope: Scope::All, changed: now }, 1),
            Some(Scope::All),
            "who asks gets it"
        );
        let _ = refresh.done(false);
        read(&mut refresh, Scope::Files, false);
        read(&mut refresh, Scope::Files, true);
        assert!(!refresh.is_due(now) && refresh.is_due(now + FULL_AGAIN * 2));

        // It was there in between, so it is worth another try.
        read(&mut refresh, Scope::All, true);
        assert!(!refresh.is_due(now));
        read(&mut refresh, Scope::All, false);
        assert!(refresh.is_due(now));
    }

    #[test]
    fn what_turns_out_to_be_missing_is_one_miss() {
        let now = Instant::now();
        let mut refresh = Refresh::default();
        let _ = refresh.ask(Wanted::now(Scope::All), 1);
        let _ = refresh.done(true);
        refresh.forget();
        assert!(refresh.is_due(now));
        // While it is read, it is told of twice: at once and at the end.
        let _ = refresh.ask(Wanted::now(Scope::All), 1);
        let _ = refresh.done(true);
        let _ = refresh.ask(Wanted::now(Scope::All), 1);
        refresh.forget();
        let _ = refresh.done(false);
        assert!(refresh.is_due(now), "the first miss");
        let _ = refresh.ask(Wanted::now(Scope::All), 1);
        refresh.forget();
        let _ = refresh.done(false);
        refresh.forget();
        assert!(!refresh.is_due(now), "the second");
    }

    #[test]
    fn nobody_waits_for_a_closed_repository() {
        let all = || Wanted::now(Scope::All);
        let mut refresh = Refresh::default();
        let _ = refresh.ask(all(), 1);
        let _ = refresh.ask(all(), 2);
        assert_eq!(refresh.stop(), [1, 2]);
        assert_eq!(refresh.done(true), (vec![], None));
        assert_eq!(refresh.ask(all(), 3), Some(Scope::All));
    }
}

mod operations {
    use super::*;

    /// Defects 4 and 14 of the audit: known by their number and kind, not by a
    /// translated title.
    #[test]
    fn are_told_apart() {
        let mut running = Operations::default();
        let first = running.start(Operation::Push);
        let second = running.start(Operation::Push);
        let other = running.start(Operation::Fetch);
        assert_eq!(running.first(), Some(&Operation::Push));
        running.end(first);
        assert!(running.is_running(&Operation::Push) && running.is_running(&Operation::Fetch));
        running.end(first); // of a repository that was closed and opened again
        assert!(running.is_running(&Operation::Push));
        running.end(second);
        assert_eq!(running.first(), Some(&Operation::Fetch));
        running.end(other);
        assert!(!running.is_any());
    }

    /// `operations.txt` is written by `app/ui/app/menus.test.ts` from what the
    /// web interface really does.
    #[test]
    fn are_those_of_the_web_interface() {
        use Operation::*;
        let all = [
            Fetch,
            Pull,
            Push,
            PushTags,
            AddRemote,
            EditRemote("origin".into()),
            RemoveRemote,
            SetUpstream,
            Checkout,
            CreateBranch,
            RenameBranch,
            DeleteBranch,
            DeleteRemoteBranch,
            DeleteBothBranches,
            Merge,
            Rebase,
            InteractiveRebase,
            CherryPick,
            Continue,
            Skip,
            Abort,
            Revert,
            Reset,
            Stage,
            Unstage,
            StageHunk,
            UnstageHunk,
            Discard,
            Commit,
            EditMessage,
            RecomposeMessage,
            ResolveConflict,
            ApplyPatch,
            Stash,
            StashPop,
            StashApply,
            StashDrop,
            CreateTag,
            DeleteTag,
            AddWorktree,
            PruneWorktrees,
            RemoveWorktree,
            UpdateSubmodules,
        ];
        let here = all.map(|operation| {
            let name = format!("{operation:?}").replace("(\"origin\")", "");
            let reads = if operation.changes() == Scope::Files { "files" } else { "all" };
            let mut line = format!("{name} | {} | {reads}", text(&operation.title()));
            if let Some(conflict) = outcome(operation, Ok((Some(1), "", "")), 1).conflict {
                line += &format!(" | {}", text(&conflict));
            }
            line
        });
        let web: Vec<&str> = include_str!("../../../../app/ui/app/operations.txt").lines().collect();
        assert_eq!(here.as_slice(), web);
    }

    fn outcome(
        operation: Operation,
        result: Result<(Option<i32>, &str, &str), &str>,
        conflicts: usize,
    ) -> Outcome {
        judge(&operation, result, conflicts, &Texts::new("en"))
    }

    #[test]
    fn end_well_or_with_the_words_of_git() {
        let quiet = outcome(Operation::Fetch, Ok((Some(0), "", " \n")), 0);
        assert!(quiet.failure.is_none() && quiet.log.is_none());
        let loud = outcome(Operation::Fetch, Ok((Some(0), " out \n", "err\n")), 0);
        assert!(loud.failure.is_none());
        assert_eq!(loud.log.as_deref(), Some("out\nerr"));
        let failed = outcome(Operation::Fetch, Ok((Some(1), "", "hint: x\nfatal: no\n")), 0);
        assert_eq!(failed.failure.unwrap().reason(), "fatal: no");
        assert_eq!(outcome(Operation::Fetch, Ok((None, "", "")), 0).failure.unwrap().reason(), "Fetch");
        let refused = outcome(Operation::Fetch, Err("fatal: gone"), 0);
        assert_eq!(refused.log.as_deref(), Some("fatal: gone"));
    }

    /// "shows a stopped rebase"
    #[test]
    fn that_stop_on_conflicts_say_so() {
        let stopped = |operation, conflicts| {
            let outcome = outcome(operation, Ok((Some(1), "CONFLICT (content): a", "")), conflicts);
            assert!(outcome.failure.is_some());
            outcome.conflict.map(|label| text(&label))
        };
        let wanted = text(&gud_ui_core::t("toasts.stoppedOnConflicts"));
        assert_eq!(stopped(Operation::Rebase, 1), Some(wanted.clone()));
        assert_eq!(stopped(Operation::StashApply, 1), Some(wanted));
        assert_eq!(stopped(Operation::StashPop, 1), Some(text(&gud_ui_core::t("toasts.stashConflicts"))));
        assert_eq!(stopped(Operation::Rebase, 0), None);
        assert_eq!(stopped(Operation::Push, 1), None);
    }
}

mod failures {
    use super::*;

    #[test]
    fn say_what_went_wrong_without_the_words_around_it() {
        for (text, reason) in [
            ("fatal: no such ref", "fatal: no such ref"),
            ("hint: a\n\nerror: b\nfatal: c", "error: b"),
            (
                "To github.com:o/r\n ! [rejected] main -> main (fetch first)",
                "! [rejected] main -> main (fetch first)",
            ),
            ("Auto-merging a\nconflict (content): b", "conflict (content): b"),
            ("just words\nmore", "just words"),
            ("hint: only hints", "hint: only hints"),
            ("", ""),
        ] {
            assert_eq!(Failure::new(text).reason(), reason, "{text}");
        }
    }

    #[test]
    fn are_recognized_by_the_words_of_git() {
        assert!(Failure::new("fatal: Not possible to fast-forward, aborting.").is_diverged());
        assert!(Failure::new("hint: Diverging branches can't be fast-forwarded").is_diverged());
        assert!(Failure::new("! [rejected] a -> a (non-fast-forward)").is_rejected());
        assert!(Failure::new("! [rejected] a -> a (fetch first)").is_rejected());
        assert!(Failure::new(
            "error: Your local changes to the following files would be overwritten by checkout"
        )
        .is_in_the_way());
        assert!(Failure::new("error: the branch 'x' is not fully merged").is_not_merged());
        assert!(Failure::new("fatal: 'x' contains modified or untracked files, use --force").is_dirty());
        let other = Failure::new("fatal: x");
        assert!(
            !(other.is_diverged()
                || other.is_rejected()
                || other.is_in_the_way()
                || other.is_not_merged()
                || other.is_dirty())
        );
    }

    /// Defect 15 of the audit: without an upstream to combine with, a diverged
    /// pull said nothing.
    #[test]
    fn a_diverged_pull_offers_to_combine_or_says_why_it_stopped() {
        let diverged = Failure::new("fatal: Not possible to fast-forward, aborting.");
        assert_eq!(after_pull(&diverged, Some("origin/main")), AfterPull::Combine("origin/main".into()));
        assert_eq!(after_pull(&diverged, None), AfterPull::Say(diverged.reason().into()));
        assert_eq!(
            after_pull(&Failure::new("fatal: x"), Some("origin/main")),
            AfterPull::Say("fatal: x".into())
        );
    }
}

mod view {
    use super::*;

    fn graph(oids: &[u64]) -> GraphFeed {
        let row = |&n: &u64| GraphRow {
            oid: oid(n),
            lane: 0,
            parents: vec![],
            subject: String::new(),
            author_name: String::new(),
            author_email: String::new(),
            author_time: 0,
            refs: vec![],
            is_head: false,
        };
        GraphFeed { head_branch: None, head_oid: None, rows: oids.iter().map(row).collect(), edges: vec![] }
    }

    fn view() -> View {
        View::load("/a", |_| None)
    }

    fn file(side: Side) -> OpenFile {
        OpenFile { path: "a".into(), side }
    }

    #[test]
    fn a_commit_stays_selected_while_it_is_in_the_graph() {
        let mut view = view();
        view.select(Some(oid(2)));
        view.commit_file = Some("x".into());
        view.follow_graph(&graph(&[1, 2]));
        assert_eq!((view.commit(), view.commit_file.as_deref()), (Some(oid(2).as_str()), Some("x")));
        // Defect 2 of the audit: a graph that was not used, because a longer one
        // came in meanwhile, does not reach this function.
        view.follow_graph(&graph(&[1]));
        assert_eq!((view.commit(), &view.commit_file), (None, &None));
    }

    #[test]
    fn a_changed_file_moves_to_the_other_list_and_closes_after_its_commit() {
        let mut view = view();
        view.changed_file = Some(file(Side::Unstaged));
        view.follow_status(&status(vec![modified("a", "M.")]), &[]);
        assert_eq!(view.changed_file, Some(file(Side::Staged)));
        let solved = [SolvedFile { path: "a".into(), stages: Stages::default() }];
        view.follow_status(&status(vec![]), &solved);
        assert!(view.changed_file.is_some(), "it is solved as it was before");
        view.follow_status(&status(vec![]), &[]);
        assert_eq!(view.changed_file, None);
        view.changed_file = Some(file(Side::Staged));
        view.select(Some(oid(1)));
        assert_eq!(view.changed_file, None);
    }

    #[test]
    fn hidden_branches_and_the_tree_are_remembered() {
        let mut view = view();
        let save = view.set_hidden(&["b", "a", "b"], true).unwrap();
        assert_eq!((save.key.as_str(), save.value), ("gg.hiddenBranches./a", json!(["b", "a"])));
        assert!(view.set_hidden(&["a"], true).is_none());
        assert_eq!(view.set_hidden(&["c", "a"], true).unwrap().value, json!(["b", "a", "c"]));
        let save = view.set_tree(true).unwrap();
        assert_eq!((save.key.as_str(), save.value), ("gg.rpView./a", json!("tree")));
        assert!(view.set_tree(true).is_none());
        let saved = |key: &str| match key {
            "gg.hiddenBranches./a" => Some(json!(["b", 5, "a"])),
            "gg.rpView./a" => Some(json!("tree")),
            _ => None,
        };
        let mut again = View::load("/a", saved);
        assert_eq!((again.hidden(), again.is_tree()), (&["b".to_owned(), "a".to_owned()][..], true));
        assert_eq!(again.set_hidden(&["a", "b"], false).unwrap().value, json!([]));
        assert_eq!(again.set_tree(false).unwrap().value, json!("path"));
    }

    /// In the web interface a renamed branch shows up again, and a new one with
    /// the name of a deleted one is hidden.
    #[test]
    fn hiding_follows_a_new_name_and_ends_with_the_branch() {
        let mut view = view();
        let _ = view.set_hidden(&["a", "b"], true);
        assert_eq!(view.renamed("a", "c").unwrap().value, json!(["c", "b"]));
        assert!(view.renamed("x", "y").is_none());
        assert!(view.follow_branches(&[branch("c", None, 0), branch("b", None, 0)]).is_none());
        assert_eq!(view.follow_branches(&[branch("c", None, 0)]).unwrap().value, json!(["c"]));
    }

    /// `null` in the store of an older version, for example.
    #[test]
    fn odd_values_count_as_nothing() {
        let view = View::load("/a", |_| Some(Value::Null));
        assert!(view.hidden().is_empty() && !view.is_tree());
    }
}

mod window {
    use super::*;

    #[test]
    fn grows_when_its_end_comes_near() {
        let mut window = Window::default();
        assert_eq!(window.size(), 500);
        assert!(!window.grow()); // nothing is loaded yet
        window.loaded(500);
        assert!(window.grow());
        assert_eq!((window.size(), window.is_growing()), (1000, true));
        assert!(!window.grow());
        // A refresh meanwhile asks for the new size too, so whichever answer
        // comes last, none is shorter than what is on the screen.
        window.loaded(700);
        assert!(!window.is_growing() && !window.grow());
    }

    #[test]
    fn stays_as_it_was_when_growing_fails() {
        let mut window = Window::default();
        window.loaded(500);
        window.grow();
        window.failed();
        assert_eq!((window.size(), window.is_growing()), (500, false));
        assert!(window.grow());
    }
}

mod pushing {
    use super::*;

    fn push(remote: &str, branch: &str, set_upstream: bool) -> Push {
        Push { remote: Some(remote.into()), branch: Some(branch.into()), set_upstream }
    }

    #[test]
    fn publishes_a_branch_the_first_time() {
        let current = |upstream| BranchInfo { is_current: true, ..branch("x", upstream, 0) };
        let both = remotes(&["fork", "origin"]);
        assert_eq!(Push::current(&[current(None)], &both), Ok(push("origin", "x", true)));
        assert_eq!(Push::current(&[current(None)], &remotes(&["b", "a"])), Ok(push("b", "x", true)));
        let plain = Push { remote: None, branch: None, set_upstream: false };
        assert_eq!(Push::current(&[current(Some("origin/x"))], &both), Ok(plain.clone()));
        assert_eq!(Push::current(&[branch("x", None, 0)], &both), Ok(plain));
        let refused = Push::current(&[current(None)], &[]).unwrap_err();
        assert_eq!(text(&refused), text(&gud_ui_core::t("toasts.noRemote")));
        assert!(Push::tag("v1", &[]).is_err());
        assert_eq!(Push::tag("v1", &both), Ok(push("origin", "refs/tags/v1", false)));
    }

    #[test]
    fn goes_where_the_branch_follows() {
        let known = remotes(&["team/api", "origin"]);
        let to = |upstream| Push::branch(&branch("x", Some(upstream), 0), &known);
        assert_eq!(to("team/api/feat/y"), Ok(push("team/api", "x:refs/heads/feat/y", false)));
        // It follows a local branch.
        assert_eq!(to("main"), Ok(push("origin", "x", true)));
    }

    /// "pushes for review": 850 and 869 of `shell.test.tsx`
    #[test]
    fn for_review_never_goes_to_the_branch_it_started_from() {
        let known = remotes(&["origin", "fork"]);
        let there = [remote_branch("fork", "x", 1)];
        let review = |branch: &BranchInfo| Review::of(branch, &known, &there).unwrap();
        let is = |push, remote: &str| Review { push, remote: remote.into() };
        assert_eq!(
            review(&branch("x", Some("origin/main"), 1)),
            is(Some(push("origin", "x", true)), "origin")
        );
        assert_eq!(review(&branch("x", None, 0)), is(Some(push("origin", "x", true)), "origin"));
        assert_eq!(review(&branch("x", Some("fork/x"), 0)), is(None, "fork"));
        let again = Some(push("fork", "x:refs/heads/x", false));
        assert_eq!(review(&branch("x", Some("fork/x"), 1)), is(again, "fork"));
        // Its remote branch was deleted.
        let gone = Some(push("origin", "x:refs/heads/x", false));
        assert_eq!(review(&branch("x", Some("origin/x"), 0)), is(gone, "origin"));
        assert!(Review::of(&branch("x", None, 0), &[], &there).is_err());
    }
}

/// "checks out a remote branch": 815 to 834 of `shell.test.tsx`
#[test]
fn checking_out_a_remote_branch_brings_the_local_one_there() {
    let target = remote_branch("origin", "x", 2);
    let at =
        |name: &str, n| StatusReport { branch: Some(name.into()), head_oid: Some(oid(n)), ..status(vec![]) };
    let local = [branch("main", None, 0), branch("x", None, 0)];
    let create = RemoteCheckout::Create { name: "x".into(), start: "origin/x".into() };
    assert_eq!(RemoteCheckout::next(&target, &local[..1], &at("main", 1)), create);
    assert_eq!(RemoteCheckout::next(&target, &local, &at("main", 1)), RemoteCheckout::Switch("x".into()));
    assert_eq!(
        RemoteCheckout::next(&target, &local, &at("x", 1)),
        RemoteCheckout::Forward("origin/x".into())
    );
    assert_eq!(RemoteCheckout::next(&target, &local, &at("x", 2)), RemoteCheckout::Done);
}

/// Defect 13 of the audit: the number of a stash changes when another one is
/// made or deleted, here or in a terminal.
#[test]
fn a_stash_is_found_by_its_commit() {
    let stash = |index: &str, n| StashEntry { index: index.into(), oid: oid(n), subject: String::new() };
    let now = [stash("stash@{0}", 9), stash("stash@{1}", 1)];
    assert_eq!(find_stash(&now, &oid(1)).map(|stash| stash.index.as_str()), Some("stash@{1}"));
    assert!(find_stash(&now, &oid(2)).is_none());
}
