use std::path::Path;

use gud_ui_core::hosting::{issue_branch, matches, provider, Jump, Jumps, LineIds, Listing, Problem, Why};

/// The lines of the table in `providers.ts` say what differs, in quotes, and
/// what a host can do, with its name.
#[test]
fn the_table_of_hosts_is_the_one_of_the_web_interface() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/ui/shared/providers.ts");
    let source = std::fs::read_to_string(file).unwrap();
    let table = source.split_once("PROVIDERS: Record").unwrap().1;
    let mut hosts = 0;
    for line in table.lines().filter(|line| line.contains(": info(")) {
        let (id, rest) = line.trim().split_once(": info(").unwrap();
        let [name, suffix, need_token, connect, open_on] = {
            let texts: Vec<_> = rest.split('\'').skip(1).step_by(2).collect();
            <[&str; 5]>::try_from(texts).unwrap()
        };
        let can = |what: &str| rest.contains(&format!("{what}: true"));
        let host = provider(id.trim_matches('\'')).unwrap_or_else(|| panic!("{id} is missing"));
        assert_eq!(host.id, id.trim_matches('\''));
        assert_eq!(host.name, name);
        let of = |key: &str| format!("tabs.pulls.{key}");
        let title = if suffix.is_empty() { "Github" } else { suffix };
        assert_eq!(host.connect_title, of("emptyNeedToken") + title);
        assert_eq!(host.need_token, of(need_token));
        assert_eq!(host.connect, of(connect));
        assert_eq!(host.open_on, of(open_on));
        assert_eq!(host.merge_title, of("mergeTitle") + suffix);
        assert_eq!(host.confirm_merge, of("confirmMerge") + suffix);
        let can_do = (host.can_rebase, host.has_reviews, host.has_stacks);
        assert_eq!(can_do, (can("canRebase"), can("hasReviews"), can("hasStacks")), "{id}");
        assert_eq!(host.has_issues, !rest.contains("hasIssues: false"), "{id}");
        assert_eq!(host.work_items, host.id == "azure-devops");
        let texts = gud_i18n::Texts::new("en");
        for key in [host.connect_title, host.need_token, host.connect, host.open_on, host.confirm_merge] {
            assert_ne!(texts.get(key), key, "there is no such text");
        }
        hosts += 1;
    }
    assert_eq!(hosts, 5);
    assert!(provider("sourcehut").is_none());
}

#[test]
fn a_search_looks_into_all_words() {
    let words = ["#12", "Crash when OPENING", "ann", "feature/x"];
    for query in ["", "  ", "crash", " opening ", "#12", "feature/", "12 crash", "ANN"] {
        assert!(matches(query, words), "{query}");
    }
    assert!(!matches("bob", words));
    assert!(!matches("a", []));
}

#[test]
fn an_issue_makes_a_branch_name() {
    assert_eq!(issue_branch(1275, "Crash when opening"), "1275-crash-when-opening");
    // Those of `issues.test.tsx`.
    assert_eq!(issue_branch(5, "Menú: \"Save as…\" ~fails~ [Windows]"), "5-menu-save-as-fails-windows");
    assert_eq!(issue_branch(5, "???"), "5");
    let long = issue_branch(5, &"word ".repeat(40));
    assert!(long.len() <= 51 && long.ends_with("-word"), "{long}");
    assert_eq!(issue_branch(7, ""), "7");
    assert_eq!(issue_branch(7, &"x".repeat(1_000_000)), "7");
    assert_eq!(issue_branch(7, "Ação já \u{202e}está"), "7-acao-ja-esta");
    // Whole letters, not the parts they are made of.
    assert_eq!(issue_branch(7, "버그 ガイド"), "7-버그-ガイド");
}

fn listed(items: &[u32]) -> Listing<u32> {
    let mut list = Listing::default();
    let asked = list.ask(Why::Shown, true).unwrap();
    assert!(list.is_loading());
    assert!(list.answer(asked, Ok(items.to_vec())));
    list
}

#[test]
fn a_quiet_look_that_fails_changes_nothing() {
    let mut list = listed(&[1, 2]);
    let revision = list.revision();
    for why in [Why::Poll, Why::Shown] {
        let asked = list.ask(why, true).unwrap();
        assert!(!list.is_loading());
        assert!(!list.answer(asked, Err(Problem::Failed("offline".into()))));
        assert_eq!((list.items(), list.problem(), list.revision()), (Some(&[1, 2][..]), None, revision));
    }
    // An account that is gone is no failure.
    let asked = list.ask(Why::Poll, true).unwrap();
    assert!(list.answer(asked, Err(Problem::NoOrigin)));
    assert_eq!((list.items(), list.problem()), (None, Some(&Problem::NoOrigin)));
}

#[test]
fn a_refresh_that_fails_says_why() {
    let mut list = listed(&[1]);
    let asked = list.ask(Why::Refresh, true).unwrap();
    assert!(list.is_loading());
    assert_eq!(list.items(), None);
    assert!(list.answer(asked, Err(Problem::Failed("no".into()))));
    assert_eq!(list.problem(), Some(&Problem::Failed("no".into())));
    assert!(!list.is_loading());
    // The next quiet look leaves the reason until there is an answer.
    let asked = list.ask(Why::Poll, true).unwrap();
    assert!(!list.is_loading() && list.problem().is_some());
    assert!(!list.answer(asked, Err(Problem::Failed("still no".into()))));
    assert_eq!(list.problem(), Some(&Problem::Failed("no".into())));
    let asked = list.ask(Why::Poll, true).unwrap();
    assert!(list.answer(asked, Ok(vec![3])));
    assert_eq!((list.items(), list.problem()), (Some(&[3][..]), None));
}

#[test]
fn nothing_is_asked_while_closed() {
    let mut list = Listing::<u32>::default();
    for why in [Why::Shown, Why::Refresh, Why::Changed, Why::Poll] {
        assert!(list.ask(why, false).is_none());
        assert!(!list.is_loading());
    }
    let mut list = listed(&[1]);
    assert!(list.ask(Why::Poll, false).is_none());
    assert_eq!(list.items(), Some(&[1][..]));
}

/// What was on its way when the user changed something does not know of it.
#[test]
fn a_change_is_not_undone_by_an_older_answer() {
    let mut list = listed(&[1, 2]);
    assert!(!list.update(|all| all.retain(|one| *one != 1)), "nobody was asked");
    let poll = list.ask(Why::Poll, true).unwrap();
    assert!(list.update(|all| all.clear()), "the host has to be asked again");
    assert!(!list.answer(poll, Ok(vec![2])));
    assert_eq!(list.items(), Some(&[][..]));
    assert!(!list.update(|all| all.push(3)), "once");
    let asked = list.ask(Why::Poll, true).unwrap();
    assert!(!list.is_loading() && list.answer(asked, Ok(vec![4])));
    assert_eq!(list.items(), Some(&[4][..]));

    // The same while there is nothing to change yet.
    let first = list.ask(Why::Refresh, true).unwrap();
    assert!(list.update(|_| panic!("nothing is there")));
    assert!(!list.answer(first, Ok(vec![4])));
    let asked = list.ask(Why::Poll, true).unwrap();
    assert!(list.is_loading() && list.answer(asked, Ok(vec![])));
    assert!(!list.is_loading());
}

/// What is under way when the section closes is still an answer.
#[test]
fn an_answer_counts_after_closing() {
    let mut list = Listing::default();
    let asked = list.ask(Why::Shown, true).unwrap();
    assert!(list.ask(Why::Poll, false).is_none());
    assert!(list.answer(asked, Ok(vec![1])));
}

#[test]
fn an_answer_that_was_overtaken_does_not_count() {
    let mut list = Listing::default();
    let first = list.ask(Why::Shown, true).unwrap();
    // Until now there was nothing, so whoever waits is still told so.
    let second = list.ask(Why::Poll, true).unwrap();
    assert!(list.is_loading());
    assert!(!list.answer(first, Ok(vec![1])));
    assert!(list.is_loading());
    assert!(list.answer(second, Ok(vec![2])));
    assert_eq!(list.items(), Some(&[2][..]));
    // And a refresh that a poll overtakes still says why it failed.
    let _ = list.ask(Why::Refresh, true).unwrap();
    let poll = list.ask(Why::Poll, true).unwrap();
    assert!(list.answer(poll, Err(Problem::Failed("no".into()))));
}

#[test]
fn a_change_of_account_starts_again() {
    let mut list = listed(&[1]);
    let before = list.ask(Why::Poll, true).unwrap();
    let after = list.ask(Why::Changed, true).unwrap();
    assert!(list.is_loading() && list.items().is_none());
    assert!(!list.answer(before, Ok(vec![1])));
    let host = Problem::Disconnected { host: "github".into(), repo: Some(("o".into(), "n".into())) };
    assert!(list.answer(after, Err(host.clone())));
    assert_eq!(list.problem(), Some(&host));
    // While it is closed the old ones go too, and it asks when it opens.
    let mut list = listed(&[1]);
    let under_way = list.ask(Why::Poll, true).unwrap();
    assert!(list.ask(Why::Changed, false).is_none());
    assert_eq!(list.items(), None);
    assert!(!list.answer(under_way, Ok(vec![1])));
    assert!(list.ask(Why::Shown, true).is_some() && list.is_loading());
}

/// Such as a pull request that was merged here: it goes at once.
#[test]
fn an_item_can_be_changed_in_place() {
    let mut list = listed(&[1, 2, 3]);
    let revision = list.revision();
    assert!(!list.update(|items| items.retain(|item| *item != 2)));
    assert_eq!(list.items(), Some(&[1, 3][..]));
    assert_ne!(list.revision(), revision);
    let mut empty = Listing::<u32>::default();
    assert!(!empty.update(|items| items.push(1)));
    assert_eq!(empty.items(), None, "what is not there yet cannot be changed");
}

#[test]
fn a_jump_happens_once() {
    let mut jumps = Jumps::default();
    assert_eq!(jumps.take("a"), None);
    jumps.set(Jump { path: "a".into(), host: "one", pull: 7 });
    assert_eq!(jumps.take("b"), None);
    assert_eq!(jumps.take("a").map(|jump| (jump.host, jump.pull)), Some(("one", 7)));
    assert_eq!(jumps.take("a"), None);
    // Only the last one counts, and none after the tab or the profile is gone.
    jumps.set(Jump { path: "a".into(), host: "one", pull: 7 });
    jumps.set(Jump { path: "b".into(), host: "one", pull: 8 });
    assert_eq!(jumps.take("a"), None);
    jumps.clear();
    assert_eq!(jumps.take("b"), None);
}

#[test]
fn a_line_keeps_its_number_and_never_shares_it() {
    let mut ids = LineIds::default();
    assert_eq!(ids.of(["a", "b", "a"]), [0, 1, 2]);
    assert_eq!(ids.of(["new", "a", "b"]), [3, 0, 1]);
    assert_eq!(ids.of(["a", "a", "a"]), [0, 2, 4]);
}
