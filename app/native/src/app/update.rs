//! New versions of GitGud: looks for them, downloads one while work goes on,
//! and hands over to its installer. When and what to say is up to
//! `gud_ui_core::updates`.

use std::time::Duration;

use gpui::{prelude::*, App, AsyncWindowContext, Task, WeakEntity, Window};
use gud_app::updating::UpdateInfo;
use gud_ui_core::notices::Facts;
use gud_ui_core::updates::{self, Looks, Refusal};
use gud_ui_core::Question;

use super::sync::is_online;
use super::{actions, notices, now, tell, tell_error, AppModel};
use crate::memory;
use crate::overlay::ConfirmDialog;
use crate::soon::{self, After};
use crate::start;
use crate::texts::texts;

#[derive(Default)]
pub(super) struct Update {
    looks: Looks,
    /// The last answer.
    info: Option<UpdateInfo>,
    /// Percent.
    downloading: Option<u8>,
    /// The version that waits in the core.
    downloaded: Option<String>,
    /// From the press of the button until it is refused, or GitGud ends.
    is_under_way: bool,
}

impl AppModel {
    /// What GitGud knows about its versions; None before the first answer.
    pub fn update(&self) -> Option<&UpdateInfo> {
        self.update.info.as_ref()
    }

    /// How much of the new version is downloaded, in percent, while it is.
    pub fn downloading(&self) -> Option<u8> {
        self.update.downloading
    }

    /// Looks soon after the start and then every few hours.
    pub fn watch_for_updates(&mut self, cx: &mut Context<Self>) {
        let wait =
            |cx: &App, time: i64| cx.background_executor().timer(Duration::from_millis(time.unsigned_abs()));
        let first = wait(cx, updates::FIRST);
        cx.spawn(async move |this, cx| {
            first.await;
            loop {
                let look = this.update(cx, |this, cx| {
                    let is_time = this.update.looks.is_time(now()) && !this.update.is_under_way;
                    (is_time && is_online()).then(|| this.check_for_update(false, cx))
                });
                match look {
                    Ok(Some(look)) => drop(look.await),
                    Ok(None) => {}
                    Err(_) => return,
                }
                cx.update(|cx| wait(cx, updates::TICK)).await;
            }
        })
        .detach();
    }

    /// Asks the server. With `announce` the user hears of it also when there is
    /// nothing new, or no answer. The task says whether there was one; without
    /// anybody who waits for it, it has to be detached.
    pub fn check_for_update(&mut self, announce: bool, cx: &mut Context<Self>) -> Task<bool> {
        let answer = self.bridge.core().run_at_once(|core| async move { core.check_for_updates().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let is_answer = answer.is_ok();
            let _ = this.update(cx, |this, cx| match answer {
                Ok(info) => this.has_looked(info, announce, cx),
                Err(error) if announce => refuse(updates::refusal(&error), cx),
                Err(_) => {} // nobody asked
            });
            cx.update(|cx| soon::draw(After::News, cx));
            is_answer
        })
    }

    fn has_looked(&mut self, info: UpdateInfo, announce: bool, cx: &mut Context<Self>) {
        self.update.looks.answered(now());
        let latest = info.latest.as_deref();
        notices(cx).update(cx, |all, cx| all.change(cx, |all| all.settle_updates(latest)));
        let news = latest.and_then(|latest| {
            let save = updates::tell_once(latest, |key| memory::get(key, cx))?;
            Some((save, Facts::Update { version: latest.to_owned() }))
        });
        if let Some((save, facts)) = news {
            memory::set(save, cx);
            notices(cx).update(cx, |all, cx| all.add(facts, false, cx));
        }
        if announce && latest.is_none() {
            tell(updates::is_latest(&info.current).text(&texts(cx)), cx);
        }
        self.update.info = Some(info);
        cx.notify();
    }

    /// The download goes on, see `Event::UpdateProgress`.
    pub(super) fn update_progress(&mut self, received: u64, total: Option<u64>, cx: &mut Context<Self>) {
        let percent = updates::percent(received, total);
        if self.update.downloading.is_some() && percent.is_some() && percent != self.update.downloading {
            self.update.downloading = percent;
            cx.notify();
        }
    }

    /// Downloads first and asks then: work goes on meanwhile, and the restart
    /// comes when it suits. A copy that was not installed opens the page of the
    /// version instead.
    pub fn install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = &self.update.info else { return };
        let Some(latest) = info.latest.clone() else { return };
        if self.update.is_under_way {
            return;
        }
        if !info.installable {
            return actions::open_web(info.url.clone(), cx);
        }
        self.update.is_under_way = true;
        cx.spawn_in(window, async move |this, cx| {
            let refused = install(&this, latest, cx).await.err();
            let _ = this.update(cx, |this, cx| {
                this.update.is_under_way = false;
                this.update.downloading = None;
                if let Some(refusal) = refused.flatten() {
                    refuse(refusal, cx);
                }
                cx.notify();
            });
            let _ = cx.update(|_, cx| soon::draw(After::News, cx));
        })
        .detach();
    }

    /// Whether Git works somewhere, or a commit is being asked about.
    pub fn is_at_work(&self, cx: &App) -> bool {
        let open = self.open.values().map(|open| &open.repo);
        let closed = self.at_work.values().map(|(repo, _)| repo);
        open.chain(closed).any(|repo| repo.read(cx).is_at_work())
    }
}

pub(crate) fn refuse(refusal: Refusal, cx: &mut App) {
    match refusal {
        Refusal::Later(label) => tell(label.text(&texts(cx)), cx),
        Refusal::Failed(label) => tell_error(label.text(&texts(cx)), cx),
    }
}

/// All steps, up to the end of GitGud. An error without a refusal means that the
/// user does not want it now, or that the window is gone.
async fn install(
    this: &WeakEntity<AppModel>,
    latest: String,
    cx: &mut AsyncWindowContext,
) -> Result<(), Option<Refusal>> {
    let gone = |_| None;
    let failed = |error: String| Some(updates::refusal(&error));
    let core = this.read_with(cx, |this, _| this.bridge.core().clone()).map_err(gone)?;
    let downloaded = this.read_with(cx, |this, _| this.update.downloaded.clone()).map_err(gone)?;
    let version = match downloaded.filter(|version| *version == latest) {
        Some(version) => version,
        None => {
            let download = this.update(cx, |this, cx| {
                this.update.downloading = Some(0);
                cx.notify();
                this.bridge.core().run_at_once(|core| async move { core.download_update().await })
            });
            let version = download.map_err(gone)?.await.map_err(failed)?;
            let keep = version.clone();
            this.update(cx, |this, cx| {
                (this.update.downloading, this.update.downloaded) = (None, Some(keep));
                cx.notify();
            })
            .map_err(gone)?;
            version
        }
    };

    let answer = cx.update(|window, cx| {
        let Question { title, message, yes, .. } = updates::ready(&version);
        let texts = texts(cx);
        let dialog = ConfirmDialog::new(title.text(&texts)).message(message.text(&texts));
        let dialog = yes.into_iter().fold(dialog, |dialog, yes| dialog.confirm_label(yes.text(&texts)));
        dialog.ask(window, cx)
    });
    if !answer.map_err(|_| None)?.await {
        return Err(None);
    }
    // GitGud ends with it, and with it what is not saved.
    if let Some(may_end) = cx.update(crate::merge::may_end).map_err(|_| None)? {
        if !may_end.await {
            return Err(None);
        }
    }

    this.update(cx, |this, _| this.save_rest()).map_err(gone)?;
    start::saved(&core, cx).await;
    // The core knows what of Git runs right now, but not of what follows it.
    if this.read_with(cx, |this, cx| this.is_at_work(cx)).map_err(gone)? {
        return Err(Some(updates::busy()));
    }
    // On this thread, so that nothing can be typed or started before the end.
    cx.update(|_, cx| {
        // The installer may end this process at once, which is no crash.
        core.install_update(|| start::leave(cx)).map_err(failed)?;
        start::quit(cx);
        Ok(())
    })
    .map_err(|_| None)?
}
