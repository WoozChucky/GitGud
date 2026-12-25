//! Looks for new commits without being asked, by the rules of
//! `gud_ui_core::sync`.

use std::time::Duration;

use gpui::prelude::*;
use gud_app::remotes::BackgroundFetch;
use gud_git::StatusReport;
use gud_ui_core::notices::Facts;
use gud_ui_core::repo::Scope;
use gud_ui_core::sync::{arrived, Active, Look, Situation, TICK};
use gud_ui_core::Millis;
use windows_sys::Win32::Networking::WinInet::InternetGetConnectedState;

use super::{notices, now, settings, AppModel};

/// Windows knows when no network is there at all. When in doubt there is one,
/// and so when everything goes through a proxy, which may be on this computer.
pub(super) fn is_online() -> bool {
    if ["HTTPS_PROXY", "ALL_PROXY"].iter().any(|name| std::env::var_os(name).is_some()) {
        return true;
    }
    let mut kind = 0;
    // SAFETY: it writes a number, and the second argument has to be zero.
    unsafe { InternetGetConnectedState(&mut kind, 0) != 0 }
}

impl AppModel {
    pub(super) fn keep_looking(&mut self, cx: &mut Context<Self>) {
        let every = Duration::from_millis(TICK.unsigned_abs());
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(every).await;
            if this.update(cx, |this, cx| this.look(cx)).is_err() {
                return;
            }
        })
        .detach();
    }

    /// Whether anybody can see the window.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.is_visible = visible;
        if visible {
            self.look(cx);
        }
    }

    /// Also when the window gets the focus.
    pub fn look(&mut self, cx: &mut Context<Self>) {
        let repo = self.active().map(|repo| repo.read(cx));
        let active = repo.map(|repo| Active {
            path: repo.path(),
            has_remotes: repo.data().remotes.as_ref().is_some_and(|remotes| !remotes.is_empty()),
            busy: repo.operations().is_any(),
        });
        let minutes = settings(cx).sync.minutes;
        let situation = Situation {
            minutes,
            visible: self.is_visible,
            online: minutes > 0 && self.is_visible && is_online(),
            // Without the settings nobody knows whether to look.
            switching: self.is_switching || !self.has_settings(),
            active,
        };
        let before = repo.and_then(|repo| repo.data().status.clone());
        let tick = self.schedule.tick(now(), &situation);
        if tick.poll {
            self.look_for_news(cx);
            self.ask_for_news(now(), cx);
        }
        let Some(path) = tick.fetch else { return };
        let (core, ticket, of) = (self.bridge.core().clone(), self.ticket(), path.clone());
        let fetched = self.fetch_in_background(of.clone());
        let asked = of.clone();
        let done = move |this: &mut Self,
                         fetched: Result<BackgroundFetch, String>,
                         after: Option<StatusReport>,
                         cx: &mut Context<Self>| {
            let ran = fetched.as_ref().map(|fetched| fetched.ran).map_err(String::as_str);
            this.schedule.finish(&path, now(), ran);
            cx.notify();
            // New commits reach the screen by the change of files too, but
            // that need not have come yet.
            let news = before.zip(after).and_then(|(before, after)| arrived(&before, &after));
            let Some(news) = news else { return };
            this.refresh(&path, Scope::All, cx);
            if settings(cx).notify.commits {
                let repo = this.label(&path);
                let facts = Facts::Commits { path, repo, upstream: news.upstream, count: news.count };
                notices(cx).update(cx, |notices, cx| notices.add(facts, false, cx));
            }
        };
        cx.spawn(async move |this, cx| {
            let fetched = fetched.await;
            let after = match &fetched {
                Ok(BackgroundFetch { has_news: true, .. }) => {
                    core.run(|core| async move { core.repo_status(asked).await }).await.ok()
                }
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                if ticket.holds() {
                    done(this, fetched, after, cx);
                } else if fetched.is_ok_and(|fetched| fetched.ran) {
                    this.fetched(&of, now(), cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn fetched(&mut self, path: &str, now: Millis, cx: &mut Context<Self>) {
        self.schedule.fetched(path, now);
        cx.notify();
    }

    /// How fresh the remote branches of a repository are.
    pub fn last_look(&self, path: &str) -> Option<&Look> {
        self.schedule.last_look(path)
    }
}
