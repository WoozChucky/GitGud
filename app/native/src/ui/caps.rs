//! Captions: capitals, a little apart.

use gpui::{
    div, point, prelude::*, px, size, App, AvailableSpace, Bounds, Div, Element, ElementId, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, SharedString, TextAlign, TextRun, Window,
};

use crate::theme::tokens;

/// How far apart, in parts of the size of the text: `--ls-caps`.
const APART: f32 = 0.06;

/// The caption of a section.
pub fn caps(text: impl Into<SharedString>, cx: &App) -> Div {
    spaced(text.into().to_uppercase(), cx)
}

/// The caption of a column: as far apart, but not in capitals.
pub fn spaced(text: impl Into<SharedString>, cx: &App) -> Div {
    div().overflow_hidden().text_size(tokens(cx).text_sm).child(Caps { text: text.into() })
}

/// GPUI cannot space letters, so this puts each where it belongs. An element
/// for each letter would not do: GPUI rounds the width of every element.
struct Caps {
    text: SharedString,
}

/// A letter, and where it begins.
type Letter = (gpui::ShapedLine, Pixels);

impl Caps {
    fn letters(&self, window: &Window) -> (Vec<Letter>, gpui::Size<Pixels>) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height_in_pixels(window.rem_size());
        let run = |text: &str| TextRun { len: text.len(), ..style.to_run(text.len()) };
        let shape = |text: SharedString| {
            let run = run(&text);
            window.text_system().shape_line(text, font_size, &[run], None)
        };
        let whole = shape(self.text.clone());
        let apart = font_size * APART;
        let mut letters = Vec::new();
        for (count, (at, letter)) in self.text.char_indices().enumerate() {
            let x = whole.x_for_index(at) + apart * count as f32;
            letters.push((shape(letter.to_string().into()), x));
        }
        let width = whole.width + apart * letters.len() as f32;
        (letters, size(width, line_height))
    }
}

impl Element for Caps {
    type RequestLayoutState = Vec<Letter>;
    type PrepaintState = ();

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
        _: &mut App,
    ) -> (LayoutId, Vec<Letter>) {
        let (letters, wanted) = self.letters(window);
        let measure = move |_, _: gpui::Size<AvailableSpace>, _: &mut Window, _: &mut App| wanted;
        (window.request_measured_layout(gpui::Style::default(), measure), letters)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Vec<Letter>,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        letters: &mut Vec<Letter>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for (letter, x) in letters.drain(..) {
            let origin = bounds.origin + point(x, px(0.));
            let painted = letter.paint(origin, bounds.size.height, TextAlign::Left, None, window, cx);
            if let Err(error) = painted {
                log::warn!("a caption could not be drawn: {error}");
            }
        }
    }
}
