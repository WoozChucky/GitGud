//! The names of the columns, and the edges between them that can be moved.

use gpui::{
    canvas, div, prelude::*, px, App, Bounds, ClickEvent, Context, CursorStyle, DispatchPhase, Entity,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Orientation,
    Pixels, Role, SharedString, Window,
};
use gpui_base::TestSupportExt as _;
use gud_graph::geometry::{Columns, BAND_MIN, MESSAGE_MIN, REF_MIN};
use gud_ui_core::Save;
use serde_json::{json, Value};

use super::{Frame, GraphView};
use crate::memory;
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{focus_of, is_ringed, spaced, tooltip};

/// Where the widths are remembered. They are the same for all repositories.
const WIDTHS: &str = "gg.graph.columns";

/// Its height with the line below it, as it comes out in a browser: that rounds
/// the parts of a letter above and below its line to whole pixels.
pub fn height(window: &Window) -> Pixels {
    let scale = window.scale_factor();
    let letters = (11. * scale * 1.079).round() + (11. * scale * 0.251).round();
    px(letters / scale + 12. + scale.floor().max(1.) / scale)
}

/// The column left of an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    Refs,
    Band,
}

impl Edge {
    fn of(self, columns: Columns) -> f64 {
        match self {
            Edge::Refs => columns.refs,
            Edge::Band => columns.band,
        }
    }

    /// The least and the most, so that the message keeps some room.
    fn limits(self, columns: Columns, available: f64) -> (f64, f64) {
        let (min, other) = match self {
            Edge::Refs => (REF_MIN, columns.band),
            Edge::Band => (BAND_MIN, columns.refs),
        };
        (min, (available - other - MESSAGE_MIN).max(min))
    }

    /// The columns once this edge was moved by so much.
    fn moved(self, columns: Columns, by: f64, available: f64) -> Columns {
        let (min, max) = self.limits(columns, available);
        let width = (self.of(columns) + by).clamp(min, max).round();
        match self {
            Edge::Refs => Columns { refs: width, ..columns },
            Edge::Band => Columns { band: width, ..columns },
        }
    }
}

struct Move {
    edge: Edge,
    from: Pixels,
    start: Columns,
    /// None until the mouse goes anywhere.
    now: Option<Columns>,
}

#[derive(Default)]
pub struct Header {
    /// The edge that is held.
    moving: Option<Move>,
}

impl Header {
    /// The widths the user has chosen.
    pub fn saved(&self, cx: &App) -> Option<Columns> {
        let now = self.moving.as_ref().and_then(|moving| moving.now);
        now.or_else(|| {
            let saved = memory::get(WIDTHS, cx)?;
            let width = |name| saved.get(name).and_then(Value::as_f64);
            Columns::saved(width("ref")?, width("band")?)
        })
    }
}

impl GraphView {
    /// None goes back to widths that depend on the history and the window.
    fn save_widths(&mut self, columns: Option<Columns>, cx: &mut Context<Self>) {
        let value = columns.map(|Columns { refs, band }| json!({ "ref": refs, "band": band }));
        memory::set(Save { key: WIDTHS.into(), value: value.unwrap_or_default() }, cx);
        cx.notify();
    }

    fn move_edge(&mut self, to: Pixels, cx: &mut Context<Self>) {
        let available = f64::from(self.frame.width());
        let Some(moving) = &mut self.header.moving else { return };
        let by = f64::from(to - moving.from);
        if by == 0. && moving.now.is_none() {
            return;
        }
        let now = moving.edge.moved(moving.start, by, available);
        if moving.now.replace(now) != Some(now) {
            cx.notify();
        }
    }

    fn let_edge_go(&mut self, cx: &mut Context<Self>) {
        let Some(moving) = self.header.moving.take() else { return };
        if moving.now.is_some() {
            self.save_widths(moving.now, cx);
        }
        cx.notify();
    }

    /// 10 pixels to take hold of an edge.
    fn edge(
        &self,
        edge: Edge,
        label: SharedString,
        frame: &Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (columns, available) = (frame.columns(), f64::from(frame.width()));
        let (id, at) = match edge {
            Edge::Refs => ("column-refs", columns.refs),
            Edge::Band => ("column-band", columns.refs + columns.band),
        };
        let (min, max) = edge.limits(columns, available);
        let focus = focus_of(&id.into(), window, cx);
        let is_held = self.header.moving.as_ref().is_some_and(|moving| moving.edge == edge);
        let is_lit = is_held || is_ringed(&focus, window, cx);
        let lit = tokens(cx).accent_line;
        div()
            .id(id)
            .test_support()
            .role(Role::Splitter)
            .aria_label(label.clone())
            .aria_orientation(Orientation::Vertical)
            .aria_numeric_value(edge.of(columns))
            .aria_min_numeric_value(min)
            .aria_max_numeric_value(max)
            .track_focus(&focus.tab_stop(true))
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(at as f32 - 5.))
            .w(px(10.))
            .cursor_col_resize()
            .hover(|style| style.bg(lit))
            .when(is_lit, |this| this.bg(lit))
            .when(!is_held, |this| this.tooltip(tooltip(label)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let from = event.position.x;
                    this.header.moving = Some(Move { edge, from, start: columns, now: None });
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.save_widths(None, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let direction = match event.keystroke.key.as_str() {
                    "left" => -1.,
                    "right" => 1.,
                    _ => return,
                };
                let held = event.keystroke.modifiers;
                if held.control || held.alt || held.platform {
                    return;
                }
                let step = if held.shift { 32. } else { 8. };
                this.save_widths(Some(edge.moved(columns, direction * step, available)), cx);
                cx.stop_propagation();
            }))
            .when(is_held, |this| this.child(follow(cx.entity())))
    }

    pub(super) fn header(
        &mut self,
        frame: &Frame,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let refs = self.edge(Edge::Refs, cx.t("tabs.commits.resizeBranchTitle"), frame, window, cx);
        let band = self.edge(Edge::Band, cx.t("tabs.commits.resizeGraphTitle"), frame, window, cx);
        let edges = [refs.into_any_element(), band.into_any_element()];
        let tokens = tokens(cx);
        let Columns { refs, band } = frame.columns();
        let cell = |label, cx: &Context<Self>| {
            div().h_full().flex().items_center().px(px(8.)).child(spaced(label, cx))
        };
        div()
            .id("columns")
            .relative()
            .flex()
            .w(width)
            .h(height(window))
            .bg(tokens.bg_alt)
            .border_b_1()
            .border_color(tokens.border)
            .text_color(tokens.fg_dim)
            .overflow_hidden()
            .child(cell(cx.t("tabs.commits.colBranchTag"), cx).flex_none().w(px(refs as f32)))
            .child(
                cell(cx.t("tabs.commits.colGraph"), cx)
                    .flex_none()
                    .w(px(band as f32))
                    .border_l_1()
                    .border_color(tokens.border),
            )
            .child(
                cell(cx.t("tabs.commits.colMessage"), cx)
                    .flex_1()
                    .min_w_0()
                    .border_l_1()
                    .border_color(tokens.border),
            )
            .children(edges)
    }
}

/// The mouse is followed everywhere until the button is let go.
fn follow(view: Entity<GraphView>) -> impl IntoElement {
    let paint = move |_: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        window.set_window_cursor_style(CursorStyle::ResizeColumn);
        let moved = view.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            moved.update(cx, |view, cx| match event.pressed_button {
                Some(MouseButton::Left) => view.move_edge(event.position.x, cx),
                // It was let go outside of the window.
                _ => view.let_edge_go(cx),
            });
            cx.stop_propagation();
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                view.update(cx, |view, cx| view.let_edge_go(cx));
            }
        });
    };
    canvas(|_, _, _| (), paint).absolute().size_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_keeps_some_room() {
        let columns = Columns { refs: 140., band: 100. };
        assert_eq!(Edge::Refs.moved(columns, 20.4, 600.), Columns { refs: 160., band: 100. });
        assert_eq!(Edge::Refs.moved(columns, -500., 600.).refs, REF_MIN);
        assert_eq!(Edge::Band.moved(columns, 500., 600.).band, 600. - 140. - MESSAGE_MIN);
        assert_eq!(Edge::Band.moved(columns, 0., 100.).band, BAND_MIN, "a very narrow window");
    }
}
