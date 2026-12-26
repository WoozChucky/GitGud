//! What does not say which profile it is for: it takes the logins, or changes
//! the lists, of the one that the core has. That can be the next one already
//! while the last one still shows, so nothing of it begins then. This and
//! [`flow`](super::flow) are the only ways to it; `clippy.toml` knows the names.
#![allow(clippy::disallowed_methods)]

use std::future::Future;

use gpui::prelude::*;
use gud_app::account::OTHER_PROFILE;
use gud_app::remotes::BackgroundFetch;
use gud_app::Core;

use super::{tell_error, AppModel};

impl AppModel {
    /// Fetches without asking for a password.
    pub fn fetch_in_background(
        &self,
        path: String,
    ) -> impl Future<Output = Result<BackgroundFetch, String>> + use<> {
        self.begin(|core| async move { core.fetch_in_background(path).await })
    }

    /// See `Core::clone_repo`.
    pub fn clone_repo(
        &self,
        id: String,
        url: String,
        parent: String,
        name: String,
    ) -> impl Future<Output = Result<String, String>> + use<> {
        self.begin(|core| async move { core.clone_repo(id, url, parent, name).await })
    }

    pub fn set_favorite(&mut self, path: &str, favorite: bool, cx: &mut Context<Self>) {
        let path = path.to_owned();
        let change = move |core: &Core| match favorite {
            true => core.add_favorite(path),
            false => core.remove_favorite(path),
        };
        if self.may_begin(cx) {
            self.change_library(change, cx);
        }
    }

    pub fn remove_recent(&mut self, path: &str, cx: &mut Context<Self>) {
        let path = path.to_owned();
        if self.may_begin(cx) {
            self.change_library(move |core| core.remove_recent(path), cx);
        }
    }

    /// False while another profile comes, which is told.
    pub(super) fn may_begin(&self, cx: &mut Context<Self>) -> bool {
        if self.is_switching {
            tell_error(OTHER_PROFILE, cx);
        }
        !self.is_switching
    }

    /// Begins at once, or answers that nothing was done.
    fn begin<T, Fut, W>(&self, work: W) -> impl Future<Output = Result<T, String>> + use<T, Fut, W>
    where
        W: FnOnce(Core) -> Fut,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
    {
        let task = (!self.is_switching).then(|| self.bridge.core().run(work));
        async move {
            match task {
                Some(task) => task.await,
                None => Err(OTHER_PROFILE.into()),
            }
        }
    }
}
