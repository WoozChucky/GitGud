//! Loading a profile, changing it, and remembering its tabs.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui::{prelude::*, App, Task};
use gud_app::account::OTHER_PROFILE;
use gud_app::{Core, ProfileId};
use gud_store::{DamagedFile, Profile, ProfileDraft, Profiles, Session, Settings, UiSettings};
use gud_ui_core::sync::Schedule;
use gud_ui_core::tabs::Saving;

use super::stores::forget_profile;
use super::{drafts, notices, now, settings, tell_error, warn, AppModel, Library, Shared};
use crate::bridge::Ticket;
use crate::texts::{self, texts};

/// How many saved repositories are opened at the same time. Each runs Git.
const AT_ONCE: usize = 4;

/// Until settings that could not be read are tried again.
const SETTINGS_RETRY: Duration = Duration::from_secs(5);

/// The profiles and the settings of the active one.
type Loaded = Result<(Profiles, Settings), String>;

fn load(core: &Core) -> Loaded {
    Ok((core.list_profiles()?, core.get_settings()?))
}

impl AppModel {
    /// Loads everything, and opens what the program was started with.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        drafts(cx).update(cx, |drafts, cx| drafts.load(cx));
        // The core has read them already.
        let loaded = load(self.bridge.core());
        self.has_loaded(loaded, cx);
        self.is_ready = true;
        self.record(cx);
        self.keep_looking(cx);
        let bridge = self.bridge.clone();
        let about = |this: &mut Self, about, cx: &mut Context<Self>| {
            this.about = Result::ok(about).map(Arc::new);
            cx.notify();
        };
        bridge.call(Ticket::always(), |core| async move { core.about().await }, about, cx);
        for path in self.bridge.core().take_pending_open() {
            self.open_asked(path, cx);
        }
    }

    /// The files may be out of reach for a while. GitGud can be used meanwhile,
    /// but saves no settings and no tabs, and tells it only once.
    fn has_loaded(&mut self, loaded: Loaded, cx: &mut Context<Self>) {
        match loaded {
            Ok((profiles, settings)) => {
                self.is_unread = false;
                self.profiles = profiles;
                self.show_settings(settings, cx);
                for DamagedFile { file, copy } in self.bridge.core().take_damaged_settings() {
                    let text = texts(cx).with(
                        "toasts.settingsDamaged",
                        &[("file", &file.display()), ("copy", &copy.display())],
                    );
                    warn(text, cx);
                }
            }
            Err(error) => {
                if !std::mem::replace(&mut self.is_unread, true) {
                    warn(texts(cx).with("toasts.settingsUnread", &[("error", &error)]), cx);
                }
                self.load_later = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SETTINGS_RETRY).await;
                    let _ = this.update(cx, |this, cx| {
                        let (bridge, ticket) = (this.bridge.clone(), this.ticket());
                        bridge.call_ordered(ticket, load, Self::has_loaded, cx);
                    });
                });
            }
        }
    }

    fn show_settings(&mut self, loaded: Settings, cx: &mut Context<Self>) {
        let profile = self.profiles.active.clone();
        notices(cx).update(cx, |notices, cx| notices.load(&profile, cx));
        self.schedule = Schedule::new(now());
        self.ai = loaded.ai.active;
        apply_settings(loaded.ui, cx);
        let session = loaded.session.unwrap_or_default();
        self.saving = Some(Saving::new(session.clone()));
        self.load_library(cx);
        self.restore(session, cx);
        cx.notify();
    }

    /// The tabs are there at once, and fill while their repositories open.
    fn restore(&mut self, session: Session, cx: &mut Context<Self>) {
        let mut paths = Vec::new();
        for tab in session.tabs {
            let path = tab.path.clone();
            if self.tabs.add(tab) {
                self.add_repo(&path, cx);
                paths.push(path);
            }
        }
        // Others may be open, if the settings came late.
        if let Some(active) = session.active.as_ref().filter(|_| self.tabs.active().is_none()) {
            self.tabs.show(active);
        }
        self.tabs_changed(cx);
        // The one in front first.
        paths.sort_by_key(|path| Some(path) != session.active.as_ref());
        if paths.is_empty() {
            return;
        }
        let ticket = self.ticket();
        cx.spawn(async move |this, cx| {
            let mut app = cx.clone();
            let open = |path: String| {
                let (done, is_done) = futures::channel::oneshot::channel();
                let _ = this.update(&mut app, |this, cx| {
                    if !ticket.holds() || this.repo(&path).is_none() {
                        return;
                    }
                    let of = path.clone();
                    this.open_in_core(path, false, cx, move |this, opened, cx| {
                        let _ = done.send(opened.is_err());
                        match opened {
                            Ok(_) if this.repo(&of).is_none() => {} // closed meanwhile
                            Ok(summary) => this.has_opened(&of, summary, cx),
                            Err(error) => this.has_not_opened(&of, error, cx),
                        }
                    });
                });
                is_done
            };
            let mut opening = futures::stream::iter(paths.into_iter().map(open)).buffer_unordered(AT_ONCE);
            let mut missing = 0;
            while let Some(is_missing) = opening.next().await {
                missing += usize::from(is_missing == Ok(true));
            }
            drop(opening);
            let _ = this.update(cx, |_, cx| {
                if missing > 0 && ticket.holds() {
                    tell_error(texts(cx).with("toasts.tabsMissing", &[("n", &missing)]), cx);
                }
            });
        })
        .detach();
    }

    // ---- the session ----

    /// As soon as the code that changes the tabs is done.
    pub(super) fn save_session_soon(&mut self, cx: &mut Context<Self>) {
        if !self.is_ready || self.is_switching {
            return; // the tabs and the profile do not belong together
        }
        if let Some(saving) = &mut self.saving {
            saving.changed(now());
        }
        self.wait_to_save(cx);
    }

    fn wait_to_save(&mut self, cx: &mut Context<Self>) {
        let Some(wait) = self.saving.as_ref().and_then(|saving| saving.due(now())) else { return };
        // The one before this goes with it.
        self.save_later = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(wait.unsigned_abs())).await;
            let _ = this.update(cx, |this, cx| this.save_session(cx));
        });
    }

    fn save_session(&mut self, cx: &mut Context<Self>) {
        let session = self.tabs.session();
        let take = |saving: &mut Saving| saving.take(now(), &session);
        let Some(session) = self.saving.as_mut().and_then(take) else {
            return self.wait_to_save(cx);
        };
        let (bridge, ticket) = (self.bridge.clone(), self.ticket());
        let profile = self.profiles.active.clone();
        let done = |this: &mut Self, saved: Result<(), String>, cx: &mut Context<Self>| {
            let Some(saving) = &mut this.saving else { return };
            if saving.saved(now(), saved.is_ok()) {
                tell_error(saved.err().unwrap_or_default(), cx); // once is enough
            }
            this.wait_to_save(cx);
        };
        bridge.call_ordered(ticket, move |core| core.set_session(session, profile), done, cx);
    }

    /// Gives the core what is not saved yet. Before the end, and before another
    /// profile; what is given to `run_ordered` afterwards comes after it.
    pub fn save_rest(&mut self) {
        let session = self.tabs.session();
        if let Some(session) = self.saving.as_ref().and_then(|saving| saving.rest(&session)) {
            let profile = self.profiles.active.clone();
            drop(self.bridge.core().run_ordered(move |core| core.set_session(session, profile)));
        }
    }

    // ---- settings ----

    /// Applies at once and saves; when that fails, the old ones are back.
    pub fn change_settings(&mut self, change: impl FnOnce(&mut UiSettings), cx: &mut Context<Self>) {
        if self.is_switching {
            // The core would refuse it, but the answer comes when nobody waits
            // for it any more.
            return tell_error(OTHER_PROFILE, cx);
        }
        let before = settings(cx);
        let mut changed = UiSettings::clone(&before);
        change(&mut changed);
        let sent = apply_settings(changed.clone(), cx);
        let (bridge, ticket) = (self.bridge.clone(), self.ticket());
        let done = move |_: &mut Self, saved: Result<(), String>, cx: &mut Context<Self>| {
            if let Err(error) = saved {
                if Arc::ptr_eq(&settings(cx), &sent) {
                    apply_settings(UiSettings::clone(&before), cx);
                    cx.notify();
                }
                tell_error(error, cx);
            }
        };
        let profile = self.profile_id();
        bridge.call_ordered(ticket, move |core| core.set_ui_settings(profile, changed), done, cx);
        cx.notify();
    }

    // ---- profiles ----

    pub fn profiles(&self) -> &[Profile] {
        &self.profiles.profiles
    }

    pub fn profile(&self) -> Option<&Profile> {
        self.profiles.profiles.iter().find(|profile| profile.id == self.profiles.active)
    }

    /// The one that is shown, for every command that uses an account.
    pub fn profile_id(&self) -> ProfileId {
        self.profiles.active.as_str().into()
    }

    /// The core may have the next profile already while this one still shows.
    pub fn is_switching(&self) -> bool {
        self.is_switching
    }

    /// Shows the repositories of another profile. What runs in those of this
    /// one goes on.
    pub fn switch_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.is_switching || id == self.profiles.active {
            return;
        }
        self.save_rest();
        self.is_switching = true;
        cx.notify();
        let (bridge, id) = (self.bridge.clone(), id.to_owned());
        let done = |this: &mut Self, switched: Result<Profiles, String>, cx: &mut Context<Self>| {
            match switched {
                Ok(profiles) => this.show_profile(profiles, cx),
                Err(error) => tell_error(error, cx),
            }
            this.is_switching = false;
            this.until_switched.clear();
            this.record(cx);
            this.save_session_soon(cx);
            cx.notify();
        };
        let switch = move |core: &Core| core.switch_profile(id);
        bridge.call_ordered(Ticket::always(), switch, done, cx);
    }

    fn show_profile(&mut self, profiles: Profiles, cx: &mut Context<Self>) {
        self.profile.end();
        self.until_left.clear();
        for path in self.tabs.reset() {
            self.forget_repo(&path, cx);
        }
        self.history.clear();
        // The settings of the next profile show in place of those of this one.
        self.pages.leave_focus();
        self.jumps.clear();
        self.revision += 1;
        (self.log, self.is_log_open, self.is_terminal_open) = (None, false, false);
        self.library = Library::default();
        self.saving = None;
        let loaded = self.bridge.core().get_settings().map(|settings| (profiles.clone(), settings));
        self.profiles = profiles;
        self.has_loaded(loaded, cx);
    }

    /// Makes a profile and shows it. The error is for the form that asked.
    pub fn create_profile(
        &mut self,
        draft: ProfileDraft,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let created = self.bridge.core().run_ordered(move |core| core.create_profile(draft));
        cx.spawn(async move |this, cx| {
            let profiles = created.await?;
            let _ = this.update(cx, |this, cx| {
                let known: HashSet<String> = this.profiles().iter().map(|one| one.id.clone()).collect();
                let new = profiles.profiles.iter().find(|one| !known.contains(&one.id));
                let new = new.map(|one| one.id.clone());
                this.profiles.profiles = profiles.profiles;
                cx.notify();
                if let Some(id) = new {
                    forget_profile(&id, cx);
                    this.switch_profile(&id, cx);
                }
            });
            Ok(())
        })
    }
}

/// The language is one of them, and everything that is drawn has it.
fn apply_settings(ui: UiSettings, cx: &mut App) -> Arc<UiSettings> {
    let applied = Arc::new(ui);
    if settings(cx).locale != applied.locale {
        texts::init(applied.locale.as_deref(), cx);
        cx.refresh_windows();
    }
    cx.global_mut::<Shared>().settings = applied.clone();
    applied
}
