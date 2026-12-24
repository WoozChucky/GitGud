//! The repositories the start page offers.

use gpui::prelude::*;
use gud_app::Core;
use gud_repos::RepoInfo;

use super::{tell_error, AppModel};

#[derive(Clone, Default)]
pub struct Library {
    pub favorites: Vec<String>,
    pub recent: Vec<String>,
    /// Found on disk next to the known ones; None while GitGud looks.
    pub discovered: Option<Vec<RepoInfo>>,
}

impl AppModel {
    pub fn library(&self) -> &Library {
        &self.library
    }

    /// The favourites and the recent ones.
    pub(super) fn load_library(&mut self, cx: &mut Context<Self>) {
        self.change_library(|_| Ok(()), cx);
    }

    /// Looks for repositories on disk. Known ones say where to look, so do it
    /// whenever the list is shown.
    pub fn find_repos(&mut self, cx: &mut Context<Self>) {
        let (bridge, ticket) = (self.bridge.clone(), self.ticket());
        let done = |this: &mut Self, found: Result<Vec<RepoInfo>, String>, cx: &mut Context<Self>| {
            let found = found.unwrap_or_else(|error| {
                tell_error(error, cx);
                Vec::new()
            });
            this.library.discovered = Some(found);
            cx.notify();
        };
        bridge.call(ticket, |core| async move { core.list_repos().await }, done, cx);
    }

    pub fn set_favorite(&mut self, path: &str, favorite: bool, cx: &mut Context<Self>) {
        let path = path.to_owned();
        let change = move |core: &Core| match favorite {
            true => core.add_favorite(path),
            false => core.remove_favorite(path),
        };
        self.change_library(change, cx);
    }

    pub fn remove_recent(&mut self, path: &str, cx: &mut Context<Self>) {
        let path = path.to_owned();
        self.change_library(move |core| core.remove_recent(path), cx);
    }

    fn change_library(
        &mut self,
        change: impl FnOnce(&Core) -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let (bridge, ticket) = (self.bridge.clone(), self.ticket());
        let work = move |core: &Core| {
            let changed = change(core);
            // Also after a failure: what is shown has to be what is saved.
            Ok((changed, core.list_favorites()?, core.list_recent()?))
        };
        type Lists = (Result<(), String>, Vec<String>, Vec<String>);
        let done = |this: &mut Self, lists: Result<Lists, String>, cx: &mut Context<Self>| {
            let failed = match lists {
                Ok((changed, favorites, recent)) => {
                    if (&this.library.favorites, &this.library.recent) != (&favorites, &recent) {
                        (this.library.favorites, this.library.recent) = (favorites, recent);
                        cx.notify();
                    }
                    changed.err()
                }
                Err(error) => Some(error),
            };
            if let Some(error) = failed {
                tell_error(error, cx);
            }
        };
        bridge.call_ordered(ticket, work, done, cx);
    }
}
