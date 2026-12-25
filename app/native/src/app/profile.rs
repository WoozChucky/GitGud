//! Loading a profile, changing it, and remembering its tabs.

use std::fmt::Display;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui::{prelude::*, App, Task};
use gud_app::account::OTHER_PROFILE;
use gud_app::{Core, ProfileId};
use gud_store::{DamagedFile, Profile, ProfileDraft, Profiles, Session, Settings, UiSettings};
use gud_ui_core::sync::Schedule;
use gud_ui_core::tabs::Saving;
use gud_ui_core::Save;
use serde_json::Value;

use super::stores::forget_profile;
use super::{drafts, notices, now, settings, tell_error, warn, AppModel, Library, Shared};
use crate::bridge::Ticket;
use crate::memory;
use crate::texts::{self, texts, Translate as _};
use crate::ui::{tell_failure, Saved};

/// How many saved repositories are opened at the same time. Each runs Git.
const AT_ONCE: usize = 4;

/// Until settings that could not be read are tried again.
const SETTINGS_RETRY: Duration = Duration::from_secs(5);

/// Set by the core when it ended without having saved all tabs and settings.
const UNSAVED: &str = "gg.unsaved";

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
        if memory::get(UNSAVED, cx).is_some() {
            memory::set(Save { key: UNSAVED.into(), value: Value::Null }, cx);
            warn(cx.t("toasts.unsavedAtEnd"), cx);
        }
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
                self.unread = None;
                self.stored.profiles = profiles.profiles.clone();
                self.profiles = profiles;
                self.show_settings(settings, cx);
                self.tell_damaged(cx);
            }
            Err(error) => {
                if self.unread.replace(error.clone()).is_none() {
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

    /// Settings that are gone without anybody having asked.
    pub(super) fn tell_damaged(&self, cx: &mut Context<Self>) {
        for DamagedFile { file, copy } in self.bridge.core().take_damaged_settings() {
            let names: [(&str, &dyn Display); 2] = [("file", &file.display()), ("copy", &copy.display())];
            warn(texts(cx).with("toasts.settingsDamaged", &names), cx);
        }
    }

    fn show_settings(&mut self, loaded: Settings, cx: &mut Context<Self>) {
        let profile = self.profiles.active.clone();
        notices(cx).update(cx, |notices, cx| notices.load(&profile, cx));
        self.load_news(cx);
        self.schedule = Schedule::new(now());
        self.ai = loaded.ai.active;
        self.stored.settings = apply_settings(loaded.ui, cx);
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

    /// Applies at once and saves, both for the profile of now. When that fails,
    /// what is stored is back.
    pub fn change_settings(&mut self, change: impl FnOnce(&mut UiSettings), cx: &mut Context<Self>) {
        let saved = self.save_settings(change, cx);
        tell_failure(saved, cx);
    }

    /// The same for whoever says it when that fails, and waits for it.
    pub fn save_settings(&mut self, change: impl FnOnce(&mut UiSettings), cx: &mut Context<Self>) -> Saved {
        if !self.has_settings() {
            // These are not the user's, and would take the place of those that are.
            let error = self.unread.clone().unwrap_or_default();
            return Task::ready(Err(texts(cx).with("toasts.settingsUnread", &[("error", &error)])));
        }
        if self.is_switching {
            // They still show, but nobody knows whose they are in a moment.
            return Task::ready(Err(OTHER_PROFILE.into()));
        }
        let before = UiSettings::clone(&settings(cx));
        let mut changed = before.clone();
        change(&mut changed);
        let sent = apply_settings(changed.clone(), cx);
        cx.notify();
        let ticket = self.ticket();
        // The next profile can be the active one before this has its turn.
        let profile = self.profile_id();
        let save = move |core: &Core| core.set_ui_settings(profile, before, changed);
        let saved = self.bridge.core().run_ordered(save);
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |this, cx| {
                if !ticket.holds() {
                    return;
                }
                if let Ok(saved) = &saved {
                    this.stored.settings = Arc::new(saved.clone());
                }
                // A change after this one has an answer of its own. In this one
                // is also what another window changed.
                if Arc::ptr_eq(&settings(cx), &sent) {
                    apply_settings(UiSettings::clone(&this.stored.settings), cx);
                    cx.notify();
                }
            });
            saved.map(drop)
        })
    }

    /// By another program, which can have chosen another AI too.
    pub(super) fn accounts_changed_elsewhere(&mut self, cx: &mut Context<Self>) {
        self.accounts_changed(cx);
        let (ticket, profile) = (self.ticket(), self.profile_id());
        let config = self.bridge.core().run_ordered(move |core| core.ai_get_config(profile));
        cx.spawn(async move |this, cx| {
            // The page of the AI says it when that fails.
            let Ok(config) = config.await else { return };
            let _ = this.update(cx, |this, cx| {
                if ticket.holds() {
                    this.set_ai(config.active, cx);
                }
            });
        })
        .detach();
    }

    /// The AI provider in use is another one, or none.
    pub fn set_ai(&mut self, active: Option<String>, cx: &mut Context<Self>) {
        if self.ai != active {
            self.ai = active;
            cx.notify();
        }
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
        drafts(cx).update(cx, |drafts, cx| drafts.change(cx, |drafts| (None, drafts.stop_all_writing())));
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

    /// Shows the change at once and saves it. When that fails, what is stored is
    /// back.
    pub fn change_profile(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut Profile),
        cx: &mut Context<Self>,
    ) -> Saved {
        let Some(profile) = self.profiles.profiles.iter_mut().find(|profile| profile.id == id) else {
            return Task::ready(Err(OTHER_PROFILE.into()));
        };
        change(profile);
        let Profile { id, name, color, git_name, git_email } = profile.clone();
        let draft = ProfileDraft { name, color, git_name, git_email };
        self.stored.changes += 1;
        cx.notify();
        let change = self.stored.changes;
        let saved = self.bridge.core().run_ordered(move |core| core.update_profile(id, draft));
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(saved) = &saved {
                    this.stored.profiles.clone_from(&saved.profiles);
                }
                // Another change is on its way there, and shown.
                if change == this.stored.changes {
                    this.profiles.profiles = this.stored.profiles.clone();
                    cx.notify();
                }
            });
            saved.map(drop)
        })
    }

    /// Removes a profile with its settings and secrets. Not the active one and
    /// not the default one: the core refuses those.
    pub fn delete_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        let of = id.to_owned();
        // It may be gone although something of it could not be removed.
        let delete = {
            let id = of.clone();
            move |core: &Core| {
                let error = core.delete_profile(id).err();
                Ok((core.list_profiles()?, error))
            }
        };
        let done = move |this: &mut Self,
                         deleted: Result<(Profiles, Option<String>), String>,
                         cx: &mut Context<Self>| {
            let error = match deleted {
                Ok((profiles, error)) => {
                    if profiles.get(&of).is_none() {
                        forget_profile(&of, cx);
                    }
                    this.has_profiles(profiles, cx);
                    error
                }
                Err(error) => Some(error),
            };
            if let Some(error) = error {
                tell_error(error, cx);
            }
        };
        self.bridge.clone().call_ordered(Ticket::always(), delete, done, cx);
    }

    /// The list is another one. Which profile is shown stays as it is.
    fn has_profiles(&mut self, profiles: Profiles, cx: &mut Context<Self>) {
        self.stored.profiles = profiles.profiles.clone();
        self.profiles.profiles = profiles.profiles;
        cx.notify();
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
                // It comes last. Its id can be one that was in the list before.
                let new = profiles.profiles.last().map(|one| one.id.clone());
                this.has_profiles(profiles, cx);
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
