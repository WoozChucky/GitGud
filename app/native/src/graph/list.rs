//! Draws the list, and tells the view what the mouse does to it.

use std::rc::Rc;

use gpui::{
    accesskit, fill, outline, point, px, relative, size, A11ySubtreeBuilder, AnyElement, App, AvailableSpace,
    BorderStyle, Bounds, ContentMask, CursorStyle, DispatchPhase, Element, ElementId, Entity, FocusHandle,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton, MouseDownEvent,
    MouseExitEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, PathStyle, Pixels, Point, ScrollEvent,
    ShapedLine, StrokeOptions, Style, TextAlign, TransformationMatrix, Window,
};
use gud_graph::geometry::ROW_HEIGHT;
use gud_graph::model::RefKind;
use gud_graph::paint::{Dot, GraphPaint, Step, LINE_WIDTH};

use super::frame::{Frame, CHIP_HEIGHT};
use super::rows::{Chip, Row};
use super::{GraphView, Shown};
use crate::theme::{tokens, Tokens};
use crate::ui::{is_ringed, IconName, SCROLLBAR};

/// The heading and the list. How wide the columns are is only known when there
/// is a size, so both are made then.
pub struct List {
    view: Entity<GraphView>,
}

impl List {
    pub fn new(view: Entity<GraphView>) -> Self {
        Self { view }
    }
}

fn filling(window: &mut Window, cx: &mut App) -> LayoutId {
    let size = size(relative(1.).into(), relative(1.).into());
    window.request_layout(Style { size, ..Style::default() }, [], cx)
}

impl Element for List {
    type RequestLayoutState = ();
    type PrepaintState = [AnyElement; 2];

    fn id(&self) -> Option<ElementId> {
        Some("graph".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (filling(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> [AnyElement; 2] {
        let (mut header, mut list, below) = self.view.update(cx, |view, cx| view.parts(bounds, window, cx));
        let room =
            |height| size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::Definite(height));
        header.prepaint_as_root(bounds.origin, room(below.y - bounds.top()), window, cx);
        list.prepaint_as_root(below, room((bounds.bottom() - below.y).max(px(0.))), window, cx);
        [header, list]
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        [header, list]: &mut [AnyElement; 2],
        window: &mut Window,
        cx: &mut App,
    ) {
        list.paint(window, cx);
        header.paint(window, cx);
    }
}

/// All rows, with the lanes.
pub struct Rows {
    view: Entity<GraphView>,
    frame: Rc<Frame>,
    focus: FocusHandle,
}

impl Rows {
    pub fn new(view: Entity<GraphView>, frame: Rc<Frame>, focus: FocusHandle) -> Self {
        Self { view, frame, focus }
    }
}

impl Element for Rows {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (filling(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(self.frame.bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let is_ringed = is_ringed(&self.focus, window);
        let mask = ContentMask { bounds: self.frame.bounds };
        window.with_content_mask(Some(mask), |window| paint(&self.frame, is_ringed, window, cx));
        self.listen(hitbox, window);
    }
}

impl Rows {
    fn listen(&self, hitbox: &Hitbox, window: &mut Window) {
        let is_on_bar = window.mouse_position().x >= self.frame.bounds.left() + self.frame.width();
        let cursor = if is_on_bar { CursorStyle::Arrow } else { CursorStyle::PointingHand };
        window.set_cursor_style(cursor, hitbox);

        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let at = over.is_hovered(window).then_some(event.position);
                view.update(cx, |view, cx| view.mouse_moves(event, at, cx));
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                view.update(cx, |view, cx| view.point(None, cx));
            }
        });
        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.is_hovered(window) {
                view.update(cx, |view, cx| view.mouse_goes_down(event, window, cx));
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                view.update(cx, |view, cx| view.mouse_goes_up(event, window, cx));
            }
        });
        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.should_handle_scroll(window) {
                view.update(cx, |view, cx| view.wheel(event, cx));
                cx.stop_propagation();
            }
        });
    }
}

impl GraphView {
    /// `at` is where the mouse is, if nothing else is above the list there.
    fn mouse_moves(
        &mut self,
        event: &MouseMoveEvent,
        at: Option<Point<Pixels>>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(held) = self.grip {
            if event.pressed_button == Some(MouseButton::Left) {
                self.drag_grip(event.position, held, cx);
            } else {
                self.grip = None; // it was let go outside of the window
            }
            return;
        }
        self.point(at, cx);
    }

    fn drag_grip(&mut self, at: Point<Pixels>, held: f64, cx: &mut gpui::Context<Self>) {
        let extent = self.frame.extent;
        let y = f64::from(at.y - self.frame.bounds.top()) - held;
        self.scroll.jump(extent.at_grip(y), extent);
        cx.notify();
    }

    fn mouse_goes_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.focus.focus(window, cx);
        window.prevent_default();
        if event.button != MouseButton::Left {
            return;
        }
        if self.frame.is_on_scrollbar(event.position) {
            let y = f64::from(event.position.y - self.frame.bounds.top());
            let (top, height) = self.frame.extent.grip(self.scroll.top());
            // Beside the grip it comes to the mouse.
            let held = if (top..top + height).contains(&y) { y - top } else { height / 2. };
            self.grip = Some(held);
            self.drag_grip(event.position, held, cx);
            return;
        }
        self.pressed = self.frame.under(event.position, self.shown.model.len()).map(|under| under.row);
    }

    fn mouse_goes_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut gpui::Context<Self>) {
        if event.button != MouseButton::Left {
            return;
        }
        self.grip = None;
        let Some(pressed) = self.pressed.take() else { return };
        let under = self.frame.under(event.position, self.shown.model.len());
        if under.is_some_and(|under| under.row == pressed) {
            self.select(pressed, cx);
        }
    }
}

// ---- drawing ----

/// Inside of a layer GPUI draws by kind, not in the order it is told. So
/// whatever lies on something else has a layer of its own.
fn paint(frame: &Frame, is_ringed: bool, window: &mut Window, cx: &mut App) {
    let tokens = tokens(cx);
    window.paint_layer(|window| {
        for row in
            [frame.hover.map(|under| under.row).filter(|row| frame.selected != Some(*row)), frame.selected]
                .into_iter()
                .flatten()
        {
            let is_selected = frame.selected == Some(row);
            let wash = if is_selected { tokens.wash_selected } else { tokens.wash_row };
            window.paint_quad(fill(frame.row_bounds(row), wash));
        }
    });

    let band = frame.band_bounds();
    window.with_content_mask(Some(ContentMask { bounds: band }), |window| {
        window.paint_layer(|window| paint_lines(&frame.band, band.origin, &tokens, window));
        window.paint_layer(|window| {
            for dot in &frame.band.dots {
                paint_dot(dot, band.origin, &tokens, window);
            }
        });
    });

    window.paint_layer(|window| {
        let unfolded = frame.unfolded.as_ref().map(|(row, _)| *row);
        for (row, text) in &frame.rows {
            let bounds = frame.row_bounds(*row);
            if unfolded != Some(*row) {
                paint_chips(frame, *row, &text.chips, &tokens, window, cx);
                if let Some((left, more)) = &text.more {
                    paint_text(more, bounds.origin + point(*left, px(0.)), bounds.size.height, window, cx);
                }
            }
            let left = px((frame.columns().refs + frame.columns().band) as f32 + 8.);
            paint_text(&text.subject, bounds.origin + point(left, px(0.)), bounds.size.height, window, cx);
            if let Some((left, meta)) = &text.meta {
                paint_text(meta, bounds.origin + point(*left, px(0.)), bounds.size.height, window, cx);
            }
        }
        if let Some(loading) = &frame.loading {
            let below = f64::from(frame.commits.end) + if frame.has_changes { 1. } else { 0. };
            let y = px((below * ROW_HEIGHT - frame.top) as f32);
            let origin = frame.bounds.origin + point(px(14.), y);
            paint_text(loading, origin, px(ROW_HEIGHT as f32), window, cx);
        }
    });
    if let Some((row, chips)) = &frame.unfolded {
        window.paint_layer(|window| paint_chips(frame, *row, chips, &tokens, window, cx));
    }

    window.paint_layer(|window| {
        if frame.extent.is_scrolled() {
            let (top, height) = frame.extent.grip(frame.top);
            let left = frame.bounds.right() - SCROLLBAR + px(2.5);
            let origin = point(left, frame.bounds.top() + px(top as f32));
            let grip = Bounds::new(origin, size(px(6.), px(height as f32)));
            window.paint_quad(fill(grip, tokens.bg_raised).corner_radii(px(3.)));
        }
        if is_ringed {
            window.paint_quad(outline(frame.bounds, tokens.accent_line, BorderStyle::Solid));
        }
    });
}

fn stroke(width: f32) -> PathBuilder {
    // With the corners of the browser's lines.
    let options =
        StrokeOptions { line_width: width, line_join: gpui::LineJoin::Round, ..StrokeOptions::default() };
    PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options))
}

fn paint_path(path: PathBuilder, colour: Hsla, window: &mut Window) {
    match path.build() {
        Ok(path) => window.paint_path(path, colour),
        Err(error) => log::warn!("a line of the graph could not be drawn: {error}"),
    }
}

fn paint_lines(paint: &GraphPaint, origin: Point<Pixels>, tokens: &Tokens, window: &mut Window) {
    let at = |p: gud_graph::paint::Point| origin + point(px(p.x), px(p.y));
    for line in &paint.strokes {
        let mut path = stroke(LINE_WIDTH);
        for step in paint.steps.get(line.steps.clone()).unwrap_or_default() {
            match *step {
                Step::Move(to) => path.move_to(at(to)),
                Step::Line(to) => path.line_to(at(to)),
                Step::Curve(a, b, to) => path.cubic_bezier_to(at(to), at(a), at(b)),
            }
        }
        paint_path(path, tokens.lane(line.color.into()), window);
    }
}

fn circle(mut path: PathBuilder, centre: Point<Pixels>, radius: f32) -> PathBuilder {
    let (radii, side) = (point(px(radius), px(radius)), point(px(radius), px(0.)));
    path.move_to(centre + side);
    path.arc_to(radii, px(0.), false, true, centre - side);
    path.arc_to(radii, px(0.), false, true, centre + side);
    path.close();
    path
}

fn paint_dot(dot: &Dot, origin: Point<Pixels>, tokens: &Tokens, window: &mut Window) {
    let centre = origin + point(px(dot.center.x), px(dot.center.y));
    let colour = tokens.lane(dot.color.into());
    if !dot.picture {
        paint_path(circle(PathBuilder::fill(), centre, dot.radius), colour, window);
    }
    if let Some(ring) = dot.ring {
        paint_path(circle(stroke(ring.width), centre, ring.radius), colour, window);
    }
}

fn paint_text(text: &ShapedLine, at: Point<Pixels>, height: Pixels, window: &mut Window, cx: &mut App) {
    if let Err(error) = text.paint(at, height, TextAlign::Left, None, window, cx) {
        log::warn!("a row of the graph could not be written: {error}");
    }
}

fn paint_chips(frame: &Frame, row: Row, chips: &[Chip], tokens: &Tokens, window: &mut Window, cx: &mut App) {
    let found = frame.rows.iter().find(|(other, _)| *other == row);
    let lane = tokens.lane(found.map_or(0, |(_, text)| text.lane as usize));
    for chip in chips {
        paint_chip(chip, frame.chip_bounds(row, chip), lane, tokens, window, cx);
    }
}

pub fn paint_chip(
    chip: &Chip,
    bounds: Bounds<Pixels>,
    lane: Hsla,
    tokens: &Tokens,
    window: &mut Window,
    cx: &mut App,
) {
    let (border, background) = match chip.kind {
        Some(RefKind::Branch) if chip.is_current => (lane, tokens.ref_chip_active),
        Some(RefKind::Branch) => (lane, tokens.ref_chip),
        Some(RefKind::Remote) => (tokens.fg_faint, tokens.bg_raised),
        Some(RefKind::Tag) => (tokens.amber, tokens.bg_alt),
        None => (tokens.border, tokens.ref_chip_active),
    };
    let quad = fill(bounds, background).corner_radii(tokens.radius_xs);
    window.paint_quad(quad.border_widths(px(1.)).border_color(border));
    let inside = point(bounds.left() - chip.left, bounds.top());
    if chip.is_current {
        let side = px(11.);
        let origin = point(bounds.left() + px(8.), bounds.top() + (CHIP_HEIGHT - side) / 2.);
        let (icon, still) = (Bounds::new(origin, size(side, side)), TransformationMatrix::unit());
        let path = IconName::Check.path();
        if let Err(error) = window.paint_svg(icon, path, None, still, tokens.accent, cx) {
            log::warn!("the mark of the current branch could not be drawn: {error:#}");
        }
    }
    paint_text(&chip.text, inside + point(chip.text_left(), px(0.)), bounds.size.height, window, cx);
}

// ---- for screen readers ----

/// The rows, which are no elements, as the options of a list.
pub(super) fn options(frame: Rc<Frame>, shown: Shown) -> impl FnOnce(&mut A11ySubtreeBuilder) + 'static {
    move |builder| {
        let total = (shown.model.len() + shown.offset()) as usize;
        let mut rows: Vec<Row> = frame.rows.iter().map(|(row, _)| *row).collect();
        // The selected one can be told even when it is not visible.
        rows.extend(frame.selected.filter(|row| !rows.contains(row)));
        for row in rows {
            let id = builder.synthetic_node_id(shown.oid(row).map(|oid| oid.to_string()));
            let mut node = accesskit::Node::new(accesskit::Role::ListBoxOption);
            node.set_label(frame.name(row, &shown.model));
            node.set_selected(frame.selected == Some(row));
            node.set_position_in_set(shown.index(row) as usize + 1);
            node.set_size_of_set(total);
            builder.push_child(id, node);
            if frame.selected == Some(row) {
                builder.parent_node().set_active_descendant(id);
            }
        }
    }
}
