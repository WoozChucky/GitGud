use std::collections::HashSet;

use gud_store::{Session, SessionTab};
use gud_ui_core::tabs::*;
use serde_json::Value;

fn tab(path: &str, parent: Option<&str>) -> SessionTab {
    SessionTab { path: path.into(), alias: None, parent: parent.map(str::to_owned) }
}

/// `b/sub` is a submodule of `b`, and `b/sub/deep` one of that.
fn open() -> Tabs {
    let mut tabs = Tabs::default();
    for (path, parent) in [
        ("a", None),
        ("b", None),
        ("c", None),
        ("b/sub", Some("b")),
        ("b/sub/deep", Some("b/sub")),
        ("d", None),
    ] {
        assert!(tabs.add(tab(path, parent)));
    }
    tabs
}

fn order(tabs: &Tabs) -> Vec<&str> {
    tabs.tabs().iter().map(|tab| tab.path.as_str()).collect()
}

#[test]
fn a_repository_opens_once_and_submodules_follow_it() {
    let mut tabs = open();
    assert_eq!(order(&tabs), ["a", "b", "b/sub", "b/sub/deep", "c", "d"]);
    assert!(!tabs.add(tab("a", None)));
    assert_eq!(order(&tabs).len(), 6);
    assert_eq!(tabs.top_level().map(|tab| tab.path.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
}

/// "opens a repository once and falls back to the neighbour when it closes"
#[test]
fn closing_shows_the_neighbour() {
    let mut tabs = open();
    tabs.show("c");
    assert_eq!(tabs.close("c"), Closed { paths: vec!["c".into()], show: Some("d".into()) });
    assert_eq!(tabs.close("d"), Closed { paths: vec!["d".into()], show: Some("b/sub/deep".into()) });
    // Back to the repository a submodule belongs to.
    assert_eq!(tabs.close("b/sub/deep").show.as_deref(), Some("b/sub"));
    // One that is not in front changes nothing.
    assert_eq!(tabs.close("a"), Closed { paths: vec!["a".into()], show: None });
    assert_eq!(tabs.active(), Some("b/sub"));
    // With its submodules, and then nothing is left.
    assert_eq!(tabs.close("b"), Closed { paths: vec!["b".into(), "b/sub".into()], show: None });
    assert_eq!((tabs.active(), tabs.tabs().len()), (None, 0));
    assert_eq!(tabs.close("b"), Closed::default());
}

#[test]
fn the_next_tab_is_the_one_that_takes_the_place() {
    let tabs: Vec<SessionTab> = ["a", "b", "c"].map(|path| tab(path, None)).into();
    let next = |closing: &[&str], active| {
        let closing: HashSet<&str> = closing.iter().copied().collect();
        next_after_close(&tabs, &closing, active).map(|tab| tab.path.as_str())
    };
    assert_eq!(next(&["a"], "a"), Some("b"));
    assert_eq!(next(&["c"], "c"), Some("b"));
    assert_eq!(next(&["a", "c"], "c"), Some("b"));
    assert_eq!(next(&["a", "b", "c"], "b"), None);
}

#[test]
fn closing_the_others_keeps_what_belongs_together() {
    let mut tabs = open();
    tabs.show("a");
    let closed = tabs.close_others("b/sub");
    assert_eq!(closed.paths, ["a", "c", "d"]);
    assert_eq!(closed.show.as_deref(), Some("b"));
    assert_eq!(order(&tabs), ["b", "b/sub", "b/sub/deep"]);
}

/// "the last click wins": opening takes long enough to choose another one.
#[test]
fn only_the_last_one_asked_for_is_shown() {
    let mut tabs = open();
    let (slow, quick) = (tabs.ask_to_show(), tabs.ask_to_show());
    assert!(tabs.show_if_wanted(quick, "b"));
    assert!(!tabs.show_if_wanted(slow, "a"));
    assert_eq!(tabs.active(), Some("b"));
    let late = tabs.ask_to_show();
    tabs.go_home();
    assert!(!tabs.show_if_wanted(late, "a"));
    let late = tabs.ask_to_show();
    tabs.show("c");
    tabs.close("c");
    assert!(!tabs.show_if_wanted(late, "a"));
    assert_eq!(tabs.active(), Some("d"));
    let gone = tabs.ask_to_show();
    tabs.close("b");
    assert!(!tabs.show_if_wanted(gone, "b"));
}

/// Closing the tab in front is a choice as well, and the one that takes its
/// place must stay there.
#[test]
fn a_slow_one_does_not_come_to_the_front_after_closing() {
    let mut tabs = open();
    tabs.show("c");
    let late = tabs.ask_to_show();
    assert_eq!(tabs.close("c").show.as_deref(), Some("d"));
    assert!(!tabs.show_if_wanted(late, "a"));
    assert_eq!(tabs.active(), Some("d"));
    // One in the background is no such choice.
    let wanted = tabs.ask_to_show();
    tabs.close("b");
    assert!(tabs.show_if_wanted(wanted, "a"));
}

/// Where tabs land, for both interfaces: `app/ui/app/tabs.test.ts` reads it too.
fn cases(kind: &str) -> Vec<Value> {
    let cases: Value = serde_json::from_str(include_str!("../../../../app/ui/app/tab-cases.json")).unwrap();
    cases[kind].as_array().unwrap().clone()
}

/// The tabs of a case. Those with a slash are submodules of what is before it.
fn opened(names: &Value) -> Tabs {
    let mut tabs = Tabs::default();
    for name in names.as_str().unwrap().split(' ') {
        assert!(tabs.add(tab(name, name.rsplit_once('/').map(|(parent, _)| parent))));
    }
    assert_eq!(order(&tabs).join(" "), names.as_str().unwrap());
    tabs
}

fn number(value: &Value) -> f32 {
    value.as_f64().unwrap() as f32
}

fn pair(value: &Value) -> (f32, f32) {
    (number(&value[0]), number(&value[1]))
}

#[test]
fn moving_keeps_submodules_with_their_repository() {
    for case in cases("drops") {
        let drag = case["drag"].as_str().unwrap();
        let (lines, orders) = (case["lines"].as_array().unwrap(), case["orders"].as_array().unwrap());
        let count = opened(&case["open"]).tabs().len();
        assert_eq!((lines.len(), orders.len()), (count + 1, count + 1), "{case}");
        for (gap, (line, after)) in lines.iter().zip(orders).enumerate() {
            let mut tabs = opened(&case["open"]);
            tabs.show(order(&tabs)[0].to_owned().as_str());
            let (before, active) = (order(&tabs).join(" "), tabs.active().map(str::to_owned));
            let about = format!("{drag} to {gap} in {before}");
            assert_eq!(tabs.landing(drag, gap), line.as_u64().map(|line| line as usize), "{about}");
            assert_eq!(tabs.move_to(drag, gap), !after.is_null(), "{about}");
            assert_eq!(order(&tabs).join(" "), after.as_str().unwrap_or(&before), "{about}");
            assert_eq!(tabs.active().map(str::to_owned), active, "{about}");
        }
        // Tabs were closed since the place was looked up.
        assert_eq!(opened(&case["open"]).landing(drag, count + 1), None, "{case}");
    }
}

#[test]
fn a_step_passes_one_neighbour_with_its_submodules() {
    for case in cases("steps") {
        let path = case["move"].as_str().unwrap();
        for (back, side) in [(true, "left"), (false, "right")] {
            let mut tabs = opened(&case["open"]);
            let step = tabs.step(path, back);
            assert_eq!(step.is_some(), !case[side].is_null(), "{side}: {case}");
            if let Some(gap) = step {
                assert!(tabs.move_to(path, gap));
                assert_eq!(order(&tabs).join(" "), case[side].as_str().unwrap(), "{side}: {case}");
            }
        }
    }
}

#[test]
fn the_half_of_a_tab_says_on_which_side_of_it() {
    for case in cases("gaps") {
        let tabs: Vec<(f32, f32)> = case["tabs"].as_array().unwrap().iter().map(pair).collect();
        for at in case["at"].as_array().unwrap() {
            let (x, gap) = (number(&at[0]), at[1].as_u64().unwrap() as usize);
            assert_eq!(gap_at(x, pair(&case["seen"]), tabs.iter().copied()), gap, "{x}: {}", case["why"]);
        }
    }
}

#[test]
fn the_edges_pull_the_tabs_along() {
    for case in cases("pulls") {
        for at in case["at"].as_array().unwrap() {
            let (x, wanted) = pair(at);
            assert_eq!(pull(x, pair(&case["seen"])), wanted, "{x}: {}", case["why"]);
        }
    }
}

#[test]
fn a_ring_of_parents_loses_no_tab() {
    let ring = vec![tab("a", Some("b")), tab("b", Some("a")), tab("c", None), tab("d", Some("d"))];
    let paths: HashSet<String> = group(ring).into_iter().map(|tab| tab.path).collect();
    assert_eq!(paths.len(), 4);
    let mut tabs = Tabs::default();
    tabs.add(tab("a", Some("b")));
    tabs.add(tab("b", Some("a")));
    tabs.add(tab("c", None));
    assert_eq!(tabs.close_others("a").paths, ["c"]);
    assert_eq!(tabs.close("a").paths.len(), 2);
}

#[test]
fn ctrl_tab_goes_round() {
    let mut tabs = Tabs::default();
    assert_eq!(tabs.neighbour(false), None);
    tabs.add(tab("a", None));
    assert_eq!(tabs.neighbour(false), Some("a")); // from the start page
    tabs.show("a");
    assert_eq!(tabs.neighbour(false), None);
    tabs.add(tab("b", None));
    tabs.add(tab("c", None));
    assert_eq!((tabs.neighbour(false), tabs.neighbour(true)), (Some("b"), Some("c")));
    tabs.show("c");
    assert_eq!((tabs.neighbour(false), tabs.neighbour(true)), (Some("a"), Some("b")));
    // Defect 12 of the audit: the web interface goes to the one before the last.
    tabs.go_home();
    assert_eq!((tabs.neighbour(false), tabs.neighbour(true)), (Some("a"), Some("c")));
}

#[test]
fn a_tab_has_the_name_of_its_folder_or_the_one_it_was_given() {
    let mut tabs = Tabs::default();
    tabs.add(tab("C:\\src\\repo\\", None));
    assert_eq!(tabs.label("C:\\src\\repo\\"), "repo");
    tabs.set_alias("C:\\src\\repo\\", Some(" work "));
    assert_eq!(tabs.label("C:\\src\\repo\\"), "work");
    tabs.set_alias("C:\\src\\repo\\", Some("  "));
    assert_eq!(tabs.label("C:\\src\\repo\\"), "repo");
    assert_eq!((repo_name("/src/alpha"), repo_name("/")), ("alpha", "/"));
}

/// A repository on a drive that is not connected keeps its tab. The web
/// interface drops it from the session for good.
#[test]
fn a_repository_that_is_not_there_keeps_its_place() {
    let mut tabs = open();
    tabs.set_missing("c", true);
    tabs.show("b");
    assert!(tabs.is_missing("c") && !tabs.is_missing("b"));
    assert_eq!(tabs.session().tabs.len(), 6);
    assert_eq!(tabs.top_level().count(), 3); // nothing to fetch there
    tabs.set_missing("c", false);
    assert!(!tabs.is_missing("c"));
    tabs.set_missing("c", true);
    tabs.close("c");
    tabs.add(tab("c", None));
    assert!(!tabs.is_missing("c"));
}

#[test]
fn a_repository_known_by_another_path_keeps_its_place() {
    let mut tabs = open();
    assert!(tabs.show("b"));
    assert!(tabs.set_path("b", "B") && tabs.set_path("a", "a"));
    assert_eq!(order(&tabs), ["a", "B", "b/sub", "b/sub/deep", "c", "d"]);
    assert_eq!((tabs.active(), tabs.get("b/sub").unwrap().parent.as_deref()), (Some("B"), Some("B")));
    assert!(!tabs.set_path("c", "d"), "it is open already");
    assert_eq!((order(&tabs).len(), tabs.active()), (6, Some("B")));

    // Two saved paths lead to the same one: that is what the user looked at.
    tabs.show("c");
    let asked = tabs.ask_to_show();
    assert!(!tabs.set_path("c", "d"));
    assert_eq!(tabs.active(), Some("d"));
    tabs.close("c");
    assert_eq!(tabs.active(), Some("d"));
    assert!(tabs.show_if_wanted(asked, "a"), "what is still opening comes to the front");
}

#[test]
fn another_profile_starts_without_tabs() {
    let mut tabs = open();
    tabs.show("a");
    tabs.set_missing("a", true);
    let slow = tabs.ask_to_show();
    assert_eq!(tabs.reset().len(), 6);
    assert_eq!(tabs.session(), Session::default());
    tabs.add(tab("a", None));
    assert!(!tabs.show_if_wanted(slow, "a"));
    assert!(!tabs.is_missing("a"));
}

mod saving {
    use super::*;

    fn session(active: &str) -> Session {
        Session { tabs: vec![tab("a", None), tab("b", None)], active: Some(active.into()) }
    }

    #[test]
    fn is_due_at_once_and_only_for_something_new() {
        let mut saving = Saving::new(session("a"));
        assert_eq!((saving.due(1000), saving.take(1000, &session("b"))), (None, None));
        saving.changed(1000);
        saving.changed(1000);
        assert_eq!(saving.due(1000), Some(0));
        assert_eq!(saving.take(1000, &session("b")), Some(session("b")));
        assert_eq!(saving.due(1000), None);
        assert!(!saving.saved(1000, true));
        saving.changed(2000);
        assert_eq!(saving.take(2000, &session("b")), None); // the same as before
        assert_eq!(saving.due(2000), None);
    }

    /// Defect 10 of the audit: a session that could not be saved counted as saved.
    #[test]
    fn tries_again_and_tells_only_once() {
        let mut saving = Saving::new(session("a"));
        saving.changed(0);
        let mut now = 0;
        let mut waits = vec![];
        for attempt in 0..9 {
            assert_eq!(saving.take(now, &session("b")), Some(session("b")));
            assert_eq!(saving.saved(now, false), attempt == 0);
            waits.push(saving.due(now).unwrap());
            now += saving.due(now).unwrap();
        }
        assert_eq!(waits, [800, 1600, 3200, 6400, 12_800, 25_600, 30_000, 30_000, 30_000]);
        assert!(saving.take(now, &session("b")).is_some());
        assert!(!saving.saved(now, true));
        assert_eq!(saving.rest(&session("b")), None);
        // The next trouble is a new one.
        saving.changed(now);
        assert!(saving.take(now, &session("a")).is_some());
        assert!(saving.saved(now, false));
    }

    /// The other half: what was not saved yet was lost when GitGud was closed.
    #[test]
    fn saves_the_rest_before_the_end() {
        let mut saving = Saving::new(session("a"));
        assert_eq!(saving.rest(&session("a")), None);
        saving.changed(0);
        assert_eq!(saving.rest(&session("b")), Some(session("b")));
        // Even while the same is on its way, because it may not arrive.
        assert!(saving.take(0, &session("b")).is_some());
        assert_eq!(saving.rest(&session("b")), Some(session("b")));
    }

    /// Otherwise what is on its way would be the last to arrive.
    #[test]
    fn saves_the_rest_after_what_is_on_its_way() {
        let mut saving = Saving::new(session("a"));
        saving.changed(0);
        assert!(saving.take(0, &session("b")).is_some());
        saving.changed(500);
        assert_eq!(saving.rest(&session("a")), Some(session("a")));
    }

    #[test]
    fn a_change_while_saving_is_saved_after_it() {
        let mut saving = Saving::new(session("a"));
        saving.changed(0);
        assert!(saving.take(0, &session("b")).is_some());
        saving.changed(500);
        assert_eq!(saving.take(500, &session("a")), None); // one at a time, or they could arrive in the wrong order
        assert_eq!(saving.due(500), None);
        assert!(!saving.saved(1000, true));
        assert_eq!(saving.due(1000), Some(0));
        assert_eq!(saving.take(1000, &session("a")), Some(session("a")));
    }
}
