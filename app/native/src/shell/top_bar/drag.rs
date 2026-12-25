//! Taking a tab to another place with the mouse. Where it lands is decided in
//! `gud_ui_core::tabs`; here is where the mouse is, and what ends it.

use std::time::{Duration, Instant};

use gpui::{
    div, prelude::*, px, App, Context, CursorStyle, Entity, Pixels, Point, SharedString, Task, WeakEntity,
    Window,
};
use gpui_base::TestSupportExt as _;
use gud_ui_core::tabs::{gap_at, pull};

use super::TopBar;
use crate::app::AppModel;
use crate::theme::tokens;
use crate::ui::text;
use crate::window::has_mouse;

/// Pixels a second at the very edge of the strip.
const SPEED: f32 = 900.;
const LINE: f32 = 2.;
/// How often the strip moves there. Also when the mouse stands still.
const TICK: Duration = Duration::from_millis(16);

/// What the mouse carries.
pub(super) struct Dragged {
    pub path: String,
    pub label: SharedString,
}

/// The name of the tab beside the mouse, so that the line can be seen.
pub(super) struct Ghost {
    label: SharedString,
    /// Where in the tab the mouse took it; GPUI puts the ghost there.
    grabbed: Point<Pixels>,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let label = text(cx)
            .id("tab-ghost")
            .test_support()
            .max_w(px(230.))
            .px(px(10.))
            .py(px(5.))
            .bg(tokens.bg)
            .border_1()
            .border_color(tokens.accent)
            .rounded(tokens.radius_sm)
            .shadow(tokens.shadow_menu.boxes())
            .truncate()
            .child(self.label.clone());
        div().pl(self.grabbed.x + px(12.)).pt(self.grabbed.y + px(16.)).child(label)
    }
}

/// From picking a tab up until it is let go or given up.
pub(super) struct Drag {
    path: String,
    /// The tabs and the profile it began with. Without one of them it ends.
    open: Vec<String>,
    profile: Option<String>,
    /// GPUI lets go of it when the drag ends, whatever ended it.
    ghost: WeakEntity<Ghost>,
    /// The line, as it is drawn.
    line: Option<f32>,
    pulled: Instant,
    _pulling: Task<()>,
}

/// Where a tab lands if it is let go now.
struct Aim {
    /// The one that the mouse is at.
    gap: usize,
    /// How far from the left edge of the strip it comes to.
    line: f32,
}

fn profile(model: &AppModel) -> Option<&str> {
    model.profile().map(|profile| profile.id.as_str()).filter(|_| !model.is_switching())
}

impl Dragged {
    /// For `on_drag`.
    pub fn pick_up(
        &self,
        bar: &WeakEntity<TopBar>,
        grabbed: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Ghost> {
        let ghost = cx.new(|_| Ghost { label: self.label.clone(), grabbed });
        let _ = bar.update(cx, |bar, cx| bar.picked_up(&self.path, ghost.downgrade(), window, cx));
        window.defer(cx, |window, cx| {
            cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
        });
        ghost
    }
}

impl TopBar {
    fn picked_up(
        &mut self,
        path: &str,
        ghost: WeakEntity<Ghost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pulling = cx.spawn_in(window, async |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let goes_on = this.update_in(cx, |this, window, cx| this.tick(window, cx));
            if !goes_on.unwrap_or(false) {
                break;
            }
        });
        let model = self.model.read(cx);
        self.drag = Some(Drag {
            path: path.to_owned(),
            open: model.tabs().tabs().iter().map(|tab| tab.path.clone()).collect(),
            profile: profile(model).map(str::to_owned),
            ghost,
            line: None,
            pulled: cx.background_executor().now(),
            _pulling: pulling,
        });
        cx.notify();
    }

    /// The tab that is on its way now.
    fn dragged(&self, cx: &App) -> Option<&Drag> {
        self.drag.as_ref().filter(|drag| cx.has_active_drag() && drag.ghost.upgrade().is_some())
    }

    /// Without moving anything.
    pub(super) fn give_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragged(cx).is_some() {
            cx.stop_active_drag(window);
        }
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    /// Gives up when a tab was closed or the profile is another one: the places
    /// are not those that the user saw.
    pub(super) fn check_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let is_same = self.drag.as_ref().is_none_or(|drag| {
            drag.profile.as_deref() == profile(model)
                && drag.open.iter().all(|path| model.tabs().get(path).is_some())
        });
        if !is_same {
            self.give_up(window, cx);
        }
    }

    pub(super) fn drop_tab(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let aim = self.aim(path, window, cx);
        self.drag = None;
        cx.notify();
        if let Some(Aim { gap, .. }) = aim {
            self.model.update(cx, |model, cx| model.move_tab(path, gap, cx));
        }
    }

    /// The edges of what is seen of the strip, while the mouse is in the bar.
    fn seen(&self, window: &Window) -> Option<(f32, f32)> {
        let (strip, mouse) = (self.strip.bounds(), window.mouse_position());
        let is_in_window = mouse.x >= px(0.) && mouse.x < window.viewport_size().width;
        let is_over = is_in_window && mouse.y >= strip.top() && mouse.y < strip.bottom();
        is_over.then(|| (strip.left().into(), strip.right().into()))
    }

    /// None where nothing would change.
    fn aim(&self, path: &str, window: &Window, cx: &App) -> Option<Aim> {
        let seen = self.seen(window)?;
        let tabs = self.model.read(cx).tabs();
        if !tabs.tabs().iter().map(|tab| &tab.path).eq(&self.drawn) {
            return None; // they moved, and nobody knows yet where they are
        }
        let scrolled = self.strip.offset().x;
        let bounds = (0..self.drawn.len()).filter_map(|at| self.strip.bounds_for_item(at));
        let edges = bounds.map(|tab| ((tab.left() + scrolled).into(), (tab.right() + scrolled).into()));
        let edges: Vec<(f32, f32)> = edges.collect();
        let gap = gap_at(window.mouse_position().x.into(), seen, edges.iter().copied());
        let lands = tabs.landing(path, gap)?;
        let border = edges.get(lands).map(|tab| tab.0).or(edges.last().map(|tab| tab.1))?;
        // A border that is out of sight is shown by the edge that it is behind.
        let line = (border - LINE / 2.).min(seen.1 - LINE).max(seen.0) - seen.0;
        Some(Aim { gap, line })
    }

    /// The tabs on their way, and the line where they land.
    pub(super) fn drawn_drag(
        &mut self,
        window: &Window,
        cx: &App,
    ) -> (Vec<String>, Option<impl IntoElement>) {
        let Some(path) = self.dragged(cx).map(|drag| drag.path.clone()) else { return (Vec::new(), None) };
        let line = self.aim(&path, window, cx).map(|aim| aim.line);
        if let Some(drag) = &mut self.drag {
            drag.line = line;
        }
        let line = line.map(|left| {
            let line = div().id("drop-line").test_support().absolute().top_0().bottom_0();
            line.left(px(left)).w(px(LINE)).bg(tokens(cx).accent)
        });
        (self.model.read(cx).tabs().family(&path).into_iter().collect(), line)
    }

    /// Pulls the strip along at its edges. False when it is over.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((path, line)) = self.dragged(cx).map(|drag| (drag.path.clone(), drag.line)) else {
            self.give_up(window, cx);
            return false;
        };
        // Windows gave the mouse to somebody else, and does not tell GPUI.
        if !has_mouse(window) {
            self.give_up(window, cx);
            return false;
        }
        let now = cx.background_executor().now();
        let strength = self.seen(window).map_or(0., |seen| pull(window.mouse_position().x.into(), seen));
        if let Some(drag) = &mut self.drag {
            let past = now.duration_since(drag.pulled).min(TICK * 3).as_secs_f32();
            drag.pulled = now;
            let mut offset = self.strip.offset();
            let furthest = -self.strip.max_offset().x;
            offset.x = (offset.x - px(strength * SPEED * past)).clamp(furthest, px(0.));
            if offset != self.strip.offset() {
                self.strip.set_offset(offset);
                cx.notify();
            }
        }
        if self.aim(&path, window, cx).map(|aim| aim.line) != line {
            cx.notify();
        }
        true
    }
}
