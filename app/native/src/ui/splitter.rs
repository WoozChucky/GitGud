use gpui::{
    canvas, div, prelude::*, px, App, CursorStyle, DispatchPhase, ElementId, Entity, EventEmitter,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Orientation, Pixels, Role,
    SharedString, Window,
};
use gpui_base::TestSupportExt as _;

use super::press::{focus_of, is_ringed, tooltip, Shown};
use crate::theme::tokens;

/// Which side of the splitter the pane is on that it makes wider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    /// Above, and its size is a share of the height in percent.
    Top,
}

/// The size of a pane, which somebody remembers.
pub struct PaneSize {
    size: f32,
    initial: f32,
    min: f32,
    max: f32,
    side: Side,
    /// What the pane really takes. A small window can make it smaller than it
    /// should be.
    measured: f32,
    /// What is divided, for a share.
    whole: f32,
    drag: Option<Drag>,
}

struct Drag {
    from: Pixels,
    start: f32,
    before: f32,
}

/// The user has decided on a size. While they still drag there is none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneSizeEvent(pub f32);

impl EventEmitter<PaneSizeEvent> for PaneSize {}

impl PaneSize {
    pub fn new(side: Side, remembered: Option<f32>, initial: f32, min: f32, max: f32) -> Self {
        let mut pane = Self { size: 0., initial, min, max, side, measured: 0., whole: 0., drag: None };
        // Zero was never a size, on the web page neither.
        pane.size = pane.fit(remembered.filter(|size| *size != 0.).unwrap_or(initial));
        pane
    }

    fn fit(&self, size: f32) -> f32 {
        let size = if size.is_nan() { self.initial } else { size };
        (size.clamp(self.min, self.max) * 10.).round() / 10.
    }

    /// In pixels, or in percent for [`Side::Top`].
    pub fn size(&self) -> f32 {
        self.size
    }

    pub fn is_dragged(&self) -> bool {
        self.drag.is_some()
    }

    fn set(&mut self, size: f32, cx: &mut Context<Self>) -> bool {
        let size = self.fit(size);
        let changed = size != self.size;
        if changed {
            self.size = size;
            cx.notify();
        }
        changed
    }

    /// By the keyboard or a double click.
    fn choose(&mut self, size: f32, cx: &mut Context<Self>) {
        if self.set(size, cx) {
            cx.emit(PaneSizeEvent(self.size));
        }
    }

    fn start(&mut self, from: Pixels, cx: &mut Context<Self>) {
        let unit = self.unit();
        let start = if self.measured > 0. { self.measured } else { self.size * unit };
        self.drag = Some(Drag { from, start, before: self.size });
        cx.notify();
    }

    /// Pixels for one of what the size counts.
    fn unit(&self) -> f32 {
        if self.side == Side::Top && self.whole > 0. {
            self.whole / 100.
        } else {
            1.
        }
    }

    fn drag_to(&mut self, to: Pixels, cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else { return };
        let moved = f32::from(to - drag.from) * if self.side == Side::Right { -1. } else { 1. };
        self.set((drag.start + moved) / self.unit(), cx);
    }

    fn end(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        if drag.before != self.size {
            cx.emit(PaneSizeEvent(self.size));
        }
        cx.notify();
    }

    /// Goes into the pane, which has to be `relative`, and sees how much room
    /// it gets. Without it a drag starts from the size it should have.
    pub fn measure(pane: &Entity<Self>) -> impl IntoElement {
        let pane = pane.clone();
        let look = move |bounds: gpui::Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            pane.update(cx, |pane, _| {
                let stacked = pane.side == Side::Top;
                pane.measured = if stacked { bounds.size.height } else { bounds.size.width }.into();
            });
        };
        canvas(look, |_, (), _, _| ()).absolute().inset_0()
    }

    /// Goes into what two panes above each other divide.
    pub fn measure_whole(pane: &Entity<Self>) -> impl IntoElement {
        let pane = pane.clone();
        let look = move |bounds: gpui::Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            pane.update(cx, |pane, _| pane.whole = bounds.size.height.into());
        };
        canvas(look, |_, (), _, _| ()).absolute().inset_0()
    }
}

/// The line between two panes, with a grip wider than the line.
#[derive(IntoElement)]
pub struct Splitter {
    id: ElementId,
    label: SharedString,
    pane: Entity<PaneSize>,
    shown: Shown,
}

impl Splitter {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, pane: &Entity<PaneSize>) -> Self {
        Self { id: id.into(), label: label.into(), pane: pane.clone(), shown: Shown::Real }
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }
}

/// The mouse is followed everywhere until the button is let go.
fn follow(pane: Entity<PaneSize>, stacked: bool) -> impl IntoElement {
    let along = move |at: gpui::Point<Pixels>| if stacked { at.y } else { at.x };
    let paint = move |_, (), window: &mut Window, _: &mut App| {
        let cursor = if stacked { CursorStyle::ResizeRow } else { CursorStyle::ResizeColumn };
        window.set_window_cursor_style(cursor);
        let moved = pane.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            moved.update(cx, |pane, cx| match event.pressed_button {
                Some(MouseButton::Left) => pane.drag_to(along(event.position), cx),
                // It was let go outside of the window.
                _ => pane.end(cx),
            });
            cx.stop_propagation();
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                pane.update(cx, |pane, cx| {
                    pane.drag_to(along(event.position), cx);
                    pane.end(cx);
                });
            }
        });
    };
    canvas(|_, _, _| (), paint).absolute().size_0()
}

impl RenderOnce for Splitter {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let focus = focus_of(&self.id, window, cx);
        let (side, size, min, max, dragged) = {
            let pane = self.pane.read(cx);
            (pane.side, pane.size, pane.min, pane.max, pane.is_dragged())
        };
        let stacked = side == Side::Top;
        let lit = dragged || self.shown != Shown::Real || is_ringed(&focus, window, cx);
        let line = div().absolute().bg(tokens.border);
        let line = if stacked {
            line.left_0().right_0().bottom_0().h(px(1.))
        } else {
            line.top_0().bottom_0().left(px(2.)).w(px(1.))
        };
        let (started, reset, stepped) = (self.pane.clone(), self.pane.clone(), self.pane.clone());
        let group = SharedString::from("splitter");
        div()
            .id(self.id)
            .test_support()
            .role(Role::Splitter)
            .aria_label(self.label.clone())
            .aria_orientation(if stacked { Orientation::Horizontal } else { Orientation::Vertical })
            .aria_numeric_value(size.round().into())
            .aria_min_numeric_value(min.into())
            .aria_max_numeric_value(max.into())
            .track_focus(&focus.tab_stop(true))
            .group(group.clone())
            .relative()
            .flex_none()
            .map(|this| match stacked {
                true => this.w_full().h(px(5.)).cursor_row_resize(),
                false => this.h_full().w(px(5.)).cursor_col_resize(),
            })
            .when(!dragged, |this| this.tooltip(tooltip(self.label)))
            .when(lit, |this| this.bg(tokens.accent_line))
            .when(!lit, |this| {
                this.hover(|style| style.bg(tokens.accent_line))
                    .child(line.group_hover(group, |style| style.bg(gpui::transparent_black())))
            })
            .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                let from = if stacked { event.position.y } else { event.position.x };
                started.update(cx, |pane, cx| pane.start(from, cx));
            })
            .on_click(move |event, _, cx| {
                if event.click_count() == 2 {
                    reset.update(cx, |pane, cx| pane.choose(pane.initial, cx));
                }
            })
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                let direction = match (key, side) {
                    ("up", Side::Top) | ("left", Side::Left) | ("right", Side::Right) => -1.,
                    ("down", Side::Top) | ("right", Side::Left) | ("left", Side::Right) => 1.,
                    _ => return,
                };
                let step = if stacked { 2. } else { 8. };
                let step = if event.keystroke.modifiers.shift { step * 4. } else { step };
                stepped.update(cx, |pane, cx| pane.choose(pane.size + direction * step, cx));
                cx.stop_propagation();
            })
            .when(dragged, |this| this.child(follow(self.pane, stacked)))
    }
}
