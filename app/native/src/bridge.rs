//! Between the interface and [`Core`]: work goes there and its answers come
//! back, and what the core says without being asked arrives here.
//!
//! The core works on threads of its own. Everything in this file that touches
//! the interface runs on its thread.

use std::cell::Cell;
use std::future::{poll_fn, Future};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;

use futures::task::AtomicWaker;
use gpui::{App, Context, Entity};
use gud_app::lifecycle::interface::Interface;
use gud_app::{Core, CoreOptions, CoreTask, Event, EventSink};
use tokio::runtime::Handle;

use crate::soon::{self, After};

/// Something that can be over while an answer is still on its way: a profile, a
/// repository, one opening of it, or the latest question of a kind.
///
/// Whoever is replaced or dropped ends all tickets that name it. It cannot be
/// cloned, so that dropping it always means that.
#[derive(Default)]
pub struct Epoch(Rc<Cell<u64>>);

impl Epoch {
    /// Everything asked until now is out of date.
    pub fn end(&self) {
        self.0.set(self.0.get() + 1);
    }

    /// Ends what was asked before and gives the ticket for the next question.
    /// For when only the latest answer counts.
    pub fn next(&self) -> Ticket {
        self.end();
        self.ticket()
    }

    pub fn ticket(&self) -> Ticket {
        Ticket::default().and(self)
    }
}

impl Drop for Epoch {
    fn drop(&mut self) {
        self.end();
    }
}

/// Says what an answer is for. It is only used while all of that still is.
#[derive(Clone, Default)]
pub struct Ticket(Vec<(Rc<Cell<u64>>, u64)>);

impl Ticket {
    /// Holds always.
    pub fn always() -> Self {
        Self::default()
    }

    pub fn and(mut self, epoch: &Epoch) -> Self {
        self.0.push((epoch.0.clone(), epoch.0.get()));
        self
    }

    /// Holds while both do.
    pub fn and_also(mut self, other: Ticket) -> Self {
        self.0.extend(other.0);
        self
    }

    pub fn holds(&self) -> bool {
        self.0.iter().all(|(now, then)| now.get() == *then)
    }
}

/// Events on their way to the interface. Any thread puts them in, and all that
/// are there come out at once: however many arrive, the interface is drawn once
/// for them.
#[derive(Default)]
struct Inbox {
    events: Mutex<Vec<Event>>,
    waker: AtomicWaker,
}

impl EventSink for Inbox {
    fn send(&self, event: Event) {
        add(&mut self.events.lock().unwrap_or_else(PoisonError::into_inner), event);
        self.waker.wake();
    }
}

/// An event that says the same as a waiting one, only later, takes its place.
/// All others stay, in order: nothing a shell prints may be lost.
fn add(waiting: &mut Vec<Event>, mut event: Event) {
    let same = |old: &Event| match (old, &event) {
        (Event::FsChanged { path: old, .. }, Event::FsChanged { path, .. }) => old == path,
        (Event::CloneProgress { id: old, .. }, Event::CloneProgress { id, .. }) => old == id,
        (Event::UpdateProgress { .. }, Event::UpdateProgress { .. }) => true,
        _ => false,
    };
    // Output of a shell comes in thousands and replaces nothing.
    if matches!(event, Event::FsChanged { .. } | Event::CloneProgress { .. } | Event::UpdateProgress { .. }) {
        let old = waiting.iter().position(same).map(|at| waiting.remove(at));
        if let (
            Some(Event::FsChanged { only_files: old, last: before, .. }),
            Event::FsChanged { only_files, last, .. },
        ) = (old, &mut event)
        {
            (*only_files, *last) = (*only_files && old, before.max(*last));
        }
    }
    waiting.push(event);
}

impl Inbox {
    async fn next(&self) -> Vec<Event> {
        poll_fn(|cx| {
            // First this: an event that comes in between wakes us again.
            self.waker.register(cx.waker());
            let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
            match events.is_empty() {
                true => Poll::Pending,
                false => Poll::Ready(std::mem::take(&mut *events)),
            }
        })
        .await
    }
}

/// The way to the core. Clones lead to the same one.
#[derive(Clone)]
pub struct Bridge {
    core: Core,
    inbox: Arc<Inbox>,
}

impl Bridge {
    /// A core without anything running yet. `runtime` has to outlive it.
    pub fn new(runtime: Handle) -> Self {
        let inbox = Arc::new(Inbox::default());
        let exe = std::env::current_exe().ok();
        let core = Core::new(CoreOptions {
            events: inbox.clone(),
            runtime,
            helpers: exe.and_then(|exe| Some(exe.parent()?.to_owned())).unwrap_or_default(),
            version: env!("CARGO_PKG_VERSION"),
            interface: Interface::Native,
            opened: std::env::args_os().skip(1).collect(),
        });
        Self { core, inbox }
    }

    /// For what is known at once, and for the start and the end. Everything
    /// that reads files or runs Git goes through [`call`](Self::call).
    pub fn core(&self) -> &Core {
        &self.core
    }

    /// Hands all events that wait to `receiver`, again and again, as long as it
    /// is there.
    pub fn deliver<V: 'static>(
        &self,
        receiver: &Entity<V>,
        receive: impl Fn(&mut V, Vec<Event>, &mut Context<V>) + 'static,
        cx: &mut App,
    ) {
        let (receiver, inbox) = (receiver.downgrade(), self.inbox.clone());
        cx.spawn(async move |cx| loop {
            let events = inbox.next().await;
            if receiver.update(cx, |receiver, cx| receive(receiver, events, cx)).is_err() {
                return;
            }
            cx.update(|cx| soon::draw(After::News, cx));
        })
        .detach();
    }

    /// Runs a command and hands its answer to `cx`'s entity, if by then the
    /// ticket still holds and the entity is still there. The command runs to
    /// its end in any case. It starts after all ordered work given before.
    pub fn call<V: 'static, T, Fut>(
        &self,
        ticket: Ticket,
        work: impl FnOnce(Core) -> Fut,
        done: impl FnOnce(&mut V, Result<T, String>, &mut Context<V>) + 'static,
        cx: &mut Context<V>,
    ) where
        Fut: Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
    {
        answer(self.core.run(work), ticket, done, cx);
    }

    /// The same for a command that has to come after the ones given before,
    /// such as saving a setting.
    pub fn call_ordered<V: 'static, T: Send + 'static>(
        &self,
        ticket: Ticket,
        work: impl FnOnce(&Core) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut V, Result<T, String>, &mut Context<V>) + 'static,
        cx: &mut Context<V>,
    ) {
        answer(self.core.run_ordered(work), ticket, done, cx);
    }
}

fn answer<V: 'static, T: 'static>(
    task: CoreTask<T>,
    ticket: Ticket,
    done: impl FnOnce(&mut V, Result<T, String>, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) {
    cx.spawn(async move |this, cx| {
        let result = task.await;
        // Nothing runs between this look and the update.
        if ticket.holds() {
            let _ = this.update(cx, |this, cx| done(this, result, cx));
            cx.update(|cx| soon::draw(After::News, cx));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_ticket_holds_until_one_of_its_things_is_over() {
        let (profile, repository) = (Epoch::default(), Epoch::default());
        let ticket = profile.ticket().and(&repository);
        assert!(ticket.holds() && ticket.clone().holds());
        repository.end();
        assert!(!ticket.holds() && profile.ticket().holds());

        let ticket = profile.ticket().and(&repository);
        drop(repository);
        assert!(!ticket.holds(), "the tab was closed");

        let (first, second) = (profile.next(), profile.next());
        assert!(!first.holds() && second.holds(), "only the latest question counts");
        assert!(Ticket::always().holds());
    }

    #[test]
    fn events_that_only_repeat_take_one_place() {
        let now = Instant::now();
        let changed = |path: &str| Event::FsChanged { path: path.into(), only_files: true, last: now };
        let output = |byte| Event::TerminalOutput { id: "t".into(), data: vec![byte] };
        let clone = |id: &str, percent| Event::CloneProgress {
            id: id.into(),
            line: String::new(),
            percent: Some(percent),
        };
        let mut waiting = Vec::new();
        for event in [
            changed("a"),
            output(1),
            clone("x", 1),
            changed("b"),
            output(1),
            changed("a"),
            clone("y", 5),
            clone("x", 2),
            Event::UpdateProgress { received: 1, total: None },
            Event::UpdateProgress { received: 2, total: None },
        ] {
            add(&mut waiting, event);
        }
        let seen: Vec<_> = waiting.iter().map(|event| event.payload().to_string()).collect();
        let wanted = [output(1), changed("b"), output(1), changed("a"), clone("y", 5), clone("x", 2)];
        let wanted = wanted.iter().map(|event| event.payload().to_string());
        let last = Event::UpdateProgress { received: 2, total: None }.payload().to_string();
        assert_eq!(seen, wanted.chain([last]).collect::<Vec<_>>());
    }

    #[test]
    fn two_changes_that_wait_are_one_with_all_that_either_says() {
        let (sooner, later) = (Instant::now(), Instant::now() + Duration::from_secs(1));
        let change = |only_files, last| Event::FsChanged { path: "a".into(), only_files, last };
        for (one, other, both) in [
            (change(false, sooner), change(true, later), (false, later)),
            (change(true, later), change(false, sooner), (false, later)),
            (change(true, sooner), change(true, later), (true, later)),
        ] {
            let mut waiting = vec![one];
            add(&mut waiting, other);
            let [Event::FsChanged { only_files, last, .. }] = waiting[..] else { panic!("{waiting:?}") };
            assert_eq!((only_files, last), both);
        }
    }

    #[test]
    fn everything_that_waits_comes_at_once() {
        let inbox = Arc::new(Inbox::default());
        let sender = inbox.clone();
        let events = std::thread::spawn(move || {
            for _ in 0..1000 {
                sender.send(Event::TerminalExit { id: "t".into() });
            }
        });
        events.join().unwrap();
        assert_eq!(futures::executor::block_on(inbox.next()).len(), 1000);
        // And one that comes while it waits wakes it.
        let sender = inbox.clone();
        let late = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            sender.send(Event::OpenRepo { path: "p".into() });
        });
        assert_eq!(futures::executor::block_on(inbox.next()).len(), 1);
        late.join().unwrap();
    }
}
