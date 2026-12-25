//! What somebody outside asks GitGud to open: the start of the program, a
//! further start, or the `gud` command.

use std::future::Future;
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::select;
use gpui::{prelude::*, AsyncApp, WeakEntity};

use super::AppModel;

/// How long a folder may take to open before others go on without it. One on a
/// network that is gone takes minutes.
const OPENING: Duration = Duration::from_secs(10);

impl AppModel {
    /// One after another: the tabs come in the order asked for, and the last one
    /// that opens stays in front.
    pub(super) fn open_asked(&mut self, path: String, cx: &mut Context<Self>) {
        self.asked.push_back(path);
        if self.is_opening_asked {
            return;
        }
        self.is_opening_asked = true;
        cx.spawn(async move |this, cx| loop {
            let next = this.update(cx, |this, cx| {
                let path = this.asked.pop_front();
                this.is_opening_asked = path.is_some();
                // On its own, because it goes on when the time is up.
                path.map(|path| {
                    let (done, is_done) = oneshot::channel();
                    cx.spawn(async move |this, cx| {
                        show(this, path, cx).await;
                        let _ = done.send(());
                    })
                    .detach();
                    is_done
                })
            });
            let Ok(Some(is_done)) = next else { return };
            select(is_done, Box::pin(cx.background_executor().timer(OPENING))).await;
        })
        .detach();
    }

    /// Waits while the profile changes.
    pub(crate) fn switched(&mut self) -> impl Future<Output = ()> + use<> {
        let (done, is_done) = oneshot::channel();
        if self.is_switching {
            self.until_switched.push(done);
        } // otherwise it is dropped, which is an answer too
        async { is_done.await.unwrap_or_default() }
    }

    /// Waits until another profile is there, which may be never.
    pub(super) fn left(&mut self) -> impl Future<Output = ()> + use<> {
        let (done, is_done) = oneshot::channel();
        self.until_left.retain(|waiting| !waiting.is_canceled());
        self.until_left.push(done);
        async { is_done.await.unwrap_or_default() }
    }
}

/// Until the repository shows, or cannot be opened. Another profile gives up
/// what is opening, but whoever asked for it still waits.
async fn show(this: WeakEntity<AppModel>, path: String, cx: &mut AsyncApp) {
    loop {
        let Ok(switched) = this.update(cx, |this, _| this.switched()) else { return };
        switched.await;
        let (done, is_done) = oneshot::channel();
        let opening = this.update(cx, |this, cx| {
            let of = cx.weak_entity();
            let then = move |cx: &mut gpui::App| {
                let is_switching = of.read_with(cx, |this, _| this.is_switching);
                let _ = done.send(is_switching.unwrap_or_default());
            };
            this.open_from(&path, None, then, cx);
            this.ticket()
        });
        let Ok(profile) = opening else { return };
        // Without an answer it was given up, or could not be opened.
        if let Ok(false) = is_done.await {
            return;
        }
        let Ok(switched) = this.update(cx, |this, _| this.switched()) else { return };
        switched.await;
        if profile.holds() {
            return;
        }
    }
}
