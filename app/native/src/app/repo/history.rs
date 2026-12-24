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

use super::{kept, Data, RepoState};
use crate::app::tell_error;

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
    /// What was shown before, while the new one is not complete.
    before: Option<Arc<GraphModel>>,
    /// How many commits a history must have to take the place of another.
    reach: u32,
    /// The selected commit, if it is not one of the newest.
    pub(super) selected: Option<GraphRow>,
    pub(super) error: Option<SharedString>,
}

impl Reading {
    pub(super) fn stop(&mut self) {
        (self.asked, self.running) = (None, None);
    }
}

impl RepoState {
    /// Reads the history unless it is the one that is shown, and uses it after
    /// `ready`. The answer comes when some of it is shown, or nothing is new.
    pub(super) fn read_history(
        &mut self,
        ready: Option<oneshot::Receiver<()>>,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<()> {
        let (to, mut from) = watch::channel(None);
        let (path, hidden) = (self.path.clone(), self.view.hidden().to_vec());
        let (limit, known) = (self.loaded.size() as usize, self.reading.state);
        let end = self
            .bridge
            .core()
            .run(move |core| async move { core.read_history(path, hidden, limit, known, to).await });
        let (shown, is_shown) = oneshot::channel();
        let mut shown = Some(shown);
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
                    let Ok(old) = this.update(cx, |this, _| this.history_starts(state)) else { return };
                    let first = model.clone();
                    feed = Some(cx.background_spawn(async move { kept(old, newest(&first)) }).await);
                }
                waiting = Some(model);
                let _ = this.update(cx, |this, cx| {
                    if let Some(model) = waiting.take_if(|model| this.is_enough(model)) {
                        this.show_history(model, feed.take(), cx);
                        shown.take().map(|shown| shown.send(()));
                    }
                });
            }
            let end = end.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(model) = waiting.filter(|_| end.is_ok()) {
                    this.show_history(model, feed, cx);
                }
                this.history_ended(end, is_new, cx);
            });
        }));
        is_shown
    }

    /// It is another one than the one that is shown. What still brought more of
    /// that stops.
    fn history_starts(&mut self, state: HistoryState) -> Option<Arc<GraphFeed>> {
        self.reading.running = self.reading.asked.take();
        self.reading.state = Some(state);
        // One that was itself on its way knows less than the one before it.
        if self.reading.before.is_none() {
            self.reading.before = self.data.history.clone();
        }
        self.data.graph.clone()
    }

    /// Whether nothing goes from under the eyes of the user.
    fn is_enough(&self, model: &GraphModel) -> bool {
        model.complete || self.data.history.is_none() || model.len() >= self.reading.reach
    }

    fn show_history(&mut self, model: Arc<GraphModel>, feed: Option<Arc<GraphFeed>>, cx: &mut Context<Self>) {
        let now = self.data.clone();
        self.set_data(Data { history: Some(model), graph: feed.or(now.graph.clone()), ..now }, cx);
    }

    fn history_ended(&mut self, end: Result<Streamed, String>, is_new: bool, cx: &mut Context<Self>) {
        let was_growing = self.loaded.is_growing();
        if is_new {
            self.reading.running = None;
            // Taking apart a hundred thousand commits is not for this thread.
            let before = self.reading.before.take();
            cx.background_spawn(async move { drop(before) }).detach();
        } else {
            self.reading.asked = None;
        }
        let error = match end {
            Ok(_) => {
                let rows = self.data.history.as_ref().map_or(0, |model| model.len() as usize);
                self.loaded.loaded(rows);
                self.follow_history(true);
                None
            }
            Err(error) => {
                if is_new {
                    self.reading.state = None;
                }
                self.loaded.failed();
                if was_growing {
                    // Not from inside of this update.
                    cx.defer(move |cx| tell_error(error, cx));
                    None
                } else {
                    Some(SharedString::from(error))
                }
            }
        };
        if self.reading.error != error || is_new || was_growing {
            self.reading.error = error;
            cx.notify();
        }
    }

    /// Selects the changes when the selected commit is not there any more, which
    /// is only known once `all` is there.
    pub(super) fn follow_history(&mut self, all: bool) {
        let (Some(model), Some(oid)) = (&self.data.history, self.view.commit()) else { return };
        let oid = oid.to_owned();
        let row = Oid::from_hex(&oid).and_then(|oid| model.row_of(&oid));
        match row {
            Some(row) => self.reading.selected = GraphRow::of(model, row),
            None if all || model.complete => {
                self.reading.selected = None;
                self.view.select(None);
            }
            None => {}
        }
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

    /// The graph shows this many commits, down to the lower end of the view. A
    /// history that is read again has to have them before it is shown.
    pub fn set_reach(&mut self, commits: u32) {
        self.reading.reach = commits;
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
