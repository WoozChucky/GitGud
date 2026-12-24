//! `news.test.ts`, with a clock that the test moves.

use gud_store::NotifySettings;
use gud_ui_core::news::*;
use serde_json::{json, Value};

const ALPHA: &str = "/src/alpha";

fn item(number: u64) -> Item {
    Item { number, title: format!("T{number}"), author: "ann".into(), url: format!("https://x/{number}") }
}

struct Bench {
    news: News,
    now: i64,
    wanted: NotifySettings,
    /// What the host answers; `None` is a failure.
    pulls: Option<Vec<u64>>,
    issues: Option<Vec<u64>>,
    saved: Option<Value>,
    asked: Vec<Kind>,
    found: Vec<(Kind, Vec<u64>)>,
}

impl Bench {
    fn new() -> Self {
        let mut news = News::default();
        news.load("default", None);
        let wanted = NotifySettings { commits: true, pulls: true, issues: true };
        let (pulls, issues) = (Some(vec![7, 3]), Some(vec![]));
        Bench {
            news,
            now: 1_800_000_000_000,
            wanted,
            pulls,
            issues,
            saved: None,
            asked: vec![],
            found: vec![],
        }
    }
    fn look(&mut self) {
        let Some(look) = self.news.begin(self.now, 1, &[ALPHA.into()], &self.wanted) else { return };
        self.save(look.save);
        for (path, kind) in look.questions {
            self.asked.push(kind);
            let numbers = if kind == Kind::Pulls { &self.pulls } else { &self.issues };
            let items = numbers.as_ref().map(|numbers| numbers.iter().copied().map(item).collect());
            let told = self.news.answer(look.id, &path, kind, items);
            self.save(told.save);
            if !told.fresh.is_empty() {
                self.found.push((kind, told.fresh.iter().map(|item| item.number).collect()));
            }
        }
        self.news.end(look.id);
    }
    fn later(&mut self) {
        self.now += 5 * 60_000;
        self.look();
    }
    fn save(&mut self, save: Option<gud_ui_core::Save>) {
        if let Some(save) = save {
            assert_eq!(save.key, "gg.news.default");
            self.saved = Some(save.value);
        }
    }
}

#[test]
fn learns_where_things_stand_first_then_tells_about_newer_ones_once_oldest_first() {
    let mut bench = Bench::new();
    bench.look();
    assert!(bench.found.is_empty());
    assert_eq!(bench.saved, Some(json!({ ALPHA: { "pulls": 7, "issues": 0 } })));
    bench.pulls = Some(vec![9, 8, 3]);
    bench.issues = Some(vec![1]);
    bench.look();
    assert!(bench.found.is_empty()); // too soon to ask again
    bench.later();
    bench.later();
    assert_eq!(bench.found, [(Kind::Pulls, vec![8, 9]), (Kind::Issues, vec![1])]);
}

#[test]
fn tells_about_what_was_opened_while_the_app_was_closed() {
    let mut bench = Bench::new();
    bench.look();
    let saved = bench.saved.clone();
    bench.news = News::default();
    bench.news.load("default", saved.as_ref());
    bench.pulls = Some(vec![8]);
    bench.look();
    assert_eq!(bench.found, [(Kind::Pulls, vec![8])]);
}

#[test]
fn leaves_out_what_the_user_opened_and_stays_quiet_when_the_host_does_not_answer() {
    let mut bench = Bench::new();
    assert!(bench.news.known(ALPHA, Kind::Pulls, 8).is_none()); // nothing learnt yet
    bench.look();
    let save = bench.news.known(ALPHA, Kind::Pulls, 8);
    assert!(save.is_some());
    assert!(bench.news.known(ALPHA, Kind::Pulls, 2).is_none());
    bench.pulls = None;
    bench.later();
    bench.pulls = Some(vec![8, 7]);
    bench.later();
    assert!(bench.found.is_empty());
}

#[test]
fn asks_only_for_what_is_wanted_and_starts_afresh_when_that_is_switched_on_again() {
    let mut bench = Bench::new();
    bench.look();
    bench.wanted.pulls = false;
    bench.asked.clear();
    bench.later();
    assert_eq!(bench.asked, [Kind::Issues]);
    assert_eq!(bench.saved, Some(json!({ ALPHA: { "issues": 0 } })));
    bench.wanted.pulls = true;
    bench.pulls = Some(vec![20]);
    bench.later();
    assert!(bench.found.is_empty());
}

#[test]
fn drops_an_answer_that_belongs_to_the_previous_profile() {
    let mut bench = Bench::new();
    bench.look();
    bench.now += 5 * 60_000;
    let look = bench.news.begin(bench.now, 1, &[ALPHA.into()], &bench.wanted).unwrap();
    bench.news.load("work", None);
    let told = bench.news.answer(look.id, ALPHA, Kind::Pulls, Some(vec![item(8)]));
    assert!(told.fresh.is_empty() && told.save.is_none());
}

/// Defect 6 of the audit: after a switch, news came one round later. The look
/// of the previous profile may still be waiting for its host.
#[test]
fn looks_right_after_a_profile_switch() {
    let mut bench = Bench::new();
    let old = bench.news.begin(bench.now, 1, &[ALPHA.into()], &bench.wanted).unwrap();
    assert!(bench.news.begin(bench.now + 600_000, 1, &[ALPHA.into()], &bench.wanted).is_none()); // one at a time
    bench.news.load("work", Some(&json!({ ALPHA: { "pulls": 1 } })));
    let new = bench.news.begin(bench.now, 1, &[ALPHA.into()], &bench.wanted).unwrap();
    bench.news.end(old.id);
    assert_eq!(bench.news.answer(new.id, ALPHA, Kind::Pulls, Some(vec![item(2)])).fresh, [item(2)]);
}

#[test]
fn does_not_look_without_a_profile_or_when_switched_off() {
    let mut news = News::default();
    let all = NotifySettings { commits: true, pulls: true, issues: true };
    assert!(news.begin(0, 1, &[ALPHA.into()], &all).is_none());
    news.load("default", Some(&json!("nonsense")));
    assert!(news.begin(0, 0, &[ALPHA.into()], &all).is_none());
    assert!(news.begin(0, 1, &[ALPHA.into()], &all).is_some());
}

/// Defect 11 of the audit.
#[test]
fn the_numbers_of_a_deleted_profile_go_with_it() {
    let save = forget("work");
    assert_eq!((save.key.as_str(), save.value), ("gg.news.work", Value::Null));
}
