use gpui::{div, prelude::*, px, App, Hsla, Pixels, Rgba, SharedString, Window};

use super::one_line;
use crate::theme::tokens;

/// A short word with a frame, in a list, on a card or in a dialog.
#[derive(IntoElement)]
pub struct Chip {
    text: SharedString,
    kind: ChipKind,
    colour: Option<Rgba>,
    most: Option<Pixels>,
}

/// What it says something about. Each has its colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChipKind {
    #[default]
    Plain,
    Branch,
    Merged,
    Closed,
    Draft,
    /// Where labels have no colours of their own.
    Label,
    Approved,
    ChangesWanted,
    Dismissed,
    /// A review that nobody has sent yet.
    Pending,
    /// The three kinds of states that trackers have.
    New,
    Started,
    Done,
}

impl ChipKind {
    pub const ALL: [Self; 13] = [
        Self::Plain,
        Self::Branch,
        Self::Merged,
        Self::Closed,
        Self::Draft,
        Self::Label,
        Self::Approved,
        Self::ChangesWanted,
        Self::Dismissed,
        Self::Pending,
        Self::New,
        Self::Started,
        Self::Done,
    ];
}

impl Chip {
    /// With the colour of the host, which comes with or without its `#`. One
    /// that is none is left out.
    pub fn label(name: &str, colour: Option<&str>) -> Self {
        Self { colour: colour.and_then(parse), ..Self::state(ChipKind::Plain, name) }
    }

    pub fn state(kind: ChipKind, text: &str) -> Self {
        Self { text: one_line(text), kind, colour: None, most: Some(px(140.)) }
    }

    /// As wide as its text, up to the width of what it is in.
    pub fn wide(mut self) -> Self {
        self.most = None;
        self
    }
}

fn parse(colour: &str) -> Option<Rgba> {
    let digits = colour.strip_prefix('#').unwrap_or(colour);
    let number = (digits.len() == 6).then(|| u32::from_str_radix(digits, 16).ok()).flatten()?;
    // `from_str_radix` takes a sign too.
    digits.bytes().all(|digit| digit.is_ascii_hexdigit()).then(|| gpui::rgb(number))
}

/// Whether black is easier to read on it than white, by the contrast that WCAG
/// defines.
fn is_light(colour: Rgba) -> bool {
    let linear = |part: f32| if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) };
    0.2126 * linear(colour.r) + 0.7152 * linear(colour.g) + 0.0722 * linear(colour.b) > 0.179
}

impl RenderOnce for Chip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let (text, line): (Hsla, Hsla) = match self.kind {
            ChipKind::Plain | ChipKind::Draft | ChipKind::Dismissed | ChipKind::Pending => {
                (tokens.fg_dim, tokens.border)
            }
            ChipKind::Branch | ChipKind::Label | ChipKind::New => (tokens.sky, tokens.line_sky),
            ChipKind::Merged => (tokens.violet, tokens.line_violet),
            ChipKind::Closed | ChipKind::ChangesWanted => (tokens.red, tokens.line_danger),
            ChipKind::Approved | ChipKind::Done => (tokens.green_bright, tokens.line_add),
            ChipKind::Started => (tokens.yellow, tokens.line_yellow),
        };
        let filled = self.colour.map(Hsla::from);
        let on = |colour: Rgba| if is_light(colour) { gpui::black() } else { gpui::white() };
        div()
            .flex_none()
            .max_w_full()
            .when_some(self.most, |this, most| this.max_w(most))
            .px(px(6.))
            .py(px(1.))
            .border_1()
            .border_color(filled.unwrap_or(line))
            .when(self.kind == ChipKind::Pending, |this| this.border_dashed())
            .when_some(filled, |this, colour| this.bg(colour))
            .rounded(tokens.radius_xs)
            .text_size(tokens.text_xs)
            .text_color(self.colour.map_or(text, on))
            .when(self.kind == ChipKind::Dismissed, |this| this.line_through())
            .truncate()
            .child(self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_of_hosts_are_read() {
        assert_eq!(parse("#ff0000"), Some(gpui::rgb(0xff0000)));
        assert_eq!(parse("00ff00"), Some(gpui::rgb(0x00ff00)));
        for none in ["", "#", "red", "#fff", "+12345", "#1234567", "字字"] {
            assert_eq!(parse(none), None, "{none}");
        }
    }

    #[test]
    fn a_text_on_a_colour_can_be_read() {
        assert!(is_light(gpui::rgb(0xffffff)) && is_light(gpui::rgb(0xfbca04)));
        assert!(!is_light(gpui::rgb(0x000000)) && !is_light(gpui::rgb(0x5319e7)));
    }
}
