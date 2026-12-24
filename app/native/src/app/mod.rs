//! What the interface knows: the profile, the open repositories, and which of
//! them is shown. Views read these entities and observe them; what they decide
//! is `gud-ui-core`'s.
//!
//! No entity is updated from inside its own update. What has to happen after
//! something changed belongs into an observer or `cx.defer`.

use std::path::{Path, PathBuf};

use gpui::{prelude::*, App, Context, Entity, EventEmitter};
use gud_app::Event;

use crate::bridge::{Bridge, Epoch, Ticket};

/// The whole program. It sends on what the core says; whoever it is for
/// subscribes.
pub struct AppModel {
    bridge: Bridge,
    profile: Epoch,
    workspaces: Vec<Entity<Workspace>>,
    active: Option<usize>,
}

impl EventEmitter<Event> for AppModel {}

impl AppModel {
    pub fn new(bridge: Bridge, cx: &mut App) -> Entity<Self> {
        let model = cx.new(|_| Self {
            bridge: bridge.clone(),
            profile: Epoch::default(),
            workspaces: Vec::new(),
            active: None,
        });
        bridge.deliver(&model, |_, events, cx| events.into_iter().for_each(|event| cx.emit(event)), cx);
        model
    }

    pub fn bridge(&self) -> &Bridge {
        &self.bridge
    }

    /// Holds until another profile is chosen.
    pub fn ticket(&self) -> Ticket {
        self.profile.ticket()
    }

    pub fn workspaces(&self) -> &[Entity<Workspace>] {
        &self.workspaces
    }

    pub fn active(&self) -> Option<&Entity<Workspace>> {
        self.workspaces.get(self.active?)
    }

    /// Shows a repository, in the tab it already has or in a new one.
    pub fn open(&mut self, path: &Path, cx: &mut Context<Self>) -> Entity<Workspace> {
        cx.notify();
        let mut tabs = self.workspaces.iter().enumerate();
        let known = tabs.find(|(_, tab)| tab.read(cx).repo.read(cx).path == path);
        if let Some((at, tab)) = known {
            self.active = Some(at);
            return tab.clone();
        }
        let repo = cx.new(|_| RepoState { path: path.to_owned(), opening: Epoch::default() });
        let tab = cx.new(|_| Workspace { repo });
        self.active = Some(self.workspaces.len());
        self.workspaces.push(tab.clone());
        tab
    }

    /// Closes a tab. The next one is shown, or the one before the last.
    pub fn close(&mut self, at: usize, cx: &mut Context<Self>) {
        if at >= self.workspaces.len() {
            return;
        }
        let closed = self.workspaces.remove(at);
        // Something may still hold it; nothing for it counts any more.
        closed.read(cx).repo.read(cx).opening.end();
        let last = self.workspaces.len().checked_sub(1);
        self.active = self.active.map(|active| if active > at { active - 1 } else { active });
        self.active = self.active.and_then(|active| Some(active.min(last?)));
        cx.notify();
    }

    /// Another profile was chosen. It has repositories of its own.
    pub fn switched_profile(&mut self, cx: &mut Context<Self>) {
        self.profile.end();
        while let Some(last) = self.workspaces.len().checked_sub(1) {
            self.close(last, cx);
        }
        cx.notify();
    }
}

/// A tab: a repository and how it is shown.
pub struct Workspace {
    pub repo: Entity<RepoState>,
}

/// What is known about a repository.
pub struct RepoState {
    pub path: PathBuf,
    opening: Epoch,
}

impl RepoState {
    /// Holds as long as this tab is open, together with
    /// [`AppModel::ticket`] for what also depends on the profile.
    pub fn ticket(&self) -> Ticket {
        self.opening.ticket()
    }
}
