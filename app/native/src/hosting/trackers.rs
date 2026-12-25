//! The tickets of Jira and the cards of Trello, in the sidebar. They belong to
//! the profile and not to a repository.

use gpui::{prelude::*, App, Context, Entity, Window};
use gud_ui_core::hosting::Why;

use super::{not_yet, Panel};
use crate::app::RepoState;
use crate::ui::IconName;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tracker {
    Jira,
    Trello,
}

impl Tracker {
    pub fn icon(self) -> IconName {
        match self {
            Self::Jira => IconName::Jira,
            Self::Trello => IconName::Trello,
        }
    }
}

pub struct TrackerPanel {
    tracker: Tracker,
}

impl TrackerPanel {
    /// `repo` is where a branch for a ticket is made.
    pub fn new(tracker: Tracker, _: &Entity<RepoState>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { tracker }
    }
}

impl Panel for TrackerPanel {
    fn count(&self, _: &App) -> Option<usize> {
        None
    }

    fn ask(&mut self, _: Why, _: bool, _: &mut Context<Self>) {}
}

impl Render for TrackerPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        not_yet(self.tracker.icon())
    }
}
