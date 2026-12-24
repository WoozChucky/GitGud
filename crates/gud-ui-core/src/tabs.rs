//! The open repositories, and what is remembered of them.

use std::collections::HashSet;

use gud_store::{Session, SessionTab};

use crate::{since, Millis};

/// The last part of a path.
pub fn repo_name(path: &str) -> &str {
    let whole = path.trim_end_matches(['/', '\\']);
    whole.rsplit(['/', '\\']).next().filter(|name| !name.is_empty()).unwrap_or(path)
}

/// Submodules follow the repository they belong to.
pub fn group(tabs: Vec<SessionTab>) -> Vec<SessionTab> {
    let open: HashSet<String> = tabs.iter().map(|tab| tab.path.clone()).collect();
    let mut rest: Vec<Option<SessionTab>> = tabs.into_iter().map(Some).collect();
    let mut sorted: Vec<SessionTab> = Vec::with_capacity(rest.len());
    let is_child = |tab: &SessionTab| tab.parent.as_ref().is_some_and(|parent| open.contains(parent));
    // First those that belong to none, then whatever is left in a ring.
    for first in [true, false] {
        for at in 0..rest.len() {
            let Some(slot) = rest.get_mut(at) else { continue };
            let Some(tab) = slot.take_if(|tab| !first || !is_child(tab)) else { continue };
            let mut todo = vec![tab];
            while let Some(tab) = todo.pop() {
                let of_this = |other: &mut SessionTab| other.parent.as_ref() == Some(&tab.path);
                let children: Vec<_> = rest.iter_mut().filter_map(|slot| slot.take_if(of_this)).collect();
                todo.extend(children.into_iter().rev());
                sorted.push(tab);
            }
        }
    }
    sorted
}

/// What to show after these were closed, when the one in front is among them:
/// the repository a submodule belongs to, else the tab that takes the place.
pub fn next_after_close<'a>(
    tabs: &'a [SessionTab],
    closing: &HashSet<&str>,
    active: &str,
) -> Option<&'a SessionTab> {
    let is_closing = |tab: &SessionTab| closing.contains(tab.path.as_str());
    let rest: Vec<&SessionTab> = tabs.iter().filter(|tab| !is_closing(tab)).collect();
    let parent = tabs.iter().find(|tab| tab.path == active).and_then(|tab| tab.parent.as_ref());
    let place = tabs.iter().position(is_closing).unwrap_or(0);
    let belongs_to = rest.iter().find(|tab| Some(&tab.path) == parent);
    belongs_to.or_else(|| rest.get(place)).or_else(|| rest.last()).copied()
}

/// What to do after closing: tell the core about `paths`, and refresh `show`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Closed {
    pub paths: Vec<String>,
    /// The tab that came to the front.
    pub show: Option<String>,
}

/// From a click on a repository until it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wish(u64);

#[derive(Debug, Default)]
pub struct Tabs {
    tabs: Vec<SessionTab>,
    active: Option<String>,
    /// Could not be opened, such as on a drive that is not connected.
    missing: HashSet<String>,
    wishes: u64,
}

impl Tabs {
    pub fn tabs(&self) -> &[SessionTab] {
        &self.tabs
    }

    /// The path in front; None on the start page.
    pub fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub fn get(&self, path: &str) -> Option<&SessionTab> {
        self.tabs.iter().find(|tab| tab.path == path)
    }

    pub fn session(&self) -> Session {
        Session { tabs: self.tabs.clone(), active: self.active.clone() }
    }

    /// Those to fetch or pull together. A submodule stays on the commit that
    /// its repository asks for.
    pub fn top_level(&self) -> impl Iterator<Item = &SessionTab> {
        self.tabs.iter().filter(|tab| tab.parent.is_none() && !self.is_missing(&tab.path))
    }

    pub fn label(&self, path: &str) -> String {
        let alias = self.get(path).and_then(|tab| tab.alias.clone()).filter(|alias| !alias.is_empty());
        alias.unwrap_or_else(|| repo_name(path).to_owned())
    }

    /// False when it is open already.
    pub fn add(&mut self, tab: SessionTab) -> bool {
        let is_new = self.get(&tab.path).is_none();
        if is_new {
            self.tabs.push(tab);
            self.regroup();
        }
        is_new
    }

    fn regroup(&mut self) {
        self.tabs = group(std::mem::take(&mut self.tabs));
    }

    // ---- which one is in front ----

    /// Before opening a repository, which can take long enough for the user to
    /// choose another one.
    pub fn ask_to_show(&mut self) -> Wish {
        self.wishes += 1;
        Wish(self.wishes)
    }

    /// False when the user went somewhere else in the meantime, or closed it.
    pub fn show_if_wanted(&mut self, wish: Wish, path: &str) -> bool {
        let wanted = wish.0 == self.wishes && self.get(path).is_some();
        if wanted {
            self.active = Some(path.to_owned());
        }
        wanted
    }

    pub fn show(&mut self, path: &str) -> bool {
        let wish = self.ask_to_show();
        self.show_if_wanted(wish, path)
    }

    /// The start page; the tabs stay.
    pub fn go_home(&mut self) {
        self.ask_to_show();
        self.active = None;
    }

    /// What Ctrl+Tab shows, or Ctrl+Shift+Tab with `back`. From the start page
    /// that is the first tab or the last one.
    pub fn neighbour(&self, back: bool) -> Option<&str> {
        let count = self.tabs.len();
        let here = self.active().and_then(|active| self.tabs.iter().position(|tab| tab.path == active));
        let next = match (here, back) {
            (None, false) => 0,
            (None, true) => count.checked_sub(1)?,
            (Some(at), false) => (at + 1) % count,
            (Some(at), true) => (at + count - 1) % count,
        };
        self.tabs.get(next).map(|tab| tab.path.as_str()).filter(|path| Some(*path) != self.active())
    }

    // ---- closing ----

    /// The repository and the submodules opened from it.
    fn family(&self, path: &str) -> HashSet<String> {
        let mut family = HashSet::from([path.to_owned()]);
        let mut size = 0;
        while size < family.len() {
            size = family.len();
            let of_these =
                |tab: &&SessionTab| tab.parent.as_ref().is_some_and(|parent| family.contains(parent));
            let found: Vec<String> = self.tabs.iter().filter(of_these).map(|tab| tab.path.clone()).collect();
            family.extend(found);
        }
        family
    }

    /// Together with its submodules.
    pub fn close(&mut self, path: &str) -> Closed {
        let family = self.family(path);
        self.close_all(|tab| family.contains(&tab.path))
    }

    /// Keeps the tab, its submodules, and the repositories it sits under.
    pub fn close_others(&mut self, path: &str) -> Closed {
        let mut keep = self.family(path);
        let mut above = self.get(path).and_then(|tab| tab.parent.clone());
        while let Some(parent) = above {
            above = self.get(&parent).and_then(|tab| tab.parent.clone()).filter(|next| !keep.contains(next));
            keep.insert(parent);
        }
        self.close_all(|tab| !keep.contains(&tab.path))
    }

    fn close_all(&mut self, which: impl Fn(&SessionTab) -> bool) -> Closed {
        let paths: Vec<String> =
            self.tabs.iter().filter(|tab| which(tab)).map(|tab| tab.path.clone()).collect();
        let closing: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let mut show = None;
        if let Some(active) = self.active.take_if(|active| closing.contains(active.as_str())) {
            show = next_after_close(&self.tabs, &closing, &active).map(|tab| tab.path.clone());
            self.active = show.clone();
            self.ask_to_show();
        }
        self.tabs.retain(|tab| !closing.contains(tab.path.as_str()));
        self.missing.retain(|path| !closing.contains(path.as_str()));
        Closed { paths, show }
    }

    /// Drops every tab, before those of another profile come. Answers the
    /// paths to close.
    pub fn reset(&mut self) -> Vec<String> {
        self.go_home();
        self.missing.clear();
        std::mem::take(&mut self.tabs).into_iter().map(|tab| tab.path).collect()
    }

    // ---- changing a tab ----

    /// An empty name takes the alias away.
    pub fn set_alias(&mut self, path: &str, alias: Option<&str>) {
        let alias = alias.map(str::trim).filter(|alias| !alias.is_empty()).map(str::to_owned);
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.path == path) {
            tab.alias = alias;
        }
    }

    /// The core knows the repository by another path than the one that was
    /// saved. False when that one has a tab already, which then is in front if
    /// this one was: close this one.
    pub fn set_path(&mut self, path: &str, known: &str) -> bool {
        if self.get(known).is_some() {
            if self.active.as_deref() == Some(path) {
                self.active = Some(known.to_owned());
            }
            return path == known;
        }
        let rename = |name: &mut String| {
            if name == path {
                *name = known.to_owned();
            }
        };
        for tab in &mut self.tabs {
            rename(&mut tab.path);
            tab.parent.as_mut().map(rename);
        }
        self.active.as_mut().map(rename);
        true
    }

    /// Moves a tab in front of another one; None for the end.
    pub fn move_before(&mut self, path: &str, before: Option<&str>) {
        let Some(at) = self.tabs.iter().position(|tab| tab.path == path && before != Some(path)) else {
            return;
        };
        let tab = self.tabs.remove(at);
        let place = before.and_then(|before| self.tabs.iter().position(|tab| tab.path == before));
        self.tabs.insert(place.unwrap_or(self.tabs.len()), tab);
        self.regroup();
    }

    /// A saved repository that cannot be opened keeps its tab, greyed out,
    /// until it can be opened or the user closes it.
    pub fn set_missing(&mut self, path: &str, missing: bool) {
        if missing && self.get(path).is_some() {
            self.missing.insert(path.to_owned());
        } else {
            self.missing.remove(path);
        }
    }

    pub fn is_missing(&self, path: &str) -> bool {
        self.missing.contains(path)
    }
}

/// Until tabs that could not be saved are tried again: at first, and at most.
const RETRY: Millis = 800;
const LONGEST_RETRY: Millis = 30_000;

/// When to save the session of the profile that is shown.
#[derive(Debug)]
pub struct Saving {
    saved: Session,
    /// On its way to the disk.
    sending: Option<Session>,
    /// Since when to wait, and how long.
    waiting: Option<(Millis, Millis)>,
    failures: u32,
}

impl Saving {
    /// With the session that was loaded. Only then: the empty one of the start
    /// would replace it.
    pub fn new(saved: Session) -> Self {
        Saving { saved, sending: None, waiting: None, failures: 0 }
    }

    /// Call this whenever the tabs may have changed. They are due at once:
    /// waiting would lose the last change if the computer goes off.
    pub fn changed(&mut self, now: Millis) {
        self.waiting = Some((now, 0));
    }

    /// In how long to call [`Self::take`].
    pub fn due(&self, now: Millis) -> Option<Millis> {
        let (start, wait) = self.waiting.filter(|_| self.sending.is_none())?;
        Some(wait.saturating_sub(since(start, now)).max(0))
    }

    /// The session to save now, if it is time and there is anything new. Give
    /// it to the core together with the profile it belongs to, and the result
    /// to [`Self::saved`].
    pub fn take(&mut self, now: Millis, session: &Session) -> Option<Session> {
        if self.due(now) != Some(0) {
            return None;
        }
        self.waiting = None;
        self.sending = Some(session).filter(|session| **session != self.saved).cloned();
        self.sending.clone()
    }

    /// True when the user should hear that it failed: once is enough.
    pub fn saved(&mut self, now: Millis, worked: bool) -> bool {
        let Some(sent) = self.sending.take() else { return false };
        if worked {
            (self.saved, self.failures) = (sent, 0);
            return false;
        }
        self.failures = self.failures.saturating_add(1);
        let wait = RETRY.saturating_mul(1 << (self.failures - 1).min(20)).min(LONGEST_RETRY);
        self.waiting.get_or_insert((now, wait));
        self.failures == 1
    }

    /// What to save before GitGud ends or changes the profile, after all that
    /// [`Self::take`] gave: with `Core::run_ordered` too, and waiting for it.
    /// While something is on its way, that is the session in any case: it may
    /// not arrive, or it is older than this one and would be the last.
    pub fn rest(&self, session: &Session) -> Option<Session> {
        let is_saved = self.sending.is_none() && *session == self.saved;
        (!is_saved).then(|| session.clone())
    }
}
