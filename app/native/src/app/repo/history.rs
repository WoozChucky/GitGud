//! Reads the history of a repository, which is shown while it still grows. It
//! is only read again when it has changed: asking Git what it consists of takes
//! a moment, going through it can take seconds.

use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{prelude::*, SharedString, Task};
use gud_app::repos::History;
use gud_git::ops::graph::{HistoryState, Streamed};
use gud_git::{GraphFeed, GraphRow};
use gud_graph::{GraphModel, Oid};
use tokio::sync::watch;

use super::{kept, Data, RepoEvent, RepoState};
use crate::app::{tell, tell_error};
use crate::texts::Translate as _;

/// So many commits are read at once, and as many more near the end of those. A
/// history that is longer would take more memory than most would want to give.
pub(super) const AT_ONCE: u32 = 1_000_000;

/// How many commits [`Data::graph`] has, for whom the newest ones are enough.
const NEWEST: u32 = 500;

#[derive(Default)]
pub(super) struct Reading {
    /// The latest question, as long as there is no answer. Dropping it stops
    /// Git, as with `running`.
    asked: Option<Task<()>>,
    /// Brings more of the history that is shown.
    running: Option<Task<()>>,
    /// Of the history that is shown or about to be. None when it could not be
    /// read to its end, so that it is read again.
    state: Option<HistoryState>,
    /// The latest question had no good end. Unlike `error` also when that was
    /// only told in passing.
    pub(super) has_failed: bool,
    /// How many commits were asked for then.
    limit: u32,
    /// What was shown before, while the new one is not complete.
    before: Option<Arc<GraphModel>>,
    /// The commits the user sees, from the top. A history must have them to take
    /// the place of another.
    in_view: Vec<Oid>,
    /// The selected commit, if it is not one of the newest.
    pub(super) selected: Option<GraphRow>,
    /// A commit to go to as soon as it is there.
    pub(super) wanted: Option<String>,
    pub(super) error: Option<SharedString>,
}

impl Reading {
    pub(super) fn stop(&mut self) {
        (self.asked, self.running) = (None, None);
    }
}

impl RepoState {
    /// Reads the history unless it is the one that is shown, and uses it after
    /// `ready`. The answer comes when some of it is there, or nothing is new:
    /// nobody waits until it reaches down to where the user looks, which it has
    /// to before it is shown.
    pub(super) fn read_history(
        &mut self,
        ready: Option<oneshot::Receiver<()>>,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<()> {
        let (to, mut from) = watch::channel(None);
        let (path, hidden) = (self.path.clone(), self.view.hidden().to_vec());
        let (limit, known) = (self.loaded.size(), self.reading.state);
        self.reading.has_failed = false;
        let end = self
            .bridge
            .core()
            .run(move |core| async move { core.read_history(path, hidden, limit as usize, known, to).await });
        let (there, is_there) = oneshot::channel();
        let mut there = Some(there);
        self.reading.asked = Some(cx.spawn(async move |this, cx| {
            if let Some(ready) = ready {
                let _ = ready.await; // dropped when that part failed
            }
            // What came last, until it is shown.
            let mut waiting: Option<Arc<GraphModel>> = None;
            let (mut is_new, mut feed) = (false, None);
            while from.changed().await.is_ok() {
                let Some(History { state, model }) = from.borrow_and_update().clone() else { continue };
                if !std::mem::replace(&mut is_new, true) {
                    let Ok(old) = this.update(cx, |this, _| this.history_starts(state, limit)) else {
                        return;
                    };
                    let first = model.clone();
                    feed = Some(cx.background_spawn(async move { kept(old, newest(&first)) }).await);
                }
                waiting = Some(model);
                let _ = this.update(cx, |this, cx| {
                    if let Some(model) = waiting.take_if(|model| this.is_enough(model)) {
                        this.show_history(model, feed.take(), cx);
                    }
                });
                there.take().map(|there| there.send(()));
            }
            let end = end.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(model) = waiting.filter(|_| end.is_ok()) {
                    this.show_history(model, feed, cx);
                }
                this.history_ended(end, is_new, limit, cx);
            });
        }));
        is_there
    }

    /// It is another one than the one that is shown. What still brought more of
    /// that stops.
    fn history_starts(&mut self, state: HistoryState, limit: u32) -> Option<Arc<GraphFeed>> {
        self.reading.running = self.reading.asked.take();
        (self.reading.state, self.reading.limit) = (Some(state), limit);
        // One that was itself on its way knows less than the one before it.
        if self.reading.before.is_none() {
            self.reading.before = self.data.history.clone();
        }
        self.data.graph.clone()
    }

    /// Whether nothing goes from under the eyes of the user: it has what is seen,
    /// or what is left of that, and goes on down to the lower end of the view.
    /// How many commits there are does not say so, as others may come above.
    fn is_enough(&self, model: &GraphModel) -> bool {
        let in_view = &self.reading.in_view;
        if model.complete || self.data.history.is_none() || in_view.is_empty() {
            return true;
        }
        let first = in_view.iter().enumerate().find_map(|(at, oid)| Some((at, model.row_of(oid)?)));
        first.is_some_and(|(at, row)| model.len() as usize >= row as usize + in_view.len() - at)
    }

    fn show_history(&mut self, model: Arc<GraphModel>, feed: Option<Arc<GraphFeed>>, cx: &mut Context<Self>) {
        let now = self.data.clone();
        self.set_data(Data { history: Some(model), graph: feed.or(now.graph.clone()), ..now }, cx);
        self.go_to_wanted(cx);
    }

    fn history_ended(
        &mut self,
        end: Result<Streamed, String>,
        is_new: bool,
        limit: u32,
        cx: &mut Context<Self>,
    ) {
        // Whether this is the last word on what is shown, or there is another
        // reading that still brings some of it.
        let is_last = is_new || self.reading.running.is_none();
        let was_growing = self.loaded.is_growing() && (is_last || limit != self.reading.limit);
        if is_new {
            self.reading.running = None;
            // Taking apart a hundred thousand commits is not for this thread.
            let before = self.reading.before.take();
            cx.background_spawn(async move { drop(before) }).detach();
        } else {
            self.reading.asked = None;
        }
        let error = match end {
            // Nothing is new, but not all of that is there.
            Ok(_) if !is_last => None,
            // Nor will it be before it is read again: it could not be read.
            Ok(_) if self.reading.state.is_none() => {
                self.reading.has_failed = true;
                self.reading.error.clone()
            }
            Ok(_) => {
                let rows = self.data.history.as_ref().map_or(0, |model| model.len() as usize);
                self.loaded.loaded(rows);
                self.follow_history(true);
                None
            }
            Err(error) => {
                self.reading.has_failed = true;
                if is_new {
                    self.reading.state = None;
                }
                self.reading.wanted = None; // nobody can say where it is
                if was_growing {
                    self.loaded.failed();
                    // Not from inside of this update.
                    cx.defer(move |cx| tell_error(error, cx));
                    None
                } else {
                    Some(SharedString::from(error))
                }
            }
        };
        if self.reading.has_failed {
            // Perhaps the refresh that asked is over, and counts as done.
            self.refresh.forget();
        }
        if self.reading.error != error || is_new || was_growing {
            self.reading.error = error;
            cx.notify();
        }
        self.go_to_wanted(cx);
    }

    /// Selects a commit and brings it into view. While the history is being read
    /// a commit that is not there yet is waited for, unless the user looks at
    /// something else meanwhile. Says so when it is not in the graph. Answers
    /// whether it is there now.
    pub fn go_to_commit(&mut self, oid: &str, cx: &mut Context<Self>) -> bool {
        if self.has_commit(oid) {
            self.select(Some(oid.to_owned()), cx);
            cx.emit(RepoEvent::Reveal(oid.to_owned()));
            return true;
        }
        if self.reading.asked.is_some() || self.reading.running.is_some() {
            self.reading.wanted = Some(oid.to_owned());
            return false;
        }
        let is_whole = self.data.history.as_ref().is_some_and(|model| model.complete);
        cx.defer(move |cx| {
            let text = if is_whole { "tabs.commits.notInGraph" } else { "tabs.commits.blameJumpMissing" };
            tell(cx.t(text), cx);
        });
        false
    }

    fn go_to_wanted(&mut self, cx: &mut Context<Self>) {
        if let Some(oid) = self.reading.wanted.take() {
            self.go_to_commit(&oid, cx);
        }
    }

    /// Selects the changes when the selected commit is not there any more, which
    /// is only known once `all` is there.
    pub(super) fn follow_history(&mut self, all: bool) {
        let selected = self.view.commit();
        // One that was selected before may be gone by now.
        self.reading.selected.take_if(|row| selected != Some(row.oid.as_str()));
        let (Some(model), Some(oid)) = (&self.data.history, selected) else { return };
        let oid = Oid::from_hex(oid);
        let row = |model: &Arc<GraphModel>| GraphRow::of(model, model.row_of(&oid?)?);
        if let Some(row) = row(model) {
            self.reading.selected = Some(row);
        } else if all || model.complete {
            self.reading.selected = None;
            self.view.select(None);
        } else if self.reading.selected.is_none() {
            // It is still on its way, and was there before.
            self.reading.selected = self.reading.before.as_ref().and_then(row);
        }
    }

    /// Whether the history that is shown is all there will be of it.
    pub(super) fn has_whole_history(&self) -> bool {
        self.reading.running.is_none() && self.reading.state.is_some()
    }

    /// Whether the history still grows by itself.
    pub fn is_reading_history(&self) -> bool {
        self.reading.running.is_some()
    }

    /// Whether a commit is there, also while the history is read again.
    pub fn has_commit(&self, oid: &str) -> bool {
        let id = Oid::from_hex(oid);
        let mut models = self.data.history.iter().chain(&self.reading.before);
        id.is_some_and(|id| models.any(|model| model.row_of(&id).is_some())) || self.commit(oid).is_some()
    }

    /// The graph shows these commits, from the top. A history that is read again
    /// is not shown before it has them. None if any may be shown.
    pub fn set_in_view(&mut self, commits: impl IntoIterator<Item = Oid>) {
        self.reading.in_view.clear();
        self.reading.in_view.extend(commits);
    }

    /// For tests: how many commits are read at once.
    pub fn read_at_most(&mut self, commits: u32) {
        self.loaded = gud_ui_core::repo::Window::new(commits);
    }
}

fn newest(model: &GraphModel) -> GraphFeed {
    GraphFeed {
        head_branch: model.head_branch.as_deref().map(str::to_owned),
        head_oid: model.head_oid.map(|oid| oid.to_string()),
        rows: (0..NEWEST).map_while(|row| GraphRow::of(model, row)).collect(),
        edges: Vec::new(), // they are drawn from the history
    }
}
