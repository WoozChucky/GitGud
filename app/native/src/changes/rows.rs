//! How a line of a list of files looks. The changed files and the files of a
//! commit are the same but for the letter in front.

use gpui::{
    div, prelude::*, px, App, ClickEvent, Div, ElementId, FontWeight, Hsla, Pixels, Role, SharedString,
    UniformListScrollHandle, Window,
};
use gpui_base::TestSupportExt as _;
use gud_ui_core::changes::folder_and_name;

use crate::theme::tokens;
use crate::ui::{mono, FileTree, Icon, IconName, Press};

/// How high a line is.
pub const LINE: Pixels = FileTree::LINE;

/// What is the same for every line.
#[derive(Clone, Copy, Default)]
pub struct Marks {
    /// What it shows is in the middle.
    pub selected: bool,
    /// As under the mouse: its menu is open.
    pub lit: bool,
    /// The keyboard is on it, and whether that shows.
    pub active: bool,
    pub ringed: bool,
}

/// An empty line. `label` is what a screen reader says.
pub fn line(
    id: SharedString,
    label: SharedString,
    (role, depth): (Role, usize),
    marks: Marks,
    cx: &App,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement {
    let tokens = tokens(cx);
    div()
        .id(ElementId::Name(id))
        .test_support()
        .role(role)
        .aria_label(label)
        .aria_selected(marks.selected)
        .when(role == Role::TreeItem, |this| this.aria_level(depth + 1))
        .when(marks.active, |this| this.aria_active_descendant())
        .relative()
        .w_full()
        .h(LINE)
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(FileTree::indent(depth))
        .pr(px(8.))
        .cursor_pointer()
        .map(|this| match marks.selected {
            true => this.bg(tokens.wash_selected),
            false if marks.lit => this.bg(tokens.wash_row),
            false => this.hover(|style| style.bg(tokens.wash_row)),
        })
        .when(marks.ringed, |this| {
            this.child(div().absolute().inset_0().border_1().border_color(tokens.accent_line))
        })
}

/// What happened to the file.
pub struct Letter {
    pub text: SharedString,
    pub colour: Hsla,
    pub strong: bool,
    pub width: f32,
}

impl Letter {
    pub fn element(self, cx: &App) -> Div {
        mono(div(), cx)
            .flex_none()
            .w(px(self.width))
            .text_center()
            .text_color(self.colour)
            .when(self.strong, |this| this.font_weight(FontWeight::SEMIBOLD))
            .child(self.text)
    }
}

/// The path of a file, or only its name below its folder. A long folder gives
/// way before the name does.
pub fn path(path: &str, in_folders: bool, cx: &App) -> Div {
    let (folder, name) = folder_and_name(path);
    let folder = (!in_folders && !folder.is_empty()).then(|| {
        div().min_w_0().flex_shrink(1.).truncate().text_color(tokens(cx).fg_dim).child(folder.to_owned())
    });
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .overflow_hidden()
        .children(folder)
        .child(div().flex_none().max_w_full().truncate().child(name.to_owned()))
}

/// What is in the line of a folder.
pub fn folder(name: &str, files: usize, closed: bool, cx: &App) -> [Div; 3] {
    let tokens = tokens(cx);
    let caret = if closed { "▸" } else { "▾" };
    [
        div().flex_none().w(px(14.)).text_center().text_color(tokens.fg_faint).child(caret),
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .font_weight(tokens.medium)
            .text_color(tokens.fg_dim)
            .child(format!("{name}/")),
        div().flex_none().text_size(tokens.text_xs).text_color(tokens.fg_faint).child(files.to_string()),
    ]
}

/// A button in a line. The keyboard has the key for it and the menu, so Tab
/// passes it by.
pub fn action(
    icon: IconName,
    label: SharedString,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &mut App,
) -> impl IntoElement {
    let tokens = tokens(cx);
    let mut press = Press::new(icon.key(), label.clone());
    press.mouse_only = true;
    press.tooltip = Some(label);
    press.on_click = Some(Box::new(move |event, window, cx| {
        // The line below it does something else.
        cx.stop_propagation();
        on_click(event, window, cx);
    }));
    press
        .element(0., tokens.radius_sm)
        .justify_center()
        .size(px(24.))
        .rounded(tokens.radius_sm)
        .text_color(tokens.fg_dim)
        .hover(|style| style.bg(tokens.wash_white_strong).text_color(tokens.fg))
        .child(Icon::new(icon).size(px(15.)))
}

/// Whether the bar at the side is there, which takes some of the width.
pub fn has_bar(scroll: &UniformListScrollHandle, lines: usize) -> bool {
    let height = scroll.0.borrow().base_handle.bounds().size.height;
    height > px(0.) && LINE * lines as f32 > height
}

/// How many lines are in view.
pub fn page(height: Pixels) -> usize {
    (f32::from(height) / f32::from(LINE)) as usize
}
