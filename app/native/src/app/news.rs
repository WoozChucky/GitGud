//! Asks the servers of all open repositories for pull requests and issues that
//! are new, by the rules of `gud_ui_core::news`, and leads to what was found.

use gpui::prelude::*;
use gpui::App;
use gud_app::{Core, ProfileId};
use gud_store::NotifySettings;
use gud_ui_core::history::SettingsTab;
use gud_ui_core::hosting::Jump;
use gud_ui_core::news::{place, Item, Kind, LIST_LENGTH};
use gud_ui_core::notices::{from_news, Facts, Notice};
use gud_ui_core::Millis;

use super::{actions, notices, settings, AppModel};
use crate::memory;
use crate::settings::open as open_settings;

/// The open ones of a repository. None when its server does not say: not
/// connected, not supported or out of reach. The next look may do better.
async fn open_ones(core: Core, profile: ProfileId, path: String, kind: Kind) -> Option<(String, Vec<Item>)> {
    let host = core.integrations_status(profile, path).await.ok()?.host?;
    let at = place(host.provider(), host.server(), &host.repo().owner, &host.repo().name);
    let (open, limit) = ("open".to_owned(), Some(LIST_LENGTH));
    let items = match kind {
        Kind::Pulls => {
            let pulls = core.repo_pulls(host, open, limit).await.ok()?.into_iter();
            pulls
                .map(|pull| Item {
                    number: pull.number,
                    title: pull.title,
                    author: pull.author.login,
                    url: pull.url,
                })
                .collect()
        }
        Kind::Issues => {
            let issues = core.repo_issues(host, open, limit).await.ok()?.into_iter();
            issues
                .map(|issue| Item {
                    number: issue.number,
                    title: issue.title,
                    author: issue.author.login,
                    url: issue.url,
                })
                .collect()
        }
    };
    Some((at, items))
}

fn is_wanted(kind: Kind, notify: &NotifySettings) -> bool {
    match kind {
        Kind::Pulls => notify.pulls,
        Kind::Issues => notify.issues,
    }
}

impl AppModel {
    pub(super) fn load_news(&mut self, cx: &App) {
        let profile = &self.profiles.active;
        let saved = memory::get(&format!("gg.news.{profile}"), cx);
        self.news.load(profile, saved.as_ref());
    }

    /// When the time has come. One question after the other, and none any more
    /// as soon as nobody can see the window.
    pub fn ask_for_news(&mut self, now: Millis, cx: &mut Context<Self>) {
        if !self.is_visible || self.is_switching || !self.has_settings() {
            return;
        }
        let settings = settings(cx);
        let paths: Vec<_> = self.tabs.tabs().iter().map(|tab| tab.path.clone()).collect();
        let Some(look) = self.news.begin(now, settings.sync.minutes, &paths, &settings.notify) else {
            return;
        };
        memory::set(look.save, cx);
        let (id, ticket, profile) = (look.id, self.ticket(), self.profile_id());
        cx.spawn(async move |this, cx| {
            for (path, kind) in look.questions {
                let asked = this.update(cx, |this, cx| {
                    let is_asked = ticket.holds()
                        && !this.is_switching
                        && this.is_visible
                        && this.tabs.get(&path).is_some()
                        && is_wanted(kind, &super::settings(cx).notify);
                    let (profile, of) = (profile.clone(), path.clone());
                    is_asked.then(|| {
                        this.bridge
                            .core()
                            .run(move |core| async move { Ok(open_ones(core, profile, of, kind).await) })
                    })
                });
                let Ok(asked) = asked else { return };
                let Some(asked) = asked else { continue };
                let found = asked.await.ok().flatten();
                let told = this.update(cx, |this, cx| {
                    if ticket.holds() {
                        this.has_news(id, &path, kind, found, cx);
                    }
                });
                if told.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, _| this.news.end(id));
        })
        .detach();
    }

    pub fn is_asking_for_news(&self) -> bool {
        self.news.is_looking()
    }

    fn has_news(
        &mut self,
        look: u64,
        path: &str,
        kind: Kind,
        found: Option<(String, Vec<Item>)>,
        cx: &mut Context<Self>,
    ) {
        // Switched off since: the next look forgets what was seen. Or closed: it
        // is told when somebody opens it again.
        if !is_wanted(kind, &settings(cx).notify) || self.tabs.get(path).is_none() {
            return;
        }
        let told = self.news.answer(look, path, kind, found);
        memory::set(told.save, cx);
        if told.fresh.is_empty() {
            return;
        }
        let repo = self.label(path);
        notices(cx).update(cx, |notices, cx| {
            for facts in from_news(path, &repo, kind, told.fresh) {
                notices.add(facts, false, cx);
            }
        });
    }

    /// The user has just made it, so nobody has to tell them.
    pub(super) fn knows_pull(&mut self, path: &str, number: u64, cx: &mut Context<Self>) {
        let save = self.news.known(path, Kind::Pulls, number);
        memory::set(save, cx);
    }

    /// Shows what a notice is about, for those of a repository. A repository
    /// that was closed is opened again.
    pub fn open_notice(&mut self, notice: &Notice, cx: &mut Context<Self>) {
        match &notice.facts {
            Facts::Error { .. } | Facts::Update { .. } | Facts::Kept { .. } => {}
            // This is that interface, so what is left is the way back.
            Facts::Native => cx.defer(|cx| open_settings(SettingsTab::General, cx)),
            Facts::Issue { url, .. } => {
                let url = url.clone();
                cx.defer(move |cx| actions::open_web(Some(url), cx));
            }
            Facts::Commits { path, .. } | Facts::Pulls { path, .. } | Facts::Issues { path, .. } => {
                self.open(path, cx);
            }
            Facts::Pull { path, number, url, .. } => {
                let (this, of, number, url) = (cx.weak_entity(), path.clone(), *number, url.clone());
                let then = move |cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.find_pull(of, number, url, cx));
                };
                self.open_from(path, None, then, cx);
            }
        }
    }

    /// Merged or closed since, its page tells more than the list of open ones.
    fn find_pull(&mut self, path: String, number: u64, url: String, cx: &mut Context<Self>) {
        let (bridge, ticket) = (self.bridge.clone(), self.ticket());
        let (profile, of, wanted) = (self.profile_id(), path.clone(), url.clone());
        let work = move |core: Core| async move {
            let Some(host) = core.integrations_status(profile, of).await?.host else { return Ok(None) };
            let open = core.repo_pulls(host.clone(), "open".into(), Some(LIST_LENGTH)).await?;
            // The remote can be another repository by now, which has its own.
            let pull = open.into_iter().find(|pull| pull.number == number && pull.url == wanted);
            Ok(pull.map(|pull| (host, pull)))
        };
        let done = move |this: &mut Self, found: Result<_, String>, cx: &mut Context<Self>| {
            // Whoever went on to something else is not called back.
            if this.tabs.active() != Some(path.as_str()) {
                return;
            }
            match found.ok().flatten() {
                Some((host, pull)) => this.jump_to_pull(Jump { path, host, pull }, cx),
                None => cx.defer(move |cx| actions::open_web(Some(url), cx)),
            }
        };
        bridge.call(ticket, work, done, cx);
    }
}
