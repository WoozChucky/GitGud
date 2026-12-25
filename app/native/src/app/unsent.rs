//! Comments that were typed and not sent yet. They outlive the place they are
//! typed in, so that nothing is lost when a tab, a dialog or the network goes
//! away. They are never written to the disk.

use std::collections::HashMap;

use gpui::{prelude::*, App, Entity, EventEmitter, Global, SharedString, Task};

use gud_app::hosting::Host;
use gud_app::trackers::TrackerAccount;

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
        let place = account.tracker().to_owned();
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

#[derive(Default)]
pub struct Unsent {
    texts: HashMap<DraftKey, SharedString>,
    /// On their way. They arrive also when nobody shows them any more.
    sending: HashMap<DraftKey, Task<()>>,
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

    /// Its id is used again by another profile.
    pub(super) fn forget_profile(&mut self, id: &str) {
        self.texts.retain(|key, _| key.profile != id);
    }
}
