//! Draws the terminal: one element for all of it, because a frame has up to
//! 18,000 characters.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    fill, outline, point, px, relative, rgb, size, App, BorderStyle, Bounds, ContentMask, CursorStyle,
    Element, ElementId, ElementInputHandler, Entity, Focusable as _, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, LayoutId, Pixels, Style, Window,
};
use gud_screen::{Link, Snapshot, Width};

use super::glyphs::{Glyphs, Metrics};
use super::paint::{Character, Drawing, View};
use super::place::Place;
use super::screen_view::ScreenView;
use crate::theme::tokens;

/// What is drawn, shared between the view and its element.
#[derive(Default)]
pub(super) struct Picture {
    pub snapshot: Snapshot,
    pub glyphs: Glyphs,
    pub drawing: Drawing,
}

/// How the cursor is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Caret {
    /// What is typed goes here.
    Solid,
    /// The other half of its blinking.
    Hidden,
    /// Only its outline: what is typed goes somewhere else.
    Hollow,
}

/// What the view knows beside the picture.
#[derive(Clone)]
pub(super) struct Looks {
    pub caret: Caret,
    /// What an input method has not finished yet.
    pub composing: String,
    /// The strength of the thumb while the scrollbar is visible.
    pub bar: Option<f32>,
    pub pointer: CursorStyle,
    /// The link under the mouse.
    pub link: Option<Link>,
}

pub(super) struct Grid {
    pub view: Entity<ScreenView>,
    pub picture: Rc<RefCell<Picture>>,
}

pub(super) struct Ready {
    place: Place,
    baseline: Pixels,
    hitbox: Hitbox,
}

impl Element for Grid {
    type RequestLayoutState = ();
    type PrepaintState = Ready;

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
        let style = Style { size: size(relative(1.).into(), relative(1.).into()), ..Style::default() };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Ready {
        let Metrics { cell, baseline } = Metrics::of(window);
        let place = Place { bounds: window.pixel_snap_bounds(bounds), cell };
        self.view.update(cx, |view, cx| view.set_place(place, cx));
        Ready { place, baseline, hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal) }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        Ready { place, baseline, hitbox }: &mut Ready,
        window: &mut Window,
        cx: &mut App,
    ) {
        let looks = self.view.read(cx).looks(window);
        let selection = tokens(cx).accent_selection;
        if let Ok(mut picture) = self.picture.try_borrow_mut() {
            let picture = &mut *picture;
            let (place, baseline) = (*place, *baseline);
            picture.drawing.draw(&View {
                picture: &picture.snapshot,
                place,
                baseline,
                looks: &looks,
                selection,
            });
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_layer(|window| paint_text(picture, &place, baseline, window));
                window.paint_layer(|window| paint_above(picture, &looks, &place, baseline, window));
            });
        }
        window.set_cursor_style(looks.pointer, hitbox);
        let focus = self.view.focus_handle(cx);
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.view.clone()), cx);
        ScreenView::listen(&self.view, hitbox, window);
    }
}

/// GPUI draws areas below characters within a layer.
fn paint_text(picture: &mut Picture, place: &Place, baseline: Pixels, window: &mut Window) {
    let Picture { snapshot, glyphs, drawing } = picture;
    for area in drawing.areas.iter().chain(&drawing.lines) {
        window.paint_quad(fill(area.bounds, area.colour));
    }
    for character in &drawing.characters {
        let Character { row, column, colour } = *character;
        let Some(cell) = snapshot.rows.get(row).and_then(|row| row.cells.get(column)) else { continue };
        let room = place.cell.width * if cell.width == Width::Two { 2. } else { 1. };
        let from = place.corner(row, column) + point(px(0.), baseline);
        if matches!(cell.character, '\u{2580}'..='\u{259f}') {
            // Another font may have them higher than a line is here.
            let bounds = place.area(row, column..column + 1);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                glyphs.paint(cell, from, room, colour, window);
            });
        } else {
            glyphs.paint(cell, from, room, colour, window);
        }
    }
}

/// What lies on the text.
fn paint_above(picture: &Picture, looks: &Looks, place: &Place, baseline: Pixels, window: &mut Window) {
    let drawing = &picture.drawing;
    if let Some(cursor) = drawing.cursor {
        window.paint_quad(fill(cursor.bounds, cursor.colour));
    }
    if let Some(cursor) = drawing.outline {
        window.paint_quad(outline(cursor.bounds, cursor.colour, BorderStyle::Solid));
    }
    if !looks.composing.is_empty() {
        let at = picture.snapshot.cursor.map_or((0, 0), |cursor| (cursor.row, cursor.column));
        let corner = place.corner(at.0, at.1);
        let width = Glyphs::width(&looks.composing, window);
        // Black and white are those of xterm.js.
        window.paint_quad(fill(Bounds::new(corner, size(width, place.cell.height)), gpui::black()));
        let line = corner + point(px(0.), baseline);
        Glyphs::paint_text(&looks.composing, line, rgb(0xffffff).into(), window);
    }
    if let Some(thumb) = drawing.thumb {
        window.paint_quad(fill(thumb.bounds, thumb.colour));
    }
}
