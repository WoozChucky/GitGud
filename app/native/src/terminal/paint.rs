//! What there is to draw, as plain areas and characters: worked out without a
//! window, so that tests can read it.

use std::ops::Range;

use gpui::{point, px, size, Bounds, Hsla, Pixels, Rgba};
use gud_screen::{Cell, Cursor, Rgb, Row, Shape, Snapshot, Underline, Width};

use super::element::{Caret, Looks};
use super::place::{Bar, Place};

/// Half as strong.
const DIM: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Area {
    pub bounds: Bounds<Pixels>,
    pub colour: Hsla,
}

/// The character of a cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Character {
    pub row: usize,
    pub column: usize,
    pub colour: Hsla,
}

/// Each part covers those before it. It is used again for the next picture.
#[derive(Default)]
pub(super) struct Drawing {
    /// Backgrounds, the selection, and the cursor when text stands on it.
    pub areas: Vec<Area>,
    /// Under and through the text.
    pub lines: Vec<Area>,
    pub characters: Vec<Character>,
    /// A thin cursor on the text.
    pub cursor: Option<Area>,
    /// The cursor of a terminal without the focus.
    pub outline: Option<Area>,
    /// Below what an input method composes.
    pub composed: Option<Area>,
    pub thumb: Option<Area>,
}

pub(super) fn colour(rgb: Rgb) -> Hsla {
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

/// Where the picture is and how it looks now.
pub(super) struct View<'a> {
    pub picture: &'a Snapshot,
    pub place: Place,
    pub baseline: Pixels,
    pub looks: &'a Looks,
    /// How wide what an input method composes is, if there is something.
    pub composed: Option<Pixels>,
    pub selection: Hsla,
}

impl Drawing {
    pub(super) fn draw(&mut self, view: &View) {
        self.areas.clear();
        self.lines.clear();
        self.characters.clear();
        let View { picture, place, looks, .. } = view;
        if let Some(background) = picture.background {
            self.areas.push(Area { bounds: place.bounds, colour: colour(background) });
        }
        for (at, row) in picture.rows.iter().enumerate() {
            self.add_areas(view, at, row);
        }
        let on_text = self.add_cursor(view);
        let mut colours = Colours::new();
        for (at, row) in picture.rows.iter().enumerate() {
            self.add_lines(view, at, row, &mut colours);
            let under = on_text.filter(|cursor| cursor.row == at).map(|cursor| cursor.column);
            self.add_characters(at, row, under, &mut colours);
        }
        self.composed = view.composed.map(|width| {
            let at = picture.cursor.map_or((0, 0), |cursor| (cursor.row, cursor.column));
            // Black, and white for the text, are those of xterm.js.
            let bounds = Bounds::new(place.corner(at.0, at.1), size(width, place.cell.height));
            Area { bounds, colour: gpui::black() }
        });
        let bar = Bar::new(place, picture.rows.len(), picture.history);
        self.thumb = looks.bar.zip(bar).map(|(strength, bar)| Area {
            bounds: bar.thumb(picture.offset),
            colour: picture.foreground.map_or(gpui::white(), colour).opacity(strength),
        });
    }

    /// Backgrounds and the selection, which replaces them.
    fn add_areas(&mut self, view: &View, at: usize, row: &Row) {
        let selected = view.picture.selected.map_or(0..0, |selected| selected.columns(at));
        let mut add = |columns: Range<usize>, background: Option<Rgb>| {
            if let Some(background) = background {
                self.areas.push(Area { bounds: view.place.area(at, columns), colour: colour(background) });
            }
        };
        let mut start = 0;
        let mut current = None;
        for (column, cell) in row.cells.iter().enumerate() {
            let background = if selected.contains(&column) { None } else { cell.background };
            if background != current {
                add(start..column, current);
                (start, current) = (column, background);
            }
        }
        add(start..row.cells.len(), current);
        if !selected.is_empty() {
            self.areas.push(Area { bounds: view.place.area(at, selected), colour: view.selection });
        }
    }

    /// Gives back the cursor if a character stands on it.
    fn add_cursor(&mut self, view: &View) -> Option<Cursor> {
        (self.cursor, self.outline) = (None, None);
        let cursor = view.picture.cursor?;
        let end = cursor.column + if cursor.wide { 2 } else { 1 };
        let cell = view.place.area(cursor.row, cursor.column..end);
        let area = |bounds| Area { bounds, colour: colour(cursor.colour) };
        match (view.looks.caret, cursor.shape) {
            (Caret::Hidden, _) => {}
            (Caret::Hollow, _) => self.outline = Some(area(cell)),
            (Caret::Solid, Shape::Block) => {
                self.areas.push(area(cell));
                return Some(cursor);
            }
            (Caret::Solid, Shape::Bar) => {
                self.cursor = Some(area(Bounds { size: size(px(1.), cell.size.height), ..cell }));
            }
            (Caret::Solid, Shape::Underline) => {
                let corner = point(cell.left(), cell.bottom() - px(1.));
                self.cursor = Some(area(Bounds::new(corner, size(cell.size.width, px(1.)))));
            }
        }
        None
    }

    fn add_lines(&mut self, view: &View, at: usize, row: &Row, colours: &mut Colours) {
        /// A line that goes on as long as this stays the same.
        type Look = (Underline, bool, Rgb, bool);
        let pointed = view.looks.link.as_ref();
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
        let mut add = |columns: Range<usize>, current: Option<Look>| {
            let Some((underline, struck, rgb, dim)) = current else { return };
            let colour = colours.get(rgb).opacity(if dim { DIM } else { 1. });
            self.add_line(view, at, columns, underline, struck, colour);
        };
        for (column, cell) in row.cells.iter().enumerate() {
            let new = look(cell);
            if new != current {
                add(start..column, current);
                (start, current) = (column, new);
            }
        }
        add(start..row.cells.len(), current);
    }

    fn add_line(
        &mut self,
        view: &View,
        row: usize,
        columns: Range<usize>,
        underline: Underline,
        struck: bool,
        colour: Hsla,
    ) {
        let (place, baseline) = (view.place, view.baseline);
        let area = place.area(row, columns.clone());
        let mut line = |down: Pixels| {
            let corner = point(area.left(), area.top() + down);
            self.lines.push(Area { bounds: Bounds::new(corner, size(area.size.width, px(1.))), colour });
        };
        if struck {
            line(baseline * 0.7);
        }
        // Where a piece begins and how long it is, in cells, and how far down.
        // They repeat in every cell: GPUI's own wavy and dashed lines do not show
        // up at this size.
        let pieces: &[(f32, f32, f32)] = match underline {
            Underline::None => &[],
            Underline::Single => return line(baseline + px(1.)),
            Underline::Double => {
                line(baseline);
                return line(baseline + px(2.));
            }
            Underline::Dotted => &[(0., 0.14, 1.), (0.5, 0.14, 1.)],
            Underline::Dashed => &[(0., 0.7, 1.)],
            Underline::Wavy => &[
                (0., 0.125, 1.),
                (0.125, 0.125, 0.),
                (0.25, 0.125, 1.),
                (0.375, 0.125, 2.),
                (0.5, 0.125, 1.),
                (0.625, 0.125, 0.),
                (0.75, 0.125, 1.),
                (0.875, 0.125, 2.),
            ],
        };
        for column in columns {
            self.lines.extend(pieces.iter().map(|(from, length, down)| {
                let corner =
                    place.corner(row, column) + point(place.cell.width * *from, baseline + px(*down));
                Area { bounds: Bounds::new(corner, size(place.cell.width * *length, px(1.))), colour }
            }));
        }
    }

    /// `under` is the column of the cursor, whose character is black.
    fn add_characters(&mut self, at: usize, row: &Row, under: Option<usize>, colours: &mut Colours) {
        for (column, cell) in row.cells.iter().enumerate() {
            // A tab stays in its cell as such.
            let blank = cell.character == ' ' || cell.character.is_control();
            if blank && cell.more.is_none() || cell.attributes.hidden || cell.width == Width::Rest {
                continue;
            }
            let colour = if under == Some(column) {
                gpui::black()
            } else {
                colours.get(cell.foreground).opacity(if cell.attributes.dim { DIM } else { 1. })
            };
            self.characters.push(Character { row: at, column, colour });
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::CursorStyle;
    use gud_screen::{Screen, Select, Spot, Theme};

    use super::super::tests::{showing, snapshot};
    use super::*;

    const LOOKS: Looks = Looks {
        caret: Caret::Solid,
        composing: String::new(),
        bar: None,
        pointer: CursorStyle::IBeam,
        link: None,
    };
    const SELECTION: Hsla = Hsla { h: 0.5, s: 0.5, l: 0.5, a: 0.35 };

    fn place() -> Place {
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(84.), px(60.)));
        Place { bounds, cell: size(px(7.), px(15.)) }
    }

    fn drawn(screen: &Screen, looks: &Looks) -> Drawing {
        let picture = &snapshot(screen);
        let mut drawing = Drawing::default();
        // The second time it must not have more.
        for _ in 0..2 {
            let place = place();
            let composed = (!looks.composing.is_empty()).then_some(px(30.));
            let baseline = px(12.);
            drawing.draw(&View { picture, place, baseline, looks, composed, selection: SELECTION });
        }
        drawing
    }

    fn ansi(number: usize) -> Hsla {
        colour(Theme::default().ansi[number])
    }

    /// Cells of the first row.
    fn cells(columns: Range<usize>, colour: Hsla) -> Area {
        Area { bounds: place().area(0, columns), colour }
    }

    fn letters(drawing: &Drawing) -> Vec<(usize, usize)> {
        drawing.characters.iter().map(|character| (character.row, character.column)).collect()
    }

    #[test]
    fn backgrounds_lie_below_the_selection_and_the_cursor() {
        let theme = Theme::default();
        let screen = showing("a\x1b[41m b\x1b[44mcd\x1b[0m");
        let whole = Area { bounds: place().bounds, colour: colour(theme.background) };
        let cursor = cells(5..6, colour(theme.cursor));
        let drawing = drawn(&screen, &LOOKS);
        assert_eq!(drawing.areas, [whole, cells(1..3, ansi(1)), cells(3..5, ansi(4)), cursor]);
        assert_eq!(letters(&drawing), [(0, 0), (0, 2), (0, 3), (0, 4)]);
        assert_eq!((drawing.cursor, drawing.outline, drawing.thumb), (None, None, None));

        // What is selected has no background of its own.
        let at = |column| Spot { row: 0, column, right_half: false };
        screen.select(Select::Press { at: at(2), clicks: 1, block: false });
        screen.select(Select::Drag { at: at(4) });
        let areas = [whole, cells(1..2, ansi(1)), cells(4..5, ansi(4)), cells(2..4, SELECTION), cursor];
        let mut drawn = drawn(&screen, &LOOKS).areas;
        // Beside each other, so their order says nothing.
        drawn.sort_by_key(|area| areas.iter().position(|other| other == area));
        assert_eq!(drawn, areas);
    }

    #[test]
    fn the_cursor_has_a_shape_and_shows_the_focus() {
        let accent = colour(Theme::default().cursor);
        let shown = |shape: &str, caret| {
            let drawing = drawn(&showing(&format!("ab\x1b[H{shape}")), &Looks { caret, ..LOOKS });
            let block = drawing.areas.contains(&cells(0..1, accent));
            let on_it = drawing.characters.first().unwrap().colour == gpui::black();
            (block, on_it, drawing.cursor, drawing.outline)
        };
        assert_eq!(shown("", Caret::Solid), (true, true, None, None));
        assert_eq!(shown("", Caret::Hidden), (false, false, None, None));
        let outline = Some(cells(0..1, accent));
        assert_eq!(shown("", Caret::Hollow), (false, false, None, outline));
        assert_eq!(shown("\x1b[6 q", Caret::Hollow), (false, false, None, outline));

        let corner = place().bounds.origin;
        let bar = Bounds::new(corner, size(px(1.), px(15.)));
        let bar = Some(Area { bounds: bar, colour: accent });
        assert_eq!(shown("\x1b[6 q", Caret::Solid), (false, false, bar, None));
        let line = Bounds::new(corner + point(px(0.), px(14.)), size(px(7.), px(1.)));
        let line = Some(Area { bounds: line, colour: accent });
        assert_eq!(shown("\x1b[4 q", Caret::Solid), (false, false, line, None));
        assert_eq!(shown("\x1b[?25l", Caret::Solid), (false, false, None, None));

        let wide = drawn(&showing("\u{65e5}\x1b[H"), &LOOKS);
        assert!(wide.areas.contains(&cells(0..2, accent)));
        assert_eq!(letters(&wide), [(0, 0)]);
    }

    #[test]
    fn what_is_composed_stands_at_the_cursor() {
        let screen = showing("a\r\nbcd");
        assert_eq!(drawn(&screen, &LOOKS).composed, None);
        let looks = Looks { composing: "かn".into(), ..LOOKS };
        let bounds = Bounds::new(place().corner(1, 3), size(px(30.), px(15.)));
        assert_eq!(drawn(&screen, &looks).composed, Some(Area { bounds, colour: gpui::black() }));
    }

    #[test]
    fn lines_are_under_and_through_the_text() {
        let lines = |style: &str| {
            let drawing = drawn(&showing(&format!("\x1b[{style}mxy\x1b[0mz")), &LOOKS);
            let corner = place().bounds.origin;
            let line = |line: &Area| {
                let from = line.bounds.origin - corner;
                [from.x, from.y, line.bounds.size.width].map(|length| (f32::from(length) * 10.).round() / 10.)
            };
            drawing.lines.iter().map(line).collect::<Vec<_>>()
        };
        assert_eq!(lines("0"), [[0.; 3]; 0]);
        assert_eq!(lines("4"), [[0., 13., 14.]]);
        assert_eq!(lines("21"), [[0., 12., 14.], [0., 14., 14.]]);
        assert_eq!(lines("9"), [[0., 8.4, 14.]]);
        // Two and eight pieces in each cell, and one with a gap.
        assert_eq!((lines("4:4").len(), lines("4:3").len()), (4, 16));
        assert_eq!(lines("4:5"), [[0., 13., 4.9], [7., 13., 4.9]]);

        let own = drawn(&showing("\x1b[31;4;58;2;1;2;3mx"), &LOOKS);
        assert_eq!(own.lines.first().unwrap().colour, colour(Rgb::new(1, 2, 3)));
        assert_eq!(own.characters.first().unwrap().colour, ansi(1));
    }

    #[test]
    fn a_link_shows_itself_under_the_mouse() {
        let screen = showing("\x1b]8;;https://example.com/\x07ab\x1b]8;;\x07 c");
        assert_eq!(drawn(&screen, &LOOKS).lines.len(), 2, "a dash in each cell");
        let link = snapshot(&screen).rows[0].cells[0].more.as_ref().unwrap().link.clone();
        assert!(link.is_some());
        let drawing = drawn(&screen, &Looks { link, ..LOOKS });
        assert_eq!(drawing.lines.len(), 1);
        assert_eq!(drawing.lines[0].bounds.size.width, px(14.));
    }

    #[test]
    fn faint_and_hidden_text() {
        let drawing = drawn(&showing("\x1b[2;32mx\x1b[0;8;41my"), &LOOKS);
        assert_eq!(letters(&drawing), [(0, 0)]);
        assert_eq!(drawing.characters[0].colour, ansi(2).opacity(0.5));
        assert!(drawing.areas.contains(&cells(1..2, ansi(1))));
    }

    #[test]
    fn the_scrollbar_shows_when_there_is_more() {
        let looks = Looks { bar: Some(0.2), ..LOOKS };
        assert_eq!(drawn(&showing("a"), &looks).thumb, None);
        let screen = showing("1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8");
        assert_eq!(drawn(&screen, &LOOKS).thumb, None);
        // Four of eight lines, the last ones.
        let thumb = drawn(&screen, &looks).thumb.unwrap();
        assert_eq!((thumb.bounds.top(), thumb.bounds.bottom()), (px(80.), px(110.)));
        assert_eq!(thumb.colour, colour(Theme::default().foreground).opacity(0.2));
    }
}
