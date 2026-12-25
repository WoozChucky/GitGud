//! Looks for new commits without being asked, by the rules of
//! `gud_ui_core::sync`.

use std::time::Duration;

use gpui::prelude::*;
use gud_git::StatusReport;
use gud_ui_core::notices::Facts;
use gud_ui_core::repo::Scope;
use gud_ui_core::sync::{arrived, Active, Look, Situation, TICK};
use gud_ui_core::Millis;
use windows_sys::Win32::Networking::WinInet::InternetGetConnectedState;

use super::{notices, now, settings, AppModel};

/// Windows knows when no network is there at all. When in doubt there is one.
pub(super) fn is_online() -> bool {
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
        }
        let Some(path) = tick.fetch else { return };
        let (bridge, ticket, of) = (self.bridge.clone(), self.ticket(), path.clone());
        let work = |core: gud_app::Core| async move {
            // Its failure is an answer too: see `finish`.
            let fetched = core.fetch_in_background(of.clone()).await;
            let after = match &fetched {
                Ok(true) => core.repo_status(of).await.ok(),
                _ => None,
            };
            Ok((fetched, after))
        };
        type Fetched = (Result<bool, String>, Option<StatusReport>);
        let done = move |this: &mut Self, fetched: Result<Fetched, String>, cx: &mut Context<Self>| {
            let (fetched, after) = fetched.unwrap_or_else(|error| (Err(error), None));
            this.schedule.finish(&path, now(), fetched.as_ref().copied().map_err(String::as_str));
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
        bridge.call(ticket, work, done, cx);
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
