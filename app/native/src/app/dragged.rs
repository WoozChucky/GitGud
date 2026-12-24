//! What the mouse carries from one view into another: a branch out of the
//! sidebar or the graph, or a commit out of the graph. All views use this one
//! type, because GPUI gives something only to what asks for exactly its type.
//!
//! What can be dragged has `.on_drag(dragged, DraggedRef::ghost)`. Where it can
//! be dropped are `.can_drop(…)` and `.drag_over::<DraggedRef>(…)` with
//! [`DraggedRef::fits`], and `.on_drop::<DraggedRef>(…)` with
//! [`DraggedRef::drop_on`].

use gpui::{div, prelude::*, px, App, Context, Entity, EntityId, Pixels, Point, SharedString, Window};
use gud_ui_core::menus::{after_drop, End, Entry, Facts};

use super::{actions, RepoState};
use crate::theme::tokens;
use crate::ui::{text, Icon, IconName};

/// One end of dragging: what is taken, or what it is dropped on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grip {
    Branch(String),
    /// With its remote, as `origin/main`.
    RemoteBranch(String),
    /// Where no branch is.
    Commit,
}

impl Grip {
    fn end(&self) -> End<'_> {
        match self {
            Self::Branch(name) => End::Branch(name),
            Self::RemoteBranch(name) => End::RemoteBranch(name),
            Self::Commit => End::Commit,
        }
    }
}

/// A branch or a commit on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraggedRef {
    repo: EntityId,
    grip: Grip,
    oid: String,
}

/// The menu after `from` was dropped on `onto`. A commit has nothing it could
/// do to a branch, so it is as if the branch had been dropped on the commit.
fn menu(facts: &Facts, from: (&Grip, &str), onto: (&Grip, &str)) -> Option<Vec<Entry>> {
    let (from, onto) = if *from.0 == Grip::Commit { (onto, from) } else { (from, onto) };
    after_drop(facts, from.0.end(), onto.0.end(), onto.1)
}

impl DraggedRef {
    /// `oid` is the commit it is or points to.
    pub fn new(repo: &Entity<RepoState>, grip: Grip, oid: impl Into<String>) -> Self {
        Self { repo: repo.entity_id(), grip, oid: oid.into() }
    }

    pub fn grip(&self) -> &Grip {
        &self.grip
    }

    /// The commit it is or points to.
    pub fn oid(&self) -> &str {
        &self.oid
    }

    fn menu(&self, repo: &Entity<RepoState>, onto: &Grip, oid: &str, cx: &App) -> Option<Vec<Entry>> {
        // The keyboard can bring another repository to the front meanwhile.
        if repo.entity_id() != self.repo {
            return None;
        }
        menu(&repo.read(cx).facts(), (&self.grip, &self.oid), (onto, oid))
    }

    /// Whether there is something to do with the two.
    pub fn fits(&self, repo: &Entity<RepoState>, onto: &Grip, oid: &str, cx: &App) -> bool {
        self.menu(repo, onto, oid, cx).is_some()
    }

    /// Offers what can be done with the two, where the mouse is. `oid` is the
    /// commit it was dropped on.
    pub fn drop_on(
        &self,
        repo: &Entity<RepoState>,
        onto: &Grip,
        oid: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(entries) = self.menu(repo, onto, oid, cx) else { return };
        let (repo, at) = (repo.clone(), window.mouse_position());
        // Once the view it was dropped in is done with it.
        window.defer(cx, move |window, cx| actions::open_menu(&repo, entries, at, window, cx));
    }

    /// What follows the mouse, for `on_drag`.
    pub fn ghost(&self, grabbed: Point<Pixels>, _: &mut Window, cx: &mut App) -> Entity<Ghost> {
        let (icon, name) = match &self.grip {
            Grip::Branch(name) => (IconName::Branch, name.as_str()),
            Grip::RemoteBranch(name) => (IconName::Cloud, name.as_str()),
            Grip::Commit => (IconName::Commit, self.oid.get(..7).unwrap_or(&self.oid)),
        };
        let name = SharedString::from(name.to_owned());
        cx.new(|_| Ghost { icon, name, grabbed })
    }
}

/// Beside the mouse, so that what is below it can be seen.
pub struct Ghost {
    icon: IconName,
    name: SharedString,
    /// Where in the element the mouse took it; GPUI puts the ghost there.
    grabbed: Point<Pixels>,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let chip = text(cx)
            .flex()
            .items_center()
            .gap(px(4.))
            .max_w(px(260.))
            .h(px(20.))
            .px(px(7.))
            .bg(tokens.ref_chip)
            .border_1()
            .border_color(tokens.blue)
            .rounded(tokens.radius_sm)
            .shadow(tokens.shadow_menu.boxes())
            .text_size(tokens.text_sm)
            .child(Icon::new(self.icon).size(px(12.)))
            .child(div().min_w_0().truncate().child(self.name.clone()));
        div().pl(self.grabbed.x + px(10.)).pt(self.grabbed.y + px(8.)).child(chip)
    }
}

#[cfg(test)]
mod tests {
    use gud_ui_core::menus::Action;

    use super::*;

    fn entries(from: &Grip, onto: &Grip) -> Vec<Action> {
        let facts = Facts { current: Some("main"), ..Facts::default() };
        let entries = menu(&facts, (from, "f".repeat(40).as_str()), (onto, "0".repeat(40).as_str()));
        entries.into_iter().flatten().map(|entry| entry.action).collect()
    }

    #[test]
    fn a_commit_on_a_branch_is_the_same_as_the_branch_on_the_commit() {
        let main = Grip::Branch("main".into());
        assert_eq!(entries(&main, &Grip::Commit).first(), Some(&Action::Rebase("0".repeat(40))));
        assert_eq!(entries(&Grip::Commit, &main).first(), Some(&Action::Rebase("f".repeat(40))));
    }

    #[test]
    fn some_things_do_nothing_to_each_other() {
        let (main, side) = (Grip::Branch("main".into()), Grip::Branch("side".into()));
        assert!(entries(&main, &main).is_empty());
        assert!(entries(&side, &Grip::Commit).is_empty(), "only what is checked out can move there");
        assert!(entries(&Grip::Commit, &Grip::Commit).is_empty());
        assert!(entries(&side, &Grip::RemoteBranch("origin/x".into())).is_empty());
        assert!(!entries(&side, &main).is_empty());
    }
}
