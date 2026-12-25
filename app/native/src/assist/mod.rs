//! What the AI is asked for: explaining changes and wording a commit again.

use gpui::{App, Entity, Window};

use crate::app::RepoState;

/// Whether the buttons and menu entries for it can be used.
pub const IS_THERE: bool = false;

/// Shows what changed in `target`, `commit:<oid>` or `range:<from>..<to>`.
/// `subject` is what the user knows it by.
pub fn explain(_: &Entity<RepoState>, _target: String, _subject: String, _: &mut Window, _: &mut App) {}

/// Suggests another message for the last commit, to amend it with.
pub fn recompose(_: &Entity<RepoState>, _oid: String, _: &mut Window, _: &mut App) {}
