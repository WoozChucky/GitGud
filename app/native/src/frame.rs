//! What is in the window whatever it shows: the content, and above it what
//! floats.

use gpui::{div, prelude::*, AnyView, Context, Entity, Focusable, Subscription, Window};
use gpui_base::Root;

use crate::overlay::{self, Overlay};
use crate::theme::tokens;

/// The content of the window has this name for key bindings, but not while a
/// menu or a dialog is open: a shortcut bound to it does nothing then,
/// whatever has the focus.
pub const WORKSPACE: &str = "Workspace";

pub struct Frame {
    content: AnyView,
    overlay: Entity<Overlay>,
    _lost: Subscription,
}

impl Frame {
    /// The focus of the content is for its outermost element. It has it
    /// whenever nothing else does and nothing is open above it, so that
    /// shortcuts always work. The kit's
    /// [`Root`] around everything moves the focus with Tab.
    pub fn root<V: Render + Focusable>(
        content: Entity<V>,
        window: &mut Window,
        cx: &mut Context<Root>,
    ) -> Root {
        let focus = content.focus_handle(cx);
        focus.focus(window, cx);
        let overlay = Overlay::new(cx);
        let frame = cx.new(|cx| {
            // What had the focus is no longer there, or can no longer have it.
            // The keyboard must not fall behind a dialog then.
            let lost = cx.on_focus_lost(window, move |_: &mut Self, window, cx| {
                overlay::focus(cx).unwrap_or_else(|| focus.clone()).focus(window, cx);
            });
            Self { content: content.into(), overlay, _lost: lost }
        });
        Root::new(frame, window, cx)
    }
}

impl Render for Frame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let covered = self.overlay.read(cx).is_open();
        // GPUI starts every frame white, so this has to reach every edge.
        crate::ui::text(cx)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(tokens(cx).bg)
            // Before the content, so that it hears of a press first.
            .child(crate::ui::watch_mouse())
            .child(
                div()
                    .when(!covered, |this| this.key_context(WORKSPACE))
                    .size_full()
                    .child(self.content.clone()),
            )
            .child(self.overlay.clone())
    }
}
