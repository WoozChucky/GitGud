//! What the mouse carries from one view into another: a branch out of the
//! sidebar or the graph. Both use this one type, because GPUI gives something
//! only to what asks for exactly its type.
//!
//! What can be dragged has `.on_drag(dragged, DraggedRef::ghost)` and
//! [`steady`](crate::ui::steady) in it. Where it can be dropped shows that with
//! [`DraggedRef::fits`], and has `.on_drop::<DraggedRef>(…)` with
//! [`DraggedRef::drop_on`]. Escape ends it everywhere.

use gpui::{
    div, prelude::*, px, App, Context, CursorStyle, Entity, EntityId, Global, Pixels, Point, SharedString,
    WeakEntity, Window,
};
use gud_ui_core::menus::{after_drop, End};

use super::{actions, RepoState};
use crate::theme::tokens;
use crate::ui::text;

/// One end of dragging: what is taken, or what it is dropped on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grip {
    Branch(String),
    /// With its remote, as `origin/main`.
    RemoteBranch(String),
    /// Where no branch is. Nothing can be done with it alone.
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

/// A branch on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraggedRef {
    repo: EntityId,
    grip: Grip,
}

/// The one that shows, as long as it does.
struct Current(WeakEntity<Ghost>);

impl Global for Current {}

impl DraggedRef {
    pub fn new(repo: &Entity<RepoState>, grip: Grip) -> Self {
        Self { repo: repo.entity_id(), grip }
    }

    /// What is dragged now.
    pub fn current(cx: &App) -> Option<&Self> {
        let ghost = cx.try_global::<Current>().filter(|_| cx.has_active_drag())?.0.upgrade()?;
        Some(&ghost.read(cx).dragged)
    }

    pub fn grip(&self) -> &Grip {
        &self.grip
    }

    /// Whether there is something to do with the two. `oid` is the commit that
    /// `onto` is or points to.
    pub fn fits(&self, repo: &Entity<RepoState>, onto: &Grip, oid: &str, cx: &App) -> bool {
        // The keyboard can bring another repository to the front meanwhile.
        repo.entity_id() == self.repo
            && after_drop(&repo.read(cx).facts(), self.grip.end(), onto.end(), oid).is_some()
    }

    /// Offers what can be done with the two, where the mouse is.
    pub fn drop_on(
        &self,
        repo: &Entity<RepoState>,
        onto: &Grip,
        oid: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        if repo.entity_id() != self.repo {
            return;
        }
        let entries = after_drop(&repo.read(cx).facts(), self.grip.end(), onto.end(), oid);
        let Some(entries) = entries else { return };
        let (repo, at) = (repo.clone(), window.mouse_position());
        // Once the view it was dropped in is done with it.
        window.defer(cx, move |window, cx| actions::open_menu(&repo, entries, at, window, cx));
    }

    /// What follows the mouse, for `on_drag`.
    pub fn ghost(&self, grabbed: Point<Pixels>, window: &mut Window, cx: &mut App) -> Entity<Ghost> {
        let ghost = cx.new(|_| Ghost { dragged: self.clone(), grabbed });
        cx.set_global(Current(ghost.downgrade()));
        window.defer(cx, |window, cx| {
            cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
        });
        ghost
    }
}

/// A label as in the graph, beside the mouse, so that what is below that can be
/// seen.
pub struct Ghost {
    dragged: DraggedRef,
    /// Where in the element the mouse took it; GPUI puts the ghost there.
    grabbed: Point<Pixels>,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let (border, background, name) = match &self.dragged.grip {
            Grip::RemoteBranch(name) => (tokens.fg_faint, tokens.bg_raised, name.as_str()),
            Grip::Branch(name) => (tokens.blue, tokens.ref_chip, name.as_str()),
            Grip::Commit => (tokens.border, tokens.ref_chip, ""),
        };
        let label = text(cx)
            .flex()
            .items_center()
            .max_w(px(280.))
            .h(px(20.))
            .px(px(7.))
            .bg(background)
            .border_1()
            .border_color(border)
            .rounded(tokens.radius_xs)
            .shadow(tokens.shadow_menu.boxes())
            .text_size(tokens.text_md)
            .child(div().min_w_0().truncate().child(SharedString::from(name.to_owned())));
        div().pl(self.grabbed.x + px(10.)).pt(self.grabbed.y + px(8.)).child(label)
    }
}
