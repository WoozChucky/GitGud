//! When to look for news without being asked: fetches the open repository and
//! has its pull requests and issues reload. Rests while the window is out of
//! sight.

use std::collections::HashMap;

use gud_git::StatusReport;

use crate::repo::{head, Failure};
use crate::{since, Millis};

/// How often to call [`Schedule::tick`]; also when the window gets the focus
/// and when the network is back.
pub const TICK: Millis = 5_000;
const MINUTE: Millis = 60_000;
/// Remotes that keep failing are asked less and less, up to this often.
const LONGEST_WAIT: Millis = 15 * MINUTE;

/// What the last look at the remotes of a repository gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub at: Millis,
    pub error: Option<String>,
    failures: u32,
}

/// The repository in front.
#[derive(Debug, Clone, Copy)]
pub struct Active<'a> {
    pub path: &'a str,
    pub has_remotes: bool,
    /// One of the user's own commands is running there.
    pub busy: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Situation<'a> {
    /// Between two looks; 0 = only when asked.
    pub minutes: u32,
    pub visible: bool,
    pub online: bool,
    /// The profile is being changed.
    pub switching: bool,
    pub active: Option<Active<'a>>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tick {
    /// Have the lists reload that come from a host, and look for news.
    pub poll: bool,
    /// Fetch this repository in the background, then call
    /// [`Schedule::finish`], whatever happens.
    pub fetch: Option<String>,
}

#[derive(Debug)]
pub struct Schedule {
    looks: HashMap<String, Look>,
    polled: Millis,
    fetching: bool,
}

impl Schedule {
    pub fn new(now: Millis) -> Self {
        Schedule { looks: HashMap::new(), polled: now, fetching: false }
    }

    /// Another profile shows. What was fetched is there whoever asked for it, but
    /// what failed may work with other logins. A fetch that still runs is one of
    /// the last profile: tell [`fetched`](Self::fetched) if it works.
    pub fn next_profile(&mut self, now: Millis) {
        self.looks.retain(|_, look| look.error.is_none());
        (self.polled, self.fetching) = (now, false);
    }

    pub fn last_look(&self, path: &str) -> Option<&Look> {
        self.looks.get(path)
    }

    pub fn tick(&mut self, now: Millis, situation: &Situation) -> Tick {
        let wait = Millis::from(situation.minutes) * MINUTE;
        if wait == 0 || !situation.visible || !situation.online || situation.switching {
            return Tick::default();
        }
        let poll = since(self.polled, now) >= wait;
        if poll {
            self.polled = now;
        }
        let ready = situation.active.filter(|repo| repo.has_remotes && !repo.busy && !self.fetching);
        let due = ready.filter(|repo| {
            self.looks.get(repo.path).is_none_or(|last| {
                let longer = wait.saturating_mul(1 << last.failures.min(20)).min(LONGEST_WAIT);
                since(last.at, now) >= wait.max(longer)
            })
        });
        self.fetching |= due.is_some();
        Tick { poll, fetch: due.map(|repo| repo.path.to_owned()) }
    }

    /// The background fetch is over. `Ok(false)` when it did not take place
    /// because a command of the user has the remotes: the next tick tries
    /// again. True when it worked; then see what [`arrived`].
    pub fn finish(&mut self, path: &str, now: Millis, result: Result<bool, &str>) -> bool {
        self.fetching = false;
        match result {
            Ok(true) => self.fetched(path, now),
            Ok(false) => {}
            Err(text) => {
                let failures = self.looks.get(path).map_or(0, |last| last.failures).saturating_add(1);
                let error = Some(Failure::new(text).reason().to_owned());
                self.looks.insert(path.to_owned(), Look { at: now, error, failures });
            }
        }
        result == Ok(true)
    }

    /// A fetch that the user asked for worked, so none is needed now.
    pub fn fetched(&mut self, path: &str, now: Millis) {
        self.looks.insert(path.to_owned(), Look { at: now, error: None, failures: 0 });
    }
}

/// `count` commits of the upstream are not here yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrived {
    pub upstream: String,
    pub count: u32,
}

/// What a fetch brought for the current branch, from the status before and
/// after it. On another branch or commit, being behind says nothing about the
/// fetch.
pub fn arrived(before: &StatusReport, after: &StatusReport) -> Option<Arrived> {
    let upstream = after.upstream.as_ref()?;
    let same = before.upstream.as_ref() == Some(upstream) && head(before) == head(after);
    let count = u32::try_from(after.behind).ok()?;
    (same && after.behind > before.behind).then(|| Arrived { upstream: upstream.clone(), count })
}
