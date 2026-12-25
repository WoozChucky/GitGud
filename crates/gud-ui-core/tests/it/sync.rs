//! `sync.test.ts`, with a clock that the test moves.

use gud_git::StatusReport;
use gud_ui_core::sync::*;

use crate::{oid, status};

const MINUTE: i64 = 60_000;
const START: i64 = 1_800_000_000_000;

struct Bench {
    schedule: Schedule,
    now: i64,
    minutes: u32,
    active: &'static str,
    has_remotes: bool,
    busy: bool,
    visible: bool,
    online: bool,
    switching: bool,
    answer: Result<bool, &'static str>,
    fetches: Vec<String>,
    polls: usize,
}

impl Bench {
    fn new() -> Self {
        Bench {
            schedule: Schedule::new(START),
            now: START,
            minutes: 1,
            active: "/src/alpha",
            has_remotes: true,
            busy: false,
            visible: true,
            online: true,
            switching: false,
            answer: Ok(true),
            fetches: vec![],
            polls: 0,
        }
    }
    fn tick(&mut self) -> Option<String> {
        let active = Active { path: self.active, has_remotes: self.has_remotes, busy: self.busy };
        let tick = self.schedule.tick(
            self.now,
            &Situation {
                minutes: self.minutes,
                visible: self.visible,
                online: self.online,
                switching: self.switching,
                active: Some(active),
            },
        );
        self.polls += usize::from(tick.poll);
        self.fetches.extend(tick.fetch.clone());
        tick.fetch
    }
    /// Time goes by, then a tick, and its fetch ends at once.
    fn pass(&mut self, time: i64) {
        self.now += time;
        if let Some(path) = self.tick() {
            self.schedule.finish(&path, self.now, self.answer);
        }
    }
    fn error(&self) -> Option<&str> {
        self.schedule.last_look("/src/alpha")?.error.as_deref()
    }
}

#[test]
fn fetches_the_open_repository_at_once_then_once_per_interval() {
    let mut bench = Bench::new();
    bench.pass(0);
    bench.pass(30_000);
    assert_eq!(bench.fetches, ["/src/alpha"]);
    let look = bench.schedule.last_look("/src/alpha").unwrap();
    assert_eq!((look.at, &look.error), (START, &None));
    bench.pass(30_000);
    assert_eq!(bench.fetches.len(), 2);
    bench.active = "/src/beta";
    bench.pass(5_000);
    assert_eq!(bench.fetches.last().unwrap(), "/src/beta");
    assert_eq!(bench.polls, 1);
}

#[test]
fn does_nothing_when_switched_off_out_of_sight_offline_or_without_remotes() {
    let mut bench = Bench::new();
    for (switch, value) in [
        ((|bench: &mut Bench, off| bench.minutes = if off { 0 } else { 1 }) as fn(&mut Bench, bool), true),
        (|bench, off| bench.visible = !off, true),
        (|bench, off| bench.online = !off, true),
        (|bench, off| bench.switching = off, true),
    ] {
        switch(&mut bench, value);
        bench.pass(MINUTE);
        switch(&mut bench, false);
    }
    assert_eq!((bench.fetches.len(), bench.polls), (0, 0));
    bench.has_remotes = false;
    bench.pass(MINUTE);
    assert_eq!((bench.fetches.len(), bench.polls), (0, 1));
}

#[test]
fn keeps_out_of_the_way_of_commands_and_a_fetch_by_hand_counts() {
    let mut bench = Bench::new();
    bench.busy = true;
    bench.pass(MINUTE);
    assert!(bench.fetches.is_empty());
    bench.busy = false;
    bench.schedule.fetched("/src/alpha", bench.now);
    bench.pass(30_000);
    assert!(bench.fetches.is_empty());
    bench.pass(30_000);
    assert_eq!(bench.fetches.len(), 1);
}

#[test]
fn tells_when_the_fetch_brought_commits_for_the_current_branch_and_only_then() {
    let at = |behind, head: u64, upstream: Option<&str>| StatusReport {
        behind,
        head_oid: Some(oid(head)),
        upstream: upstream.map(str::to_owned),
        ..status(vec![])
    };
    let main = Some("origin/main");
    assert_eq!(arrived(&at(0, 1, main), &at(0, 1, main)), None);
    let news = arrived(&at(0, 1, main), &at(2, 1, main)).unwrap();
    assert_eq!((news.upstream.as_str(), news.count), ("origin/main", 2));
    assert_eq!(arrived(&at(2, 1, main), &at(2, 1, main)), None);
    // Something else than the fetch changed it.
    assert_eq!(arrived(&at(2, 1, main), &at(9, 5, main)), None);
    assert_eq!(arrived(&at(0, 1, main), &at(3, 1, Some("origin/other"))), None);
    assert_eq!(arrived(&at(0, 1, None), &at(3, 1, main)), None);
}

#[test]
fn tells_the_reason_of_a_failure_and_tries_less_often_until_one_works() {
    let mut bench = Bench::new();
    bench.answer = Err("fatal: could not read Username\nhint: x");
    bench.pass(0);
    assert_eq!(bench.error(), Some("fatal: could not read Username"));
    bench.pass(MINUTE);
    assert_eq!(bench.fetches.len(), 1);
    bench.pass(MINUTE);
    assert_eq!(bench.fetches.len(), 2);
    for _ in 0..60 {
        bench.pass(MINUTE);
    }
    assert!(bench.fetches.len() < 8, "{}", bench.fetches.len());
    bench.answer = Ok(true);
    bench.pass(15 * MINUTE);
    assert_eq!(bench.error(), None);
    let before = bench.fetches.len();
    bench.pass(MINUTE);
    assert_eq!(bench.fetches.len(), before + 1);
}

/// Failures never make it look more often than the user wants.
#[test]
fn a_long_interval_stays_after_failures() {
    let mut bench = Bench::new();
    (bench.minutes, bench.answer) = (30, Err("fatal: x"));
    bench.pass(0);
    bench.pass(20 * MINUTE);
    assert_eq!(bench.fetches.len(), 1);
    bench.pass(10 * MINUTE);
    assert_eq!(bench.fetches.len(), 2);
}

/// "`false`: another command has the remotes. Nothing is noted."
#[test]
fn tries_again_at_the_next_tick_when_a_command_has_the_remotes() {
    let mut bench = Bench::new();
    bench.answer = Ok(false);
    bench.pass(0);
    assert!(bench.schedule.last_look("/src/alpha").is_none());
    bench.pass(5_000);
    assert_eq!(bench.fetches.len(), 2);
}

#[test]
fn never_fetches_twice_at_once() {
    let mut bench = Bench::new();
    assert!(bench.tick().is_some());
    bench.active = "/src/beta";
    bench.now += 10 * MINUTE;
    assert!(bench.tick().is_none());
    // The answer is what frees the way, also when nobody wants it any more.
    assert!(!bench.schedule.finish("/src/alpha", bench.now, Err("closed")));
    assert_eq!(bench.tick().as_deref(), Some("/src/beta"));
}

#[test]
fn a_clock_that_is_set_back_does_not_stop_it() {
    let mut bench = Bench::new();
    bench.pass(0);
    bench.pass(-24 * 60 * MINUTE);
    assert_eq!((bench.fetches.len(), bench.polls), (2, 1));
}

/// It is the same folder, with the same commits in it.
#[test]
fn what_was_fetched_counts_in_the_next_profile_and_what_failed_does_not() {
    let mut bench = Bench::new();
    bench.pass(0);
    bench.pass(30_000);
    bench.schedule.next_profile(bench.now);
    assert_eq!(bench.schedule.last_look("/src/alpha").map(|look| look.at), Some(START));
    bench.pass(0);
    assert_eq!(bench.fetches.len(), 1, "half a minute ago");
    bench.answer = Err("no such login");
    bench.pass(30_000);
    assert!(bench.error().is_some());
    bench.schedule.next_profile(bench.now);
    assert_eq!(bench.schedule.last_look("/src/alpha"), None);
    // One of the last profile runs, and holds up nobody.
    assert!(bench.tick().is_some());
    bench.schedule.next_profile(bench.now);
    assert!(bench.tick().is_some());
}
