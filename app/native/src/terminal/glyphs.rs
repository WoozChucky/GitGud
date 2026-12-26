//! The font of the terminal: how large a cell is, and the glyphs of each
//! character, which are looked up once.

use std::collections::HashMap;

use gpui::{
    font, point, px, size, FontFallbacks, FontFeatures, FontId, FontStyle, FontWeight, GlyphId, Hsla, Pixels,
    Point, SharedString, Size, TextRun, Window,
};
use gud_screen::Cell;

const SIZE: Pixels = px(13.);

/// Characters remembered beside those of ASCII. A program can print any of a
/// million, so there has to be an end.
const KEPT: usize = 4096;

/// One of the four fonts.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Face(u8);

impl Face {
    pub(super) fn new(bold: bool, italic: bool) -> Self {
        Self(u8::from(bold) | u8::from(italic) << 1)
    }

    fn font(self) -> gpui::Font {
        let off = |name: &str| (name.to_owned(), 0);
        gpui::Font {
            // A cell has one character, so nothing may be joined.
            features: FontFeatures(std::sync::Arc::new(vec![off("calt"), off("liga"), off("clig")])),
            fallbacks: Some(FontFallbacks::from_fonts(vec!["Cascadia Mono".into()])),
            weight: if self.0 & 1 != 0 { FontWeight::BOLD } else { FontWeight::NORMAL },
            style: if self.0 & 2 != 0 { FontStyle::Italic } else { FontStyle::Normal },
            ..font("Consolas")
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Metrics {
    pub cell: Size<Pixels>,
    /// From the top of a cell down to the line letters stand on.
    pub baseline: Pixels,
}

impl Metrics {
    pub(super) fn of(window: &Window) -> Self {
        let text = window.text_system();
        let id = text.resolve_font(&Face(0).font());
        let (ascent, descent) = (text.ascent(id, SIZE), text.descent(id, SIZE).abs());
        // Whole pixels of the screen, so that all rows are as high as each other.
        let height = window.pixel_snap(ascent + descent).max(px(1.));
        let width = text.ch_advance(id, SIZE).unwrap_or(SIZE * 0.55).max(px(1.));
        let baseline = window.pixel_snap((height - ascent - descent) / 2. + ascent);
        Self { cell: size(width, height), baseline }
    }
}

struct Glyph {
    font: FontId,
    id: GlyphId,
    at: Point<Pixels>,
    is_emoji: bool,
}

/// What a character looks like.
#[derive(Default)]
struct Shape {
    glyphs: Vec<Glyph>,
    width: Pixels,
}

impl Shape {
    fn new(text: String, face: Face, window: &Window) -> Self {
        let run = TextRun {
            len: text.len(),
            font: face.font(),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().layout_line(SharedString::from(text), SIZE, &[run], None);
        let glyphs = line.runs.iter().flat_map(|run| {
            run.glyphs.iter().map(|glyph| Glyph {
                font: run.font_id,
                id: glyph.id,
                at: glyph.position,
                is_emoji: glyph.is_emoji,
            })
        });
        Self { glyphs: glyphs.collect(), width: line.width }
    }

    fn paint(&self, at: Point<Pixels>, room: Pixels, colour: Hsla, window: &mut Window) {
        // One of another font can be narrower than its cells.
        let aside = ((room - self.width) / 2.).max(px(0.));
        for glyph in &self.glyphs {
            let at = at + glyph.at + point(aside, px(0.));
            // It fails when the graphics card is gone, and GPUI logs that itself.
            let _ = if glyph.is_emoji {
                window.paint_emoji(at, glyph.font, glyph.id, SIZE)
            } else {
                window.paint_glyph(at, glyph.font, glyph.id, SIZE, colour)
            };
        }
    }
}

#[derive(Default)]
pub(super) struct Glyphs {
    /// By face and character: nearly everything a terminal shows.
    ascii: Vec<Option<Shape>>,
    others: HashMap<(char, Face), Shape>,
    /// With combining characters.
    marked: HashMap<(String, Face), Shape>,
}

impl Glyphs {
    /// Draws the character of a cell. `at` is on the line letters stand on.
    pub(super) fn paint(
        &mut self,
        cell: &Cell,
        at: Point<Pixels>,
        room: Pixels,
        colour: Hsla,
        window: &mut Window,
    ) {
        let face = Face::new(cell.attributes.bold, cell.attributes.italic);
        let marks = cell.more.as_ref().map_or(&[][..], |more| &more.marks);
        let shape = if !marks.is_empty() {
            let text: String = std::iter::once(cell.character).chain(marks.iter().copied()).collect();
            let of = (text, face);
            if self.marked.len() >= KEPT && !self.marked.contains_key(&of) {
                self.marked.clear();
            }
            self.marked.entry(of).or_insert_with_key(|(text, face)| Shape::new(text.clone(), *face, window))
        } else if cell.character.is_ascii() {
            if self.ascii.is_empty() {
                self.ascii.resize_with(4 * 128, || None);
            }
            let number = usize::from(face.0) * 128 + cell.character as usize;
            let Some(place) = self.ascii.get_mut(number) else { return };
            place.get_or_insert_with(|| Shape::new(cell.character.into(), face, window))
        } else {
            let of = (cell.character, face);
            if self.others.len() >= KEPT && !self.others.contains_key(&of) {
                self.others.clear();
            }
            self.others.entry(of).or_insert_with(|| Shape::new(cell.character.into(), face, window))
        };
        shape.paint(at, room, colour, window);
    }

    #[cfg(test)]
    pub(super) fn has_drawn(&self, character: char) -> bool {
        self.ascii.get(character as usize).is_some_and(Option::is_some)
    }

    /// Text that is not in cells, such as what an input method composes.
    /// Returns its width.
    pub(super) fn width(text: &str, window: &Window) -> Pixels {
        Shape::new(text.to_owned(), Face(0), window).width
    }

    pub(super) fn paint_text(text: &str, at: Point<Pixels>, colour: Hsla, window: &mut Window) {
        Shape::new(text.to_owned(), Face(0), window).paint(at, px(0.), colour, window);
    }
}
