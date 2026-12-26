//! Finds pull requests and issues that were opened since the last look, in
//! every open repository. Hosts only ever count up, so one number for each
//! list is enough to remember, also across restarts.

use std::collections::BTreeMap;

use gud_store::NotifySettings;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{since, Millis, Save};

/// Followed by the profile.
const KEY: &str = "gg.news.";
const WAIT: Millis = 5 * 60_000;
/// How many of the newest to ask the host for.
pub const LIST_LENGTH: u32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Pulls,
    Issues,
}

/// What the news needs to know of a pull request or an issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: String,
}

/// Names a repository at its host: `provider` with the address of its own
/// server, if it is one, and the name of the repository. Saved, also by the web
/// interface. Hosts do not tell upper from lower case.
pub fn place(provider: &str, server: Option<&str>, owner: &str, name: &str) -> String {
    [Some(provider), server, Some(&format!("{owner}/{name}"))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The highest number seen of each kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    /// The [`place`] they were seen at. The remote can be changed to another
    /// one. None when an older version has saved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pulls: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    issues: Option<u64>,
}

impl Seen {
    fn of(&mut self, kind: Kind) -> &mut Option<u64> {
        match kind {
            Kind::Pulls => &mut self.pulls,
            Kind::Issues => &mut self.issues,
        }
    }
}

/// The highest number from now on, and what is new, oldest first. The first
/// look only learns where things stand.
pub fn merge(before: Option<u64>, items: Vec<Item>) -> (u64, Vec<Item>) {
    let highest = items.iter().map(|item| item.number).chain(before).max().unwrap_or(0);
    let mut fresh = items;
    fresh.retain(|item| before.is_some_and(|before| item.number > before));
    fresh.sort_by_key(|item| item.number);
    (highest, fresh)
}

/// What is left of a profile that was deleted. Older versions use its id again,
/// and the next one must not inherit from it.
pub fn forget(profile: &str) -> Save {
    Save { key: format!("{KEY}{profile}"), value: Value::Null }
}

/// A round of questions to the hosts.
#[derive(Debug)]
pub struct Look {
    pub id: u64,
    /// Repository and list; ask for the open ones, [`LIST_LENGTH`] of them.
    pub questions: Vec<(String, Kind)>,
    pub save: Option<Save>,
}

#[derive(Debug, Default)]
pub struct Told {
    /// To tell the user about, oldest first.
    pub fresh: Vec<Item>,
    pub save: Option<Save>,
}

#[derive(Debug, Default)]
pub struct News {
    profile: Option<String>,
    /// By folder. What was seen at an earlier remote is kept under the name of
    /// that one.
    seen: BTreeMap<String, Seen>,
    looks: u64,
    running: Option<u64>,
    last: Option<Millis>,
}

impl News {
    /// Another profile is shown, with what was saved for it. Answers for the
    /// one before are dropped, and the next look can start at once.
    pub fn load(&mut self, profile: &str, saved: Option<&Value>) {
        let repos = saved.and_then(Value::as_object).into_iter().flatten();
        self.seen =
            repos.map(|(path, seen)| (path.clone(), Seen::deserialize(seen).unwrap_or_default())).collect();
        self.profile = Some(profile.to_owned());
        (self.running, self.last) = (None, None);
    }

    /// Starts a look when it is time for one. Call this whenever the hosts may
    /// have news, but not while the window is out of sight; `minutes` is the
    /// user's setting, 0 for never.
    pub fn begin(
        &mut self,
        now: Millis,
        minutes: u32,
        paths: &[String],
        wanted: &NotifySettings,
    ) -> Option<Look> {
        let early = self.last.is_some_and(|last| since(last, now) < WAIT);
        if self.profile.is_none() || self.running.is_some() || minutes == 0 || early {
            return None;
        }
        self.looks += 1;
        (self.running, self.last) = (Some(self.looks), Some(now));
        let mut questions = Vec::new();
        let kinds = [(Kind::Pulls, wanted.pulls), (Kind::Issues, wanted.issues)];
        for path in paths {
            questions
                .extend(kinds.iter().filter(|(_, wanted)| *wanted).map(|(kind, _)| (path.clone(), *kind)));
        }
        // Switched on again, it starts from where things stand then.
        let mut is_forgotten = false;
        for (kind, _) in kinds.iter().filter(|(_, wanted)| !wanted) {
            for seen in self.seen.values_mut() {
                is_forgotten |= seen.of(*kind).take().is_some();
            }
        }
        let save = if is_forgotten { self.saved() } else { None };
        Some(Look { id: self.looks, questions, save })
    }

    /// What a host answered, and the [`place`] it is about. None when it did
    /// not: not connected, not supported or offline. The next look may do better.
    pub fn answer(&mut self, look: u64, path: &str, kind: Kind, found: Option<(String, Vec<Item>)>) -> Told {
        let found = found.filter(|_| self.running == Some(look));
        let Some((at, items)) = found else { return Told::default() };
        let mine = self.seen.entry(path.to_owned()).or_default();
        let is_other = mine.at.as_ref() != Some(&at);
        if is_other {
            let before = match &mine.at {
                Some(_) => std::mem::take(mine),
                None => Seen::default(),
            };
            mine.at = Some(at.clone());
            // It can become the origin again.
            if let Some(name) = before.at.clone() {
                let kept = self.seen.entry(name).or_default();
                *kept = Seen {
                    at: before.at,
                    pulls: kept.pulls.max(before.pulls),
                    issues: kept.issues.max(before.issues),
                };
            }
        }
        // The same repository can be open in several folders. What was told for
        // one of them is no news for the others.
        let there = self.seen.values_mut().filter(|seen| seen.at.as_ref() == Some(&at));
        let before = there.filter_map(|seen| *seen.of(kind)).max();
        let (highest, fresh) = merge(before, items);
        let save = self.remember(path, kind, highest);
        Told { fresh, save: if is_other { self.saved() } else { save } }
    }

    pub fn is_looking(&self) -> bool {
        self.running.is_some()
    }

    /// All questions of the look were answered.
    pub fn end(&mut self, look: u64) {
        if self.running == Some(look) {
            self.running = None;
        }
    }

    /// One that the user has just opened is no news to them.
    pub fn known(&mut self, path: &str, kind: Kind, number: u64) -> Option<Save> {
        let before = (*self.seen.get_mut(path)?.of(kind))?;
        self.remember(path, kind, before.max(number))
    }

    fn remember(&mut self, path: &str, kind: Kind, number: u64) -> Option<Save> {
        let before = self.seen.entry(path.to_owned()).or_default().of(kind).replace(number);
        if before == Some(number) {
            None
        } else {
            self.saved()
        }
    }

    fn saved(&self) -> Option<Save> {
        let value = serde_json::to_value(&self.seen).ok()?;
        Some(Save { key: format!("{KEY}{}", self.profile.as_deref()?), value })
    }
}
