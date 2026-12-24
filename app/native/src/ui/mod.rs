//! What GitGud's screens are made of. Everything here looks as the element with
//! the same name does in `app/ui`; numbers in the code are those of its CSS.

mod anchor;
mod button;
mod check;
mod empty_state;
mod field;
mod file_tree;
mod hover_card;
mod icon;
mod live;
mod order;
mod placed;
mod press;
mod select;
mod splitter;
mod type_ahead;

use gpui::{div, prelude::*, px, relative, App, Div, FontWeight, Pixels, SharedString};
use gpui_base::{ScrollbarMode, ScrollbarStyles, ScrollbarTheme};

pub use anchor::Anchor;
pub use button::{Button, ButtonKind, IconButton, Segment, Spinner, ToggleRow, Tool};
pub use check::Checkbox;
pub use empty_state::EmptyState;
pub use field::{FieldEvent, ReadText, TextArea, TextField};
pub use file_tree::{FileTree, SortedFiles, TreeRow};
pub use hover_card::HoverCard;
pub(crate) use icon::Logo;
pub use icon::{Assets, Icon, IconName};
pub use live::Live;
pub use order::Order;
pub use placed::{fit, placed, Placed};
pub use press::{focus_of, is_ringed, outline, ring, tooltip, Paint, Press, Shown};
pub use select::{Select, SelectEvent, SelectOption};
pub use splitter::{PaneSize, PaneSizeEvent, Side, Splitter};
pub use type_ahead::{letter, TypeAhead};

use crate::theme::{tokens, LINE, LINE_MONO};

/// What a scrollbar takes from the width of what scrolls, as in a browser.
pub const SCROLLBAR: Pixels = px(11.);

/// Before the first window: the colours, also of what the kit draws by itself,
/// and the keys of the fields.
pub fn init(cx: &mut App) {
    gpui_base::init(cx);
    crate::theme::init(cx);
    let tokens = tokens(cx);
    let theme = gpui_base::Theme::global_mut(cx);
    let colours = &mut theme.tokens.colors;
    colours.background = tokens.bg;
    colours.foreground = tokens.fg;
    colours.muted_foreground = tokens.fg_faint;
    colours.border = tokens.border;
    colours.ring = tokens.accent;
    colours.selection = tokens.accent_selection;
    // Always there while something can be scrolled, and the same under the
    // mouse, as on the web page.
    let thumb = |style: gpui_base::ScrollbarThumbStyle| {
        style.bg(tokens.bg_raised).width(px(6.)).radius(px(3.)).inset(px(2.5))
    };
    let styles = ScrollbarStyles::default().thumb(thumb).thumb_hover(thumb).thumb_active(thumb);
    theme.scrollbar = ScrollbarTheme::new().with_mode(ScrollbarMode::Always).with_styles(styles);
    field::init(cx);
}

/// What all text starts from. Overlays need it again: they are drawn apart
/// from the rest and inherit nothing.
pub fn text(cx: &App) -> Div {
    let tokens = tokens(cx);
    div()
        .font_family(tokens.font_ui.family.clone())
        .font_weight(FontWeight::NORMAL)
        .line_height(relative(LINE))
        .text_size(tokens.text_lg)
        .text_color(tokens.fg)
}

/// Text whose letters are all as wide as each other.
pub fn mono<E: Styled>(element: E, cx: &App) -> E {
    element.font_family(tokens(cx).font_mono.family.clone()).line_height(relative(LINE_MONO))
}

/// A count or a word with a round frame.
pub fn badge(text: impl Into<SharedString>, cx: &App) -> Div {
    let tokens = tokens(cx);
    div()
        .flex_none()
        .px(px(8.))
        .py(px(1.))
        .border_1()
        .border_color(tokens.border)
        .rounded(tokens.radius_pill)
        .text_color(tokens.fg_dim)
        .text_size(tokens.text_sm)
        .whitespace_nowrap()
        .child(text.into())
}

/// A key on the keyboard.
pub fn key_cap(text: impl Into<SharedString>, cx: &App) -> Div {
    let tokens = tokens(cx);
    mono(div(), cx)
        .flex_none()
        .min_w(px(100.))
        .px(px(6.))
        .py(px(2.))
        .text_center()
        .bg(tokens.bg_input)
        .border_1()
        .border_color(tokens.border)
        .rounded(tokens.radius_xs)
        .text_size(tokens.text_sm)
        .text_color(tokens.fg_soft)
        .child(text.into())
}

/// The caption of a section: capitals, a little apart. GPUI cannot space
/// letters, so each is an element; captions are short and few.
pub fn caps(text: impl Into<SharedString>, cx: &App) -> Div {
    let tokens = tokens(cx);
    let size = tokens.text_sm;
    let text: SharedString = text.into().to_uppercase().into();
    div().flex().overflow_hidden().whitespace_nowrap().text_size(size).children(text.chars().map(|letter| {
        let letter = if letter == ' ' { '\u{a0}' } else { letter };
        div().flex_none().mr(size * 0.06).child(SharedString::from(letter.to_string()))
    }))
}
