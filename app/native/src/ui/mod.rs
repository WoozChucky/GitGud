//! What GitGud's screens are made of. Everything here looks as the element with
//! the same name does in `app/ui`; numbers in the code are those of its CSS.

mod anchor;
mod avatar;
mod button;
mod caps;
mod cards;
mod check;
mod chip;
mod comment_rows;
mod comments;
mod empty_state;
mod field;
mod file_tree;
mod hover_card;
mod icon;
mod in_sight;
mod kept;
mod live;
mod markdown;
mod order;
pub(crate) mod pace;
pub mod pictures;
mod placed;
mod press;
mod rows;
mod scroll_keys;
mod select;
mod setting;
mod splitter;
mod sticky;
mod tab_list;
mod type_ahead;
mod widths;
mod write_button;

use gpui::{
    canvas, div, prelude::*, px, relative, App, Bounds, Context, Div, FontWeight, Pixels, SharedString,
    Window,
};
use gpui_base::{ScrollbarMode, ScrollbarStyles, ScrollbarTheme};

pub use anchor::Anchor;
pub use avatar::Avatar;
pub use button::{Button, ButtonKind, IconButton, Segment, Spinner, ToggleRow, Tool};
pub use caps::{caps, spaced};
pub use cards::{
    capital, card_head, card_labels, card_user, card_value, day_and_time_ago, label_chips, time_ago,
    DetailCard,
};
pub use check::Checkbox;
pub use chip::{Chip, ChipKind};
pub use comments::{draft_row, CommentTexts, Commented, Comments, DraftArea};
pub use empty_state::EmptyState;
pub(crate) use field::{field_style, open_edit_menu, prepare, OpenMenu};
pub use field::{FieldEvent, ReadText, TextArea, TextField};
pub use file_tree::{FileTree, SortedFiles, TreeRow};
pub use hover_card::HoverCard;
pub(crate) use icon::Logo;
pub use icon::{Assets, Icon, IconName};
pub(crate) use in_sight::part_in_sight;
pub use in_sight::{in_sight, to_top, Stay};
pub(crate) use kept::kept;
pub use live::Live;
pub use markdown::{one_line, visible, Markdown};
pub use order::Order;
pub use placed::{fit, placed, Placed};
pub(crate) use press::{focus_in_view, hush, place_focus, tooltips_only_in, watch_mouse};
pub use press::{
    is_by_keyboard, is_ringed, lit_when, outline, ring, row_ring, steady, tooltip, with_focus, Paint, Press,
    Pressed, Shown,
};
pub use scroll_keys::scroll_by_key;
pub use select::{Select, SelectEvent, SelectOption};
pub use setting::{paragraph, tell_failure, Saved, SettingRow, SettingSection, SettingText};
pub use splitter::{PaneSize, PaneSizeEvent, Side, Splitter};
pub use sticky::Sticky;
pub use tab_list::{tab_list, TabRows};
pub use type_ahead::{letter, TypeAhead};
pub use write_button::{WriteButton, WritePress, Writing};

use crate::theme::{tokens, LINE, LINE_MONO};

/// What a scrollbar takes from the width of what scrolls, as in a browser.
pub const SCROLLBAR: Pixels = px(11.);
/// What one scrollbar leaves free at its end for the other one.
pub const SCROLLBAR_ROOM: Pixels = px(16.);

/// Belongs behind something that has left room for its scrollbar, or not.
/// Whether it scrolls is only known once it has its size. When that is not what
/// it has room for, `set` tells the view, which is drawn again.
pub fn room_for_bar<V: 'static>(
    has_room: bool,
    scrolls: impl FnOnce(&mut Window, &mut App) -> bool + 'static,
    set: impl FnOnce(&mut V, bool) + 'static,
    cx: &Context<V>,
) -> impl IntoElement {
    let view = cx.weak_entity();
    let look = move |_: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let now = scrolls(window, cx);
        if now != has_room {
            cx.defer(move |cx| {
                let _ = view.update(cx, |view, cx| {
                    set(view, now);
                    cx.notify();
                });
            });
        }
    };
    canvas(look, |_, _, _, _| ()).absolute()
}

struct Ready;

impl gpui::Global for Ready {}

/// Before the first window: the colours, also of what the kit draws by itself,
/// and the keys of the fields.
pub fn init(cx: &mut App) {
    // A key that is bound twice does everything twice.
    if cx.has_global::<Ready>() {
        return;
    }
    cx.set_global(Ready);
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
    markdown::init(cx);
    press::init(cx);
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
