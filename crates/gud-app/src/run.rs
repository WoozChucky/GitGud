//! Running commands for an interface that is not on tokio, and knowing what
//! runs.

use std::collections::BTreeMap;
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context, Poll};
use std::thread;
use std::time::Instant;

use tokio::sync::oneshot;

use crate::Core;

/// The answer of a command that runs. It can be waited for on any executor,
/// and dropping it stops nothing: Git would go on without anybody knowing.
pub struct CoreTask<T>(oneshot::Receiver<Result<T, String>>);

impl<T> Future for CoreTask<T> {
    type Output = Result<T, String>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0).poll(cx).map(|answer| {
            // The problem log says more.
            answer.unwrap_or_else(|_| {
                Err("GitGud ran into a problem: a command ended without an answer".into())
            })
        })
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// A thread that does one thing after the other. It starts with the first of
/// them and ends with the core.
#[derive(Default)]
pub(crate) struct Queue(OnceLock<mpsc::Sender<Job>>);

impl Queue {
    fn push(&self, job: Job) {
        let queue = self.0.get_or_init(|| {
            let (sender, jobs) = mpsc::channel::<Job>();
            thread::spawn(move || {
                for job in jobs {
                    // The next ones still have to run. Whoever waits for this
                    // one hears about it, because its sender is dropped.
                    let _ = catch_unwind(AssertUnwindSafe(job));
                }
            });
            sender
        });
        let _ = queue.send(job); // the thread is there as long as `self`
    }
}

impl Core {
    /// Runs an `async` command, from any thread. It starts when all ordered
    /// work given before has ended, so a setting saved with
    /// [`run_ordered`](Self::run_ordered) counts for it. It belongs to the
    /// profile that is active when this is called.
    pub fn run<T, F, Fut>(&self, work: F) -> CoreTask<T>
    where
        F: FnOnce(Core) -> Fut,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
    {
        let (sender, answer) = oneshot::channel();
        let (work, runtime) = (work(self.as_now()), self.runtime().clone());
        self.queue().push(Box::new(move || {
            runtime.spawn(async move {
                let _ = sender.send(work.await); // perhaps nobody waits
            });
        }));
        CoreTask(answer)
    }

    /// Runs an `async` command that needs no setting and belongs to no profile,
    /// from any thread. It waits for nothing: ordered work can take for ever,
    /// such as a change of the profile on a drive that does not answer.
    pub fn run_at_once<T, F, Fut>(&self, work: F) -> CoreTask<T>
    where
        F: FnOnce(Core) -> Fut,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
    {
        let (sender, answer) = oneshot::channel();
        let work = work(self.clone());
        self.runtime().spawn(async move {
            let _ = sender.send(work.await); // perhaps nobody waits
        });
        CoreTask(answer)
    }

    /// Runs a command that is not `async`, from any thread and off the
    /// caller's: one at a time, in the order of the calls. It must not wait for
    /// a [`run`](Self::run), which could be behind it. Work that still waits
    /// when the program ends is lost, see [`shutdown`](Self::shutdown). It
    /// belongs to the profile that is active when this is called.
    pub fn run_ordered<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Core) -> Result<T, String> + Send + 'static,
    ) -> CoreTask<T> {
        let (sender, answer) = oneshot::channel();
        let core = self.as_now();
        self.queue().push(Box::new(move || {
            let _ = sender.send(work(&core));
        }));
        CoreTask(answer)
    }

    /// What would be cut off if GitGud ended now, or would go on without it;
    /// the oldest first. Questions to a hosting service or a tracker do not
    /// count, nor do shells.
    pub fn busy(&self) -> Vec<Running> {
        self.running().list().all.values().cloned().collect()
    }

    /// Counts as running until the result is dropped. An error once the other
    /// interface has everything: this program is about to end then.
    pub(crate) fn begin(&self, kind: RunningKind, repository: &str) -> Result<RunningGuard, String> {
        self.running().begin(kind, Some(repository.to_string()))
    }

    /// Runs what tells a hosting service or a tracker something, or connects an
    /// account with one, to its end:
    /// cut off, nobody would know whether it arrived.
    pub(crate) async fn send<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> Result<T, String> {
        let running = self.running().begin(RunningKind::Request, None)?;
        self.to_the_end(async move {
            let _running = running;
            work.await
        })
        .await
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunningKind {
    /// Git changes files, commits, branches or settings of a repository.
    Change,
    /// Git talks to a remote for the user.
    Remote,
    /// The same, but nobody asked for it.
    BackgroundFetch,
    Clone,
    /// Somebody is asked to sign in through the browser.
    SignIn,
    /// Git waits for a password, the list of a rebase or a commit message.
    Prompt,
    /// A comment, a review, a merge or a new pull request is on its way.
    Request,
    /// The other interface is taking over.
    Switch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub kind: RunningKind,
    /// As it was given to the command; for a clone the new folder. Unknown
    /// for what is not Git's.
    pub repository: Option<String>,
    pub since: Instant,
}

/// Why nothing begins any more, and nothing is saved.
pub(crate) const CHANGING: &str = "GitGud is changing to its other interface";

#[derive(Default)]
pub(crate) struct RunningList(Mutex<List>);

#[derive(Default)]
struct List {
    last: u64,
    /// Everything that runs, by a number that only grows.
    all: BTreeMap<u64, Running>,
    /// Nothing may begin.
    is_closed: bool,
}

impl RunningList {
    fn list(&self) -> MutexGuard<'_, List> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// For what belongs to something that runs already, such as its questions.
    pub fn add(self: &Arc<Self>, kind: RunningKind, repository: Option<String>) -> RunningGuard {
        self.insert(&mut self.list(), kind, repository)
    }

    pub fn begin(
        self: &Arc<Self>,
        kind: RunningKind,
        repository: Option<String>,
    ) -> Result<RunningGuard, String> {
        let mut list = self.list();
        match list.is_closed {
            true => Err(CHANGING.into()),
            false => Ok(self.insert(&mut list, kind, repository)),
        }
    }

    /// Lets nothing begin any more until [`open`](Self::open), or tells what
    /// runs beside the change of the interface. Nothing gets in between.
    pub fn close(&self) -> Result<(), Vec<Running>> {
        let mut list = self.list();
        let others = list.all.values().filter(|it| it.kind != RunningKind::Switch);
        let others: Vec<_> = others.cloned().collect();
        list.is_closed = others.is_empty();
        list.is_closed.then_some(()).ok_or(others)
    }

    pub fn open(&self) {
        self.list().is_closed = false;
    }

    /// The same if nothing else runs, or what does.
    pub fn add_alone(self: &Arc<Self>, kind: RunningKind) -> Result<RunningGuard, Vec<Running>> {
        let mut list = self.list();
        match list.all.is_empty() {
            true => Ok(self.insert(&mut list, kind, None)),
            false => Err(list.all.values().cloned().collect()),
        }
    }

    fn insert(
        self: &Arc<Self>,
        list: &mut List,
        kind: RunningKind,
        repository: Option<String>,
    ) -> RunningGuard {
        list.last += 1;
        let number = list.last;
        list.all.insert(number, Running { kind, repository, since: Instant::now() });
        RunningGuard { list: self.clone(), number }
    }
}

pub(crate) struct RunningGuard {
    list: Arc<RunningList>,
    number: u64,
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.list.list().all.remove(&self.number);
    }
}
