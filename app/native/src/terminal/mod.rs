//! The shells of a repository, below the graph. It is made when the panel is
//! opened for the first time and stays while the tab is open; the splitter above
//! it (`gg.terminal.height`) is part of it.
//!
//! `gud-screen` runs the shell and knows what is on its screen. Here it is drawn
//! and told what the user does:
//!
//! - `screen_view`: when a shell starts and ends, keys, text, mouse, clipboard
//! - `paint`: what there is to draw, `element` draws it, `glyphs` is the font and
//!   `place` where things are
//! - `keys`: from GPUI's keys to those of `gud-screen`
//! - `question`: asks before several lines are pasted or a link is opened
//! - `texts`: what the web interface has no text for

mod element;
mod glyphs;
mod keys;
mod paint;
mod place;
mod question;
mod screen_view;
#[cfg(test)]
mod tests;
mod texts;

use gpui::{
    canvas, div, prelude::*, px, App, Context, CursorStyle, DispatchPhase, Entity, KeyBinding, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NoAction, Orientation, Pixels, Role,
    StyleRefinement, Subscription, Window,
};
use gpui_base::TestSupportExt as _;
use gud_ui_core::Save;
use serde_json::json;

use crate::app::{AppModel, RepoState};
use crate::memory;
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{is_ringed, tooltip, with_focus, Icon, IconButton, IconName};
use screen_view::{ScreenView, CONTEXT};

const HEIGHT: &str = "gg.terminal.height";
const INITIAL: f32 = 260.;
const SMALLEST: f32 = 120.;
/// What is always left of the window for everything else.
const REST: f32 = 260.;

/// Before the first window: the keys of this folder.
pub fn init(cx: &mut App) {
    // The kit binds these for the whole window, and bindings come before the
    // terminal hears of a key. A shell needs all of them.
    let mine = ["tab", "shift-tab", "ctrl-c", "shift-f10"];
    cx.bind_keys(mine.map(|key| KeyBinding::new(key, NoAction {}, Some(CONTEXT))));
}

struct Drag {
    from: Pixels,
    /// What was seen then, and what was remembered: more, in a window too low for
    /// it.
    start: f32,
    before: f32,
}

pub struct TerminalView {
    repo: Entity<RepoState>,
    screen: Entity<ScreenView>,
    is_visible: bool,
    height: f32,
    drag: Option<Drag>,
    _changes: Subscription,
}

/// The smallest wins in a window that is too low for both.
fn limited(height: f32, window: &Window) -> f32 {
    let most = f32::from(window.viewport_size().height) - REST;
    height.min(most).max(SMALLEST).round()
}

impl TerminalView {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let remembered = memory::get(HEIGHT, cx).and_then(|height| height.as_f64());
        let height = remembered.map(|height| height as f32).filter(|height| *height > 0.);
        let folder = repo.read(cx).path().to_owned();
        let mut this = Self {
            repo: repo.clone(),
            screen: cx.new(|cx| ScreenView::new(folder, window, cx)),
            is_visible: false,
            height: height.unwrap_or(INITIAL),
            drag: None,
            _changes: cx.observe_in(&model, window, |this, _, window, cx| this.update(window, cx)),
        };
        this.update(window, cx);
        this
    }

    /// What can be read in it, a line for each row, while it is in front.
    pub fn text(&self, cx: &App) -> Option<String> {
        self.is_visible.then(|| self.screen.read(cx).text())
    }

    fn update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = AppModel::get(cx).read(cx);
        let is_visible = model.is_terminal_open() && model.active() == Some(&self.repo);
        // The name of the tab may have changed.
        cx.notify();
        if std::mem::replace(&mut self.is_visible, is_visible) == is_visible {
            return;
        }
        if is_visible {
            // It may have been changed in another tab.
            let remembered = memory::get(HEIGHT, cx).and_then(|height| height.as_f64());
            self.height = remembered.map_or(self.height, |height| height as f32);
        }
        self.screen.update(cx, |screen, cx| match is_visible {
            true => screen.show(window, cx),
            false => screen.hide(cx),
        });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.screen.update(cx, |screen, _| screen.end());
        AppModel::get(cx).update(cx, |model, cx| model.show_terminal(false, cx));
    }

    // ---- the height ----

    fn save_height(&mut self, cx: &mut Context<Self>) {
        memory::set(Save { key: HEIGHT.into(), value: json!(self.height as i64) }, cx);
        cx.notify();
    }

    /// One that would not be seen in a window as low as this one is not kept.
    fn choose_height(&mut self, height: f32, window: &Window, cx: &mut Context<Self>) {
        let height = limited(height, window);
        if height != limited(self.height, window) {
            self.height = height;
            self.save_height(cx);
        }
    }

    fn drag_to(&mut self, to: Pixels, window: &Window, cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else { return };
        let seen = limited(drag.start + f32::from(drag.from - to), window);
        // Back where it began, nothing has changed.
        let height = if seen == drag.start { drag.before } else { seen };
        if height != self.height {
            self.height = height;
            cx.notify();
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some_and(|drag| drag.before != self.height) {
            self.save_height(cx);
        }
        cx.notify();
    }

    /// The mouse is followed everywhere until the button is let go.
    fn follow(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let paint = move |_, (), window: &mut Window, _: &mut App| {
            window.set_window_cursor_style(CursorStyle::ResizeRow);
            let moved = this.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = moved.update(cx, |this, cx| match event.pressed_button {
                    Some(MouseButton::Left) => this.drag_to(event.position.y, window, cx),
                    // It was let go outside of the window.
                    _ => this.end_drag(cx),
                });
                cx.stop_propagation();
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    let _ = this.update(cx, |this, cx| {
                        this.drag_to(event.position.y, window, cx);
                        this.end_drag(cx);
                    });
                }
            });
        };
        canvas(|_, _, _| (), paint).absolute().size_0()
    }

    /// Lies over the border between the panel and what is above it.
    fn strip(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = tokens(cx).accent_line;
        let label = texts::own(cx).resize;
        let is_held = self.drag.is_some();
        let highest = (f32::from(window.viewport_size().height) - REST).max(SMALLEST);
        let strip = div()
            .id("terminal-resize")
            .test_support()
            .role(Role::Splitter)
            .aria_label(label)
            .aria_orientation(Orientation::Horizontal)
            .aria_numeric_value(limited(self.height, window).into())
            .aria_min_numeric_value(SMALLEST.into())
            .aria_max_numeric_value(highest.into())
            .absolute()
            .top(px(-3.))
            .left_0()
            .right_0()
            .h(px(6.))
            .occlude()
            .cursor_row_resize()
            .hover(|style| style.bg(accent))
            .when(!is_held, |this| this.tooltip(tooltip(label)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    // What is typed next is still for the shell. Tab leads here.
                    window.prevent_default();
                    let (start, before) = (limited(this.height, window), this.height);
                    this.drag = Some(Drag { from: event.position.y, start, before });
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.choose_height(INITIAL, window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let up = match event.keystroke.key.as_str() {
                    "up" => 8.,
                    "down" => -8.,
                    _ => return,
                };
                let step = if event.keystroke.modifiers.shift { up * 4. } else { up };
                this.choose_height(limited(this.height, window) + step, window, cx);
                cx.stop_propagation();
            }))
            .when(is_held, |this| this.child(self.follow(cx)));
        with_focus("terminal-resize", move |focus, window, cx| {
            let lit = is_held || is_ringed(&focus, window, cx);
            strip.track_focus(&focus.tab_stop(true)).when(lit, |this| this.bg(accent))
        })
    }
}

impl gpui::Focusable for TerminalView {
    fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.screen.focus_handle(cx)
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let name = AppModel::get(cx).read(cx).tabs().label(self.repo.read(cx).path());
        let hide = |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            AppModel::get(cx).update(cx, |model, cx| model.show_terminal(false, cx));
        };
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pt(px(2.))
            .pr(px(8.))
            .pb(px(2.))
            .pl(px(12.))
            .bg(tokens.bg_alt)
            .border_b_1()
            .border_color(tokens.border)
            .text_size(tokens.text_md)
            .child(Icon::new(IconName::Terminal).size(px(14.)).colour(tokens.fg_dim))
            .child(div().flex_none().child(cx.t("terminal.label")))
            .child(div().flex_1().min_w_0().truncate().text_color(tokens.fg_dim).child(name))
            .child(
                IconButton::new("terminal-hide", IconName::Down, cx.t("terminal.hideTitle")).on_click(hide),
            )
            .child(
                IconButton::new("terminal-close", IconName::Cross, cx.t("terminal.closeTitle"))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );
        div()
            .id("terminal-panel")
            .test_support()
            .role(Role::Region)
            .aria_label(cx.t("terminal.label"))
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .w_full()
            // The window may have become smaller since.
            .h(px(limited(self.height, window)))
            .bg(tokens.bg)
            .border_t_1()
            .border_color(tokens.border)
            .child(head)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.screen.clone().cached(StyleRefinement::default().size_full())),
            )
            .child(self.strip(window, cx))
    }
}
