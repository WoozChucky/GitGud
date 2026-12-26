//! What is in the window whatever it shows: the content, and above it what
//! floats.

use gpui::{
    div, prelude::*, AnyView, App, Context, Entity, FocusHandle, Focusable, Global, Subscription, Window,
};
use gpui_base::Root;

use crate::overlay::{self, Overlay};
use crate::soon::{self, After};
use crate::theme::tokens;

/// The content of the window has this name for key bindings, but not while a
/// menu or a dialog is open: a shortcut bound to it does nothing then,
/// whatever has the focus.
pub const WORKSPACE: &str = "Workspace";

/// Around everything that is drawn.
const CONTEXT: &str = "Frame";

/// See [`come_home_to`].
#[derive(Default)]
struct Home {
    focus: Option<FocusHandle>,
    is_once: bool,
}

impl Global for Home {}

/// Where the keyboard goes when what had it is gone, such as what a dialog was
/// opened from: into the page that is shown by now. Without one, or when that is
/// gone too, the outermost element of the content gets it.
pub fn come_home_to(focus: Option<FocusHandle>, cx: &mut App) {
    cx.set_global(Home { focus, is_once: false });
}

/// The same for the next time only.
pub fn come_home_once(focus: Option<FocusHandle>, cx: &mut App) {
    cx.set_global(Home { focus, is_once: true });
}

/// `gone` had it.
fn home(gone: Option<&FocusHandle>, cx: &mut App) -> Option<FocusHandle> {
    let home = cx.default_global::<Home>();
    let focus = if home.is_once { home.focus.take() } else { home.focus.clone() };
    focus.filter(|focus| gone != Some(focus))
}

pub struct Frame {
    content: AnyView,
    overlay: Entity<Overlay>,
    /// Of the outermost element of the content.
    focus: FocusHandle,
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
        soon::init(window, cx);
        let frame = cx.new(|cx| {
            // What had the focus is no longer there, or can no longer have it.
            // The keyboard must not fall behind a dialog then.
            let lost = cx.on_focus_lost(window, |this: &mut Self, window, cx| {
                let next = overlay::focus(cx).or_else(|| home(None, cx));
                next.unwrap_or_else(|| this.focus.clone()).focus(window, cx);
            });
            Self { content: content.into(), overlay, focus, _lost: lost }
        });
        Root::new(frame, window, cx)
    }
}

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::pace::begin(cx);
        let covered = self.overlay.read(cx).is_open();
        if !covered {
            // GPUI only tells of a focus that was drawn before. Something can
            // also get it that is not there any more or not in front, such as
            // what had it before a dialog, and then no key would do anything.
            // Whoever gets the focus has the whole window drawn, so this sees it.
            let (focus, focused) = (self.focus.clone(), window.focused(cx));
            window.defer(cx, move |window, cx| {
                // One that got it since this picture is in the next.
                let is_same = window.focused(cx) == focused;
                // Only what is drawn has the contexts around it.
                let is_there = window.context_stack().iter().any(|context| context.contains(CONTEXT));
                if is_same && !is_there && !overlay::is_open(cx) {
                    home(focused.as_ref(), cx).unwrap_or(focus).focus(window, cx);
                }
            });
        }
        // GPUI starts every frame white, so this has to reach every edge.
        crate::ui::text(cx)
            .key_context(CONTEXT)
            .capture_key_up(|event, _, cx| {
                // A letter does nothing when it goes up, and has the name it writes.
                if event.keystroke.key.chars().count() > 1 {
                    soon::draw(After::Click, cx);
                }
            })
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
