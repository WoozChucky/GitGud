//! What the window shows: a repository or the start page, or a page above them.
//! What is behind a page stays as it is, terminals too.

use gpui::{prelude::*, App, Entity};
use gud_app::hosting::Host;
use gud_integrations::PullRequest;
use gud_ui_core::history::SettingsTab;
use gud_ui_core::hosting::Jump;

use super::{AppModel, RepoState};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    /// The one in front, or the start page.
    #[default]
    Repositories,
    Settings(SettingsTab),
    /// The pull requests of all open repositories.
    Focus,
}

/// The settings lie above the focus view, and closing them leads back to it.
#[derive(Default)]
pub(super) struct Pages {
    settings: Option<SettingsTab>,
    is_focus: bool,
}

impl Pages {
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// For another profile. Its settings show instead of those of this one.
    pub fn leave_focus(&mut self) {
        self.is_focus = false;
    }
}

impl AppModel {
    pub fn page(&self) -> Page {
        match self.pages.settings {
            Some(tab) => Page::Settings(tab),
            None if self.pages.is_focus => Page::Focus,
            None => Page::Repositories,
        }
    }

    /// The repository in front, unless a page covers it.
    pub fn front(&self) -> Option<&Entity<RepoState>> {
        self.active().filter(|_| self.page() == Page::Repositories)
    }

    /// Nothing happens without a repository for the focus view. A repository
    /// that is still being opened does not take the page away again.
    pub fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        match page {
            Page::Repositories => self.pages.close(),
            Page::Settings(tab) => self.pages.settings = Some(tab),
            Page::Focus if self.tabs.tabs().is_empty() => return,
            Page::Focus => self.pages = Pages { settings: None, is_focus: true },
        }
        if page != Page::Repositories {
            self.tabs.ask_to_show();
        }
        self.record(cx);
        cx.notify();
    }

    /// Back to what is below them.
    pub fn close_settings(&mut self, cx: &mut Context<Self>) {
        if self.pages.settings.take().is_some() {
            self.record(cx);
            cx.notify();
        }
    }

    // ---- what comes from servers ----

    /// Goes up when the accounts of the profile change. What came from a server
    /// before does not count any more.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Goes up when it is time to look for news.
    pub fn poll(&self) -> u64 {
        self.poll
    }

    /// After every change of an account or of the address of a server.
    pub fn accounts_changed(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        cx.notify();
    }

    /// Every few minutes while the window can be seen.
    pub fn look_for_news(&mut self, cx: &mut Context<Self>) {
        self.poll += 1;
        cx.notify();
    }

    /// Opens a repository and there this pull request, when the repository can
    /// be opened.
    pub fn jump_to_pull(&mut self, jump: Jump<Host, PullRequest>, cx: &mut Context<Self>) {
        let (path, this) = (jump.path.clone(), cx.weak_entity());
        let then = move |cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.jumps.set(jump);
                cx.notify();
            });
        };
        self.open_from(&path, None, then, cx);
    }

    /// The same for one that was just made there, without changing what is in
    /// front. The lists look for it.
    pub fn show_new_pull(&mut self, jump: Jump<Host, PullRequest>, cx: &mut Context<Self>) {
        self.knows_pull(&jump.path, jump.pull.number, cx);
        self.jumps.set(jump);
        self.look_for_news(cx);
    }

    pub fn has_jump(&self, path: &str) -> bool {
        self.jumps.is_for(path)
    }

    /// The sidebar of the repository takes it, once.
    pub fn take_jump(&mut self, path: &str) -> Option<Jump<Host, PullRequest>> {
        self.jumps.take(path)
    }
}
