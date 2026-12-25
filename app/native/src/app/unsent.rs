//! Comments that were typed and not sent yet. They outlive the place they are
//! typed in, so that nothing is lost when a tab, a dialog or the network goes
//! away. They are never written to the disk.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{prelude::*, App, Entity, EventEmitter, Global, SharedString, Task};

use gud_app::hosting::Host;
use gud_app::trackers::TrackerAccount;
use gud_integrations::Comment;

use super::{tell_error, Shared};

/// Which comment it is: that of one profile, at one place, about one thing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DraftKey {
    profile: String,
    place: String,
    about: String,
}

impl DraftKey {
    /// For what is commented at a host, such as `pull 12` or `review 12`. It is
    /// not seen in another profile or repository; another token is no matter.
    pub fn at(host: &Host, about: impl Into<String>) -> Self {
        let repo = host.repo();
        let server = host.server().unwrap_or_default();
        let place = [host.provider(), server, &repo.owner, &repo.name].join("\n");
        Self { profile: host.profile().as_str().into(), place, about: about.into() }
    }

    /// The same for a ticket.
    pub fn on(account: &TrackerAccount, about: impl Into<String>) -> Self {
        // Two sites of Jira can have the same key.
        let place = [account.tracker(), account.site().unwrap_or_default()].join("\n");
        Self { profile: account.profile().as_str().into(), place, about: about.into() }
    }

    /// For the profile of now, where there is neither. `place` is the path of a repository or the name
    /// of a tracker, and `about` says what is commented there, such as
    /// `pull 12` or `review 12`.
    pub fn new(place: impl Into<String>, about: impl Into<String>, cx: &App) -> Self {
        let model = cx.try_global::<Shared>().map(|shared| shared.model.read(cx));
        let profile = model.map(|model| model.profiles.active.clone()).unwrap_or_default();
        Self { profile, place: place.into(), about: about.into() }
    }
}

/// Tells what came first. No two are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment(u64);

impl Moment {
    pub fn now() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self(LAST.fetch_add(1, Ordering::Relaxed))
    }
}

/// A list that is asked for so long after a comment was sent has it, or it was
/// deleted since. Some servers need a moment.
const LAG: Duration = Duration::from_secs(60);

/// Whether these are the same comment, of which one was just sent. Not every
/// server says which one it is.
pub(crate) fn is_same(one: &Comment, other: &Comment) -> bool {
    if !one.id.is_empty() && !other.id.is_empty() {
        return one.id == other.id;
    }
    let lines = |text: &str| text.trim().replace("\r\n", "\n");
    let (at, was) = (&one.created_at, &other.created_at);
    one.author.login == other.author.login
        && (at == was || at.is_empty() || was.is_empty())
        && lines(&one.body) == lines(&other.body)
}

#[derive(Default)]
pub struct Unsent {
    texts: HashMap<DraftKey, SharedString>,
    /// On their way. They arrive also when nobody shows them any more.
    sending: HashMap<DraftKey, Task<()>>,
    /// Comments that the server has, and no list with them was seen yet.
    arrived: HashMap<DraftKey, Vec<(Moment, Comment)>>,
    /// Those that arrived until then are in every list by now: see [`LAG`].
    settled: Option<Moment>,
}

/// This one has arrived, and its text is gone.
#[derive(Clone, Debug)]
pub struct Sent(pub DraftKey);

impl EventEmitter<Sent> for Unsent {}

struct Store(Entity<Unsent>);

impl Global for Store {}

pub fn unsent(cx: &mut App) -> Entity<Unsent> {
    if !cx.has_global::<Store>() {
        let store = cx.new(|_| Unsent::default());
        cx.set_global(Store(store));
    }
    cx.global::<Store>().0.clone()
}

impl Unsent {
    pub fn text(&self, key: &DraftKey) -> SharedString {
        self.texts.get(key).cloned().unwrap_or_default()
    }

    pub fn is_sending(&self, key: &DraftKey) -> bool {
        self.sending.contains_key(key)
    }

    /// What is on its way cannot be changed any more.
    pub fn write(&mut self, key: &DraftKey, text: SharedString, cx: &mut Context<Self>) {
        if self.is_sending(key) || self.text(key) == text {
            return;
        }
        if text.is_empty() {
            self.texts.remove(key);
        } else {
            self.texts.insert(key.clone(), text);
        }
        cx.notify();
    }

    /// Sends it, unless it is on its way already. Then this answers false and
    /// `send` is not called. When it arrived the text is forgotten and `then`
    /// gets the answer; otherwise the text stays and the user is told why. For
    /// whom it is sent is up to the core: `send` gives it the `Host` that the
    /// user sees, and it refuses when that is not the account in use any more.
    pub fn send<T: 'static>(
        &mut self,
        key: &DraftKey,
        send: impl FnOnce(String, &mut App) -> Task<Result<T, String>>,
        then: impl FnOnce(T, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_sending(key) {
            return false;
        }
        let answer = send(self.text(key).trim().to_owned(), cx);
        let of = key.clone();
        let sending = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let key = of.clone();
            let task = this.update(cx, |this, cx| {
                if answer.is_ok() {
                    this.texts.remove(&key);
                }
                cx.notify();
                // This is what runs now: it goes when it is over.
                this.sending.remove(&key)
            });
            cx.update(|cx| match answer {
                Ok(answer) => {
                    then(answer, cx);
                    let _ = this.update(cx, |_, cx| cx.emit(Sent(of)));
                }
                Err(error) => tell_error(error, cx),
            });
            drop(task);
        });
        self.sending.insert(key.clone(), sending);
        cx.notify();
        true
    }

    pub(crate) fn arrived(&self, key: &DraftKey) -> &[(Moment, Comment)] {
        self.arrived.get(key).map(Vec::as_slice).unwrap_or_default()
    }

    pub(crate) fn has_arrived(&mut self, key: DraftKey, comment: Comment, cx: &mut Context<Self>) {
        let at = Moment::now();
        self.arrived.entry(key).or_default().push((at, comment));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LAG).await;
            let _ = this.update(cx, |this, _| this.settled = this.settled.max(Some(at)));
        })
        .detach();
    }

    /// Whether a list that was asked for at a moment says all there is to say
    /// about a comment that arrived at another one.
    pub(crate) fn is_told_by(&self, asked: Moment, list: &[Comment], at: Moment, sent: &Comment) -> bool {
        at <= asked && (Some(at) <= self.settled || list.iter().any(|one| is_same(one, sent)))
    }

    /// A list that was asked for at that moment is there.
    pub(crate) fn forget_arrived(&mut self, key: &DraftKey, asked: Moment, list: &[Comment]) {
        let Some(mut arrived) = self.arrived.remove(key) else { return };
        arrived.retain(|(at, comment)| !self.is_told_by(asked, list, *at, comment));
        if !arrived.is_empty() {
            self.arrived.insert(key.clone(), arrived);
        }
    }

    /// The profile is deleted, or a new one. What is on its way goes on, but
    /// nobody is told how it ends.
    pub(super) fn forget_profile(&mut self, id: &str) {
        self.sending.retain(|key, _| key.profile != id);
        self.arrived.retain(|key, _| key.profile != id);
        self.texts.retain(|key, _| key.profile != id);
    }
}
