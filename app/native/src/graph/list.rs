//! Draws the list, and tells the view what the mouse does to it.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    accesskit, div, fill, outline, point, prelude::*, px, relative, size, A11ySubtreeBuilder, AnyElement,
    App, AvailableSpace, BorderStyle, Bounds, ContentMask, CursorStyle, DispatchPhase, Element, ElementId,
    Entity, FocusHandle, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, PathStyle,
    Pixels, Point, RenderImage, ScrollEvent, ShapedLine, StrokeOptions, Style, TextAlign,
    TransformationMatrix, Window,
};
use gud_graph::geometry::ROW_HEIGHT;
use gud_graph::model::RefKind;
use gud_graph::paint::{Dot, GraphPaint, Step, LINE_WIDTH};

use super::drag::{Drag, Label};
use super::frame::{Frame, Part, Under, CHIP_HEIGHT};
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
        let is_on_label = self.frame.hover.is_some_and(|under| match under.part {
            Part::Chip(chip) => {
                let chip = self.frame.chips(under.row).get(chip);
                chip.is_some_and(|chip| chip.kind.is_some_and(|kind| kind != RefKind::Tag))
            }
            _ => false,
        });
        let cursor = match () {
            () if self.frame.dragged.is_some() => CursorStyle::ClosedHand,
            () if is_on_bar => CursorStyle::Arrow,
            () if is_on_label => CursorStyle::OpenHand,
            () => CursorStyle::PointingHand,
        };
        window.set_cursor_style(cursor, hitbox);

        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            // Wherever the mouse is: something may be held.
            if phase == DispatchPhase::Capture {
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
            if phase == DispatchPhase::Capture {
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
        if let Some(drag) = &mut self.drag {
            if event.pressed_button != Some(MouseButton::Left) {
                self.end_drag(cx);
            } else if drag.move_to(event.position) {
                cx.notify();
            }
        }
        self.point(at, cx);
    }

    fn end_drag(&mut self, cx: &mut gpui::Context<Self>) -> Option<Drag> {
        let drag = self.drag.take()?;
        cx.notify();
        Some(drag)
    }

    /// The label under a press can be taken somewhere else from now on.
    fn may_drag(&mut self, under: Under, at: Point<Pixels>, cx: &mut gpui::Context<Self>) {
        let Under { row: Row::Commit(row), part: Part::Chip(chip) } = under else { return };
        let label = self.frame.chips(under.row).get(chip).zip(self.shown.model.oid(row));
        let Some(label) = label.and_then(|(chip, oid)| Label::of(chip, oid)) else { return };
        let view = cx.weak_entity();
        let escape = cx.intercept_keystrokes(move |event, _, cx| {
            if event.keystroke.key != "escape" {
                return;
            }
            let ended = view.update(cx, |view, cx| {
                view.pressed = None;
                view.end_drag(cx)
            });
            // Before it went anywhere Escape is for somebody else.
            if ended.is_ok_and(|drag| drag.is_some_and(|drag| drag.at().is_some())) {
                cx.stop_propagation();
            }
        });
        self.drag = Some(Drag::new(label, at, Some(escape)));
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
        let is_left = event.button == MouseButton::Left;
        if is_left && self.frame.is_on_scrollbar(event.position) {
            let y = f64::from(event.position.y - self.frame.bounds.top());
            let (top, height) = self.frame.extent.grip(self.scroll.top());
            // Beside the grip it comes to the mouse.
            let held = if (top..top + height).contains(&y) { y - top } else { height / 2. };
            self.grip = Some(held);
            self.drag_grip(event.position, held, cx);
            return;
        }
        let under = self.frame.under(event.position, self.shown.model.len());
        self.pressed = under.map(|under| (event.button, under));
        if let Some(under) = under.filter(|_| is_left) {
            self.may_drag(under, event.position, cx);
        }
    }

    fn mouse_goes_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if event.button == MouseButton::Left {
            self.grip = None;
            if let Some((drag, _)) = self.end_drag(cx).and_then(|drag| drag.at().map(|at| (drag, at))) {
                self.pressed = None;
                self.drop_label(&drag.label, event.position, window, cx);
                return;
            }
        }
        let Some((_, pressed)) = self.pressed.take_if(|(button, _)| *button == event.button) else { return };
        let under = self.frame.under(event.position, self.shown.model.len());
        let Some(under) = under.filter(|under| under.row == pressed.row) else { return };
        let label = match under.part {
            Part::Chip(chip) if under == pressed => self.frame.chips(under.row).get(chip).cloned(),
            _ => None,
        };
        let label = label.and_then(|chip| Some((chip.kind?, chip)));
        match (event.button, label) {
            (MouseButton::Left, label) => {
                self.select(under.row, cx);
                if let Some((kind, chip)) = label.filter(|(_, chip)| !chip.is_current) {
                    if event.click_count == 2 {
                        self.check_out(kind, &chip.name, window, cx);
                    }
                }
            }
            (MouseButton::Right, Some((kind, chip))) => {
                self.label_menu(under.row, (kind, &chip.name), event.position, window, cx);
            }
            (MouseButton::Right, None) if under.row != Row::Changes => {
                self.select(under.row, cx);
                self.commit_menu(under.row, event.position, window, cx);
            }
            _ => {}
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
                let picture =
                    frame.pictures.iter().find(|(author, _)| dot.picture && *author == dot.author_id);
                paint_dot(dot, picture.map(|(_, picture)| picture), band.origin, &tokens, window);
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
        if let Some(label) = &frame.dragged {
            // Paler, by some of what is behind it.
            let is_it = |chip: &&Chip| chip.kind == Some(label.kind) && chip.name == label.name;
            for (row, _) in &frame.rows {
                for chip in frame.chips(*row).iter().filter(is_it) {
                    let pale = fill(frame.chip_bounds(*row, chip), tokens.bg.opacity(0.55));
                    window.paint_quad(pale.corner_radii(tokens.radius_xs));
                }
            }
        }
        if let Some(row) = frame.drop_row {
            window.paint_quad(outline(frame.row_bounds(row), tokens.accent, BorderStyle::Solid));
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

fn paint_dot(
    dot: &Dot,
    picture: Option<&Arc<RenderImage>>,
    origin: Point<Pixels>,
    tokens: &Tokens,
    window: &mut Window,
) {
    let centre = origin + point(px(dot.center.x), px(dot.center.y));
    let colour = tokens.lane(dot.color.into());
    if let Some(picture) = picture {
        let (radius, side) = (px(dot.radius), px(dot.radius * 2.));
        let bounds = Bounds::new(centre - point(radius, radius), size(side, side));
        let painted = window.paint_image(bounds, bounds, radius.into(), picture.clone(), 0, false);
        if let Err(error) = painted {
            log::warn!("a picture could not be drawn: {error:#}");
        }
    } else {
        paint_path(circle(PathBuilder::fill(), centre, dot.radius), colour, window);
    }
    if let Some(ring) = dot.ring {
        paint_path(circle(stroke(ring.width), centre, ring.radius), colour, window);
    }
}

/// How much lower a text goes than GPUI puts it, so that it stands where a
/// browser has it: that rounds what is above and below the baseline before it
/// centres them, and a half pixel then goes down.
fn lower_by(height: f32, ascent: f32, descent: f32, scale: f32) -> f32 {
    let (above, below) = ((ascent * scale).round(), (descent * scale).round());
    let baseline = ((height * scale - above - below) / 2. + above + 0.5).floor();
    baseline / scale - ((height - ascent - descent) / 2. + ascent)
}

fn paint_text(text: &ShapedLine, at: Point<Pixels>, height: Pixels, window: &mut Window, cx: &mut App) {
    let lower = lower_by(height.into(), text.ascent.into(), text.descent.into(), window.scale_factor());
    let at = at + point(px(0.), px(lower));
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

/// The label at the mouse. It is not in a row, whose colour it would have.
pub fn dragged(label: &Label, cx: &App) -> impl IntoElement {
    let tokens = tokens(cx);
    let (border, background) = match label.kind {
        RefKind::Remote => (tokens.fg_faint, tokens.bg_raised),
        RefKind::Branch | RefKind::Tag => (tokens.blue, tokens.ref_chip),
    };
    div()
        .h(CHIP_HEIGHT)
        .flex()
        .items_center()
        .px(px(7.))
        .bg(background)
        .border_1()
        .border_color(border)
        .rounded(tokens.radius_xs)
        .shadow(tokens.shadow_menu.boxes())
        .whitespace_nowrap()
        .text_size(tokens.text_md)
        .text_color(tokens.fg)
        .child(label.name.clone())
}

fn paint_chip(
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

#[cfg(test)]
mod tests {
    use super::lower_by;

    /// Segoe UI, as measured in the web interface: size, scale, and the pixel
    /// of the baseline in a row of 28.
    #[test]
    fn text_stands_on_the_pixel_of_the_browser() {
        for (size, scale, baseline) in [(13., 1., 20.), (13., 1.25, 25.), (13., 1.5, 29.), (12., 1., 19.)] {
            let (ascent, descent) = (1.079 * size, 0.251 * size);
            let own = (28. - ascent - descent) / 2. + ascent;
            let is = (own + lower_by(28., ascent, descent, scale)) * scale;
            assert!((is - baseline).abs() < 0.01, "{size} at {scale}: {is}");
        }
    }
}
