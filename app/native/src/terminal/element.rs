//! Draws the terminal: one element for all of it, because a frame has up to
//! 18,000 characters.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    fill, outline, point, px, relative, rgb, size, App, BorderStyle, Bounds, ContentMask, CursorStyle,
    Element, ElementId, ElementInputHandler, Entity, Focusable as _, GlobalElementId, Hitbox, HitboxBehavior,
    Hsla, InspectorElementId, LayoutId, Pixels, Rgba, Style, Window,
};
use gud_screen::{Cell, Cursor, Link, Rgb, Row, Shape, Snapshot, Underline, Width};

use super::glyphs::{Glyphs, Metrics};
use super::place::{Bar, Place};
use super::screen_view::ScreenView;
use crate::theme::tokens;

/// What is drawn, shared between the view and its element.
#[derive(Default)]
pub(super) struct Picture {
    pub snapshot: Snapshot,
    pub glyphs: Glyphs,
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
            let mut painter = Painter {
                place: *place,
                baseline: *baseline,
                picture: &picture.snapshot,
                glyphs: &mut picture.glyphs,
                looks: &looks,
                selection,
            };
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_layer(|window| painter.paint_text(window));
                window.paint_layer(|window| painter.paint_above(window));
            });
        }
        window.set_cursor_style(looks.pointer, hitbox);
        let focus = self.view.focus_handle(cx);
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.view.clone()), cx);
        ScreenView::listen(&self.view, hitbox, window);
    }
}

fn colour(rgb: Rgb) -> Hsla {
    let part = |value: u8| f32::from(value) / 255.;
    Rgba { r: part(rgb.r), g: part(rgb.g), b: part(rgb.b), a: 1. }.into()
}

/// Most cells have the colour of the one before.
struct Colours(Rgb, Hsla);

impl Colours {
    fn new() -> Self {
        let first = Rgb::new(0, 0, 0);
        Self(first, colour(first))
    }

    fn get(&mut self, rgb: Rgb) -> Hsla {
        if rgb != self.0 {
            *self = Self(rgb, colour(rgb));
        }
        self.1
    }
}

struct Painter<'a> {
    place: Place,
    baseline: Pixels,
    picture: &'a Snapshot,
    glyphs: &'a mut Glyphs,
    looks: &'a Looks,
    selection: Hsla,
}

/// Half as strong.
const DIM: f32 = 0.5;

impl Painter<'_> {
    /// Everything that is in cells. GPUI draws areas below lines, and lines below
    /// characters.
    fn paint_text(&mut self, window: &mut Window) {
        let picture = self.picture;
        if let Some(background) = picture.background {
            window.paint_quad(fill(self.place.bounds, colour(background)));
        }
        let block = self.block();
        let mut colours = Colours::new();
        for (at, row) in picture.rows.iter().enumerate() {
            self.paint_areas(at, row, window);
        }
        if let Some(cursor) = block {
            window.paint_quad(fill(self.cursor_bounds(cursor), colour(cursor.colour)));
        }
        for (at, row) in picture.rows.iter().enumerate() {
            self.paint_lines(at, row, &mut colours, window);
            let under = block.filter(|cursor| cursor.row == at).map(|cursor| cursor.column);
            self.paint_characters(at, row, under, &mut colours, window);
        }
    }

    /// The cursor, if it is a filled block, which has a character on it.
    fn block(&self) -> Option<Cursor> {
        let solid = self.looks.caret == Caret::Solid;
        self.picture.cursor.filter(|cursor| solid && cursor.shape == Shape::Block)
    }

    fn cursor_bounds(&self, cursor: Cursor) -> Bounds<Pixels> {
        let end = cursor.column + if cursor.wide { 2 } else { 1 };
        self.place.area(cursor.row, cursor.column..end)
    }

    /// Backgrounds and the selection, which covers them.
    fn paint_areas(&self, at: usize, row: &Row, window: &mut Window) {
        let selected = self.picture.selected.map_or(0..0, |selected| selected.columns(at));
        let mut start = 0;
        let mut current = None;
        for (column, cell) in row.cells.iter().enumerate() {
            let background = if selected.contains(&column) { None } else { cell.background };
            if background != current {
                self.paint_area(at, start..column, current, window);
                (start, current) = (column, background);
            }
        }
        self.paint_area(at, start..row.cells.len(), current, window);
        if !selected.is_empty() {
            window.paint_quad(fill(self.place.area(at, selected), self.selection));
        }
    }

    fn paint_area(
        &self,
        row: usize,
        columns: std::ops::Range<usize>,
        background: Option<Rgb>,
        window: &mut Window,
    ) {
        if let Some(background) = background {
            window.paint_quad(fill(self.place.area(row, columns), colour(background)));
        }
    }

    /// What is under and through the text.
    fn paint_lines(&self, at: usize, row: &Row, colours: &mut Colours, window: &mut Window) {
        /// A line that goes on as long as this stays the same.
        type Look = (Underline, bool, Rgb, bool);
        let pointed = self.looks.link.as_ref();
        let look = |cell: &Cell| -> Option<Look> {
            let attributes = cell.attributes;
            if attributes.underline == Underline::None && !attributes.struck {
                return None;
            }
            let own = cell.more.as_ref().and_then(|more| more.underline);
            let is_under_mouse = pointed.is_some_and(|pointed| {
                let link = cell.more.as_ref().and_then(|more| more.link.as_ref());
                link.is_some_and(|link| link.id() == pointed.id())
            });
            Some((
                if is_under_mouse { Underline::Single } else { attributes.underline },
                attributes.struck,
                own.unwrap_or(cell.foreground),
                attributes.dim && own.is_none(),
            ))
        };
        let mut start = 0;
        let mut current: Option<Look> = None;
        let mut paint = |columns: std::ops::Range<usize>, current: Option<Look>, window: &mut Window| {
            let Some((underline, struck, rgb, dim)) = current else { return };
            let colour = colours.get(rgb).opacity(if dim { DIM } else { 1. });
            self.paint_line(at, columns, underline, struck, colour, window);
        };
        for (column, cell) in row.cells.iter().enumerate() {
            let new = look(cell);
            if new != current {
                paint(start..column, current, window);
                (start, current) = (column, new);
            }
        }
        paint(start..row.cells.len(), current, window);
    }

    fn paint_line(
        &self,
        row: usize,
        columns: std::ops::Range<usize>,
        underline: Underline,
        struck: bool,
        colour: Hsla,
        window: &mut Window,
    ) {
        let area = self.place.area(row, columns.clone());
        let line =
            |down: Pixels| Bounds::new(point(area.left(), area.top() + down), size(area.size.width, px(1.)));
        let below = self.baseline + px(1.);
        // Where a piece begins and how long it is, in cells, and how far down.
        let mut pieces = |pieces: &[(f32, f32, f32)]| {
            for column in columns.clone() {
                for (from, length, down) in pieces {
                    let corner = self.place.corner(row, column)
                        + point(self.place.cell.width * *from, self.baseline + px(*down));
                    let piece = size(self.place.cell.width * *length, px(1.));
                    window.paint_quad(fill(Bounds::new(corner, piece), colour));
                }
            }
        };
        match underline {
            Underline::None => {}
            Underline::Single => window.paint_quad(fill(line(below), colour)),
            Underline::Double => {
                window.paint_quad(fill(line(self.baseline), colour));
                window.paint_quad(fill(line(self.baseline + px(2.)), colour));
            }
            // From pieces that repeat in every cell: GPUI's own wavy and dashed
            // lines do not show up at this size.
            Underline::Dotted => pieces(&[(0., 0.14, 1.), (0.5, 0.14, 1.)]),
            Underline::Dashed => pieces(&[(0., 0.7, 1.)]),
            Underline::Wavy => pieces(&[
                (0., 0.125, 1.),
                (0.125, 0.125, 0.),
                (0.25, 0.125, 1.),
                (0.375, 0.125, 2.),
                (0.5, 0.125, 1.),
                (0.625, 0.125, 0.),
                (0.75, 0.125, 1.),
                (0.875, 0.125, 2.),
            ]),
        }
        if struck {
            window.paint_quad(fill(line(self.baseline * 0.7), colour));
        }
    }

    fn paint_characters(
        &mut self,
        at: usize,
        row: &Row,
        under: Option<usize>,
        colours: &mut Colours,
        window: &mut Window,
    ) {
        let line = self.place.corner(at, 0) + point(px(0.), self.baseline);
        for (column, cell) in row.cells.iter().enumerate() {
            // A tab stays in its cell as such.
            let blank = cell.character == ' ' || cell.character.is_control();
            if blank && cell.more.is_none() || cell.attributes.hidden || cell.width == Width::Rest {
                continue;
            }
            let colour = if under == Some(column) {
                gpui::black()
            } else {
                let colour = colours.get(cell.foreground);
                if cell.attributes.dim {
                    colour.opacity(DIM)
                } else {
                    colour
                }
            };
            let room = self.place.cell.width * if cell.width == Width::Two { 2. } else { 1. };
            let from = line + point(self.place.cell.width * column as f32, px(0.));
            let glyphs = &mut *self.glyphs;
            if matches!(cell.character, '\u{2580}'..='\u{259f}') {
                // Another font may have them higher than a line is here.
                let bounds = self.place.area(at, column..column + 1);
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    glyphs.paint(cell, from, room, colour, window);
                });
            } else {
                glyphs.paint(cell, from, room, colour, window);
            }
        }
    }

    /// What lies on the text.
    fn paint_above(&self, window: &mut Window) {
        let picture = self.picture;
        if let Some(cursor) = picture.cursor {
            let bounds = self.cursor_bounds(cursor);
            let accent = colour(cursor.colour);
            match (self.looks.caret, cursor.shape) {
                (Caret::Hollow, _) => window.paint_quad(outline(bounds, accent, BorderStyle::Solid)),
                (Caret::Hidden, _) | (Caret::Solid, Shape::Block) => {}
                (Caret::Solid, Shape::Bar) => {
                    window.paint_quad(fill(
                        Bounds { size: size(px(1.), bounds.size.height), ..bounds },
                        accent,
                    ));
                }
                (Caret::Solid, Shape::Underline) => {
                    let corner = point(bounds.left(), bounds.bottom() - px(1.));
                    window.paint_quad(fill(Bounds::new(corner, size(bounds.size.width, px(1.))), accent));
                }
            }
        }
        if !self.looks.composing.is_empty() {
            let at = picture.cursor.map_or((0, 0), |cursor| (cursor.row, cursor.column));
            let corner = self.place.corner(at.0, at.1);
            let width = Glyphs::width(&self.looks.composing, window);
            // Black and white are those of xterm.js.
            let area = Bounds::new(corner, size(width, self.place.cell.height));
            window.paint_quad(fill(area, gpui::black()));
            let line = corner + point(px(0.), self.baseline);
            Glyphs::paint_text(&self.looks.composing, line, rgb(0xffffff).into(), window);
        }
        if let Some(strength) = self.looks.bar {
            if let Some(bar) = Bar::new(&self.place, picture.rows.len(), picture.history) {
                let text = picture.foreground.map_or(gpui::white(), colour);
                window.paint_quad(fill(bar.thumb(picture.offset), text.opacity(strength)));
            }
        }
    }
}
