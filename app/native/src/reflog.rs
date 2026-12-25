//! Where HEAD and the branches have been, to find commits again.

use gpui::{App, Entity, Window};

use crate::app::RepoState;

/// Whether the menu entry for it can be used.
pub const IS_THERE: bool = false;

pub fn open(_: &Entity<RepoState>, _: &mut Window, _: &mut App) {}
