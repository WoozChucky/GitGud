//! The start page: pick up where you left, or bring in something new.

use std::collections::HashSet;

use gpui::{
    actions, div, list, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, KeyBinding,
    ListAlignment, ListState, SharedString, Subscription, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_ui_core::tabs::repo_name;

use super::repo_dialog::{self, Tab};
use crate::app::{actions as act, AppModel};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    caps, tooltip, Button, ButtonKind, EmptyState, FieldEvent, Icon, IconName, Press, Spinner, TextField,
    SCROLLBAR,
};

actions!(finder, [Next, Previous, Clear]);

const FINDER: &str = "RepoFinder";

pub(super) fn init(cx: &mut App) {
    let field = format!("{FINDER} > Input");
    cx.bind_keys([
        KeyBinding::new("down", Next, Some(&field)),
        KeyBinding::new("up", Previous, Some(&field)),
        KeyBinding::new("escape", Clear, Some(&field)),
    ]);
}

/// The page itself.
pub struct Home {
    finder: Entity<Finder>,
}

impl Home {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { finder: cx.new(|cx| Finder::new(window, cx)) }
    }
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().text_size(px(20.)).font_weight(tokens(cx).semibold).child(cx.t("welcome.heading")))
            .child(div().flex_1())
            .child(open_folder(cx))
            .child(
                Button::new("clone", cx.t("repoDialog.cloneButton"))
                    .kind(ButtonKind::Primary)
                    .icon(IconName::Pull)
                    .on_click(|_, window, cx| repo_dialog::open(Tab::Clone, window, cx)),
            );
        div().size_full().flex().justify_center().child(
            div()
                .w_full()
                .max_w(px(860.))
                .h_full()
                .flex()
                .flex_col()
                .gap(px(14.))
                .pt(px(32.))
                .px(px(28.))
                .child(head)
                .child(div().flex_1().min_h_0().child(self.finder.clone())),
        )
    }
}

/// Asks for a folder. The start page and the dialog have it.
pub fn open_folder(cx: &App) -> Button {
    Button::new("folder", cx.t("mgmt.openFolder"))
        .icon(IconName::Folder)
        .on_click(|_, _, cx| act::open_folder(cx))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Group {
    Favorites,
    Recent,
    Discovered,
}

impl Group {
    fn title(self, cx: &App) -> SharedString {
        match self {
            Self::Favorites => cx.t("mgmt.favorites"),
            Self::Recent => cx.t("mgmt.recent"),
            Self::Discovered => cx.t("mgmt.discovered"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Favorites => IconName::Star,
            Self::Recent => IconName::Folder,
            Self::Discovered => IconName::Search,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Row {
    Head(Group, usize),
    Repo {
        group: Group,
        path: String,
        name: String,
    },
    /// What was typed is a path.
    Path(String),
    NoMatch,
    Nothing,
    Looking,
}

impl Row {
    /// What Enter opens.
    fn path(&self) -> Option<&str> {
        match self {
            Self::Repo { path, .. } | Self::Path(path) => Some(path),
            _ => None,
        }
    }
}

/// Whether somebody typed or pasted a path rather than words to look for.
fn is_path(text: &str) -> bool {
    let mut letters = text.chars();
    match (letters.next(), letters.next(), letters.next()) {
        (Some('/' | '\\' | '~'), ..) => true,
        (Some(drive), Some(':'), Some('/' | '\\')) => drive.is_ascii_alphabetic(),
        _ => false,
    }
}

/// Every repository of the profile, plus the ones found next to them.
pub struct Finder {
    model: Entity<AppModel>,
    query: Entity<TextField>,
    rows: Vec<Row>,
    list: ListState,
    /// Which of those that can be opened Enter opens.
    cursor: usize,
    _changes: [Subscription; 2],
}

impl Finder {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let label = cx.t("welcome.searchPh");
        let query = cx.new(|cx| {
            TextField::new(label.clone(), window, cx).placeholder(label, window, cx).room_for_icon()
        });
        let changes = [
            cx.observe(&model, |this, _, cx| this.fill(cx)),
            cx.subscribe(&query, |this, _, event, cx| match event {
                FieldEvent::Change => {
                    this.cursor = 0;
                    this.fill(cx);
                }
                FieldEvent::Submit => {
                    if let Some(path) = this.selected().and_then(Row::path).map(str::to_owned) {
                        open(&path, cx);
                    }
                }
            }),
        ];
        // The known ones say where to look, so it is done every time.
        cx.defer(|cx| AppModel::get(cx).update(cx, |model, cx| model.find_repos(cx)));
        let list = ListState::new(0, ListAlignment::Top, px(200.));
        let mut this = Self { model, query, rows: Vec::new(), list, cursor: 0, _changes: changes };
        this.fill(cx);
        this
    }

    fn fill(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text(cx);
        let typed = query.trim();
        let rows = rows(typed, self.model.read(cx).library());
        if rows == self.rows {
            return;
        }
        // Only what changed is measured again, and the place stays.
        let same = self.rows.iter().zip(&rows).take_while(|(old, new)| old == new).count();
        self.list.splice(same..self.rows.len(), rows.len() - same);
        self.rows = rows;
        cx.notify();
    }

    /// Of all rows, seen or not; a list knows only those it has drawn.
    fn height(&self) -> gpui::Pixels {
        self.rows.iter().map(|row| if matches!(row, Row::Head(..)) { px(31.) } else { px(34.) }).sum()
    }

    /// The row the cursor is on, counting only those that can be opened.
    fn selected_at(&self) -> Option<usize> {
        let choices = self.rows.iter().enumerate().filter(|(_, row)| row.path().is_some());
        let choices: Vec<usize> = choices.map(|(at, _)| at).collect();
        choices.get(self.cursor).or(choices.last()).copied()
    }

    fn selected(&self) -> Option<&Row> {
        self.rows.get(self.selected_at()?)
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let last = self.rows.iter().filter(|row| row.path().is_some()).count().saturating_sub(1);
        let now = self.cursor.min(last);
        self.cursor = if forward { (now + 1).min(last) } else { now.saturating_sub(1) };
        if let Some(at) = self.selected_at() {
            self.list.scroll_to_reveal_item(at);
        }
        cx.notify();
    }

    fn row(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(row) = self.rows.get(at).cloned() else { return div().into_any_element() };
        let tokens = tokens(cx);
        // Without anything typed Enter still opens the first one, unmarked.
        let is_typed = !self.query.read(cx).text(cx).trim().is_empty();
        let is_selected = self.selected_at() == Some(at);
        match row {
            Row::Head(group, count) => div()
                .flex()
                .gap(px(7.))
                .pt(px(12.))
                .pb(px(4.))
                .px(px(8.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(tokens.fg_dim)
                .child(caps(group.title(cx), cx))
                .child(div().text_size(tokens.text_sm).text_color(tokens.fg_faint).child(count.to_string()))
                .into_any_element(),
            Row::Repo { group, path, name } => {
                self.repo(group, path, name, is_selected && is_typed, window, cx).into_any_element()
            }
            Row::Path(path) => {
                let label = texts(cx).with("repoDialog.openPath", &[("path", &path)]);
                let mut press = Press::new("path", label.clone());
                press.on_click = Some(Box::new(move |_, _, cx| open(&path, cx)));
                press
                    .element(1., tokens.radius_sm, window, cx)
                    .w_full()
                    .px(px(10.))
                    .py(px(4.))
                    .bg(tokens.btn_bg)
                    .border_1()
                    .border_color(tokens.border)
                    .rounded(tokens.radius_sm)
                    .text_size(tokens.text_md)
                    .hover(|style| style.bg(tokens.btn_bg_hover).border_color(tokens.accent))
                    .child(div().min_w_0().child(label))
                    .into_any_element()
            }
            Row::NoMatch => EmptyState::new(IconName::Search, cx.t("empty.searchTitle"))
                .hint(cx.t("empty.searchHint"))
                .compact()
                .into_any_element(),
            Row::Nothing => EmptyState::new(IconName::Folder, cx.t("empty.noReposTitle"))
                .hint(cx.t("empty.noReposHint"))
                .into_any_element(),
            Row::Looking => div()
                .flex()
                .items_center()
                .gap(px(9.))
                .mx(px(8.))
                .my(px(14.))
                .text_color(tokens.fg_dim)
                .child(Spinner::new("looking"))
                .child(cx.t("repoDialog.looking"))
                .into_any_element(),
        }
    }

    fn repo(
        &self,
        group: Group,
        path: String,
        name: String,
        is_marked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tokens = tokens(cx);
        let id = SharedString::from(path.clone());
        let mut press = Press::new("open", name.clone());
        let opened = path.clone();
        press.on_click = Some(Box::new(move |_, _, cx| open(&opened, cx)));
        let main = press
            .element(0., tokens.radius_sm, window, cx)
            .flex_1()
            .min_w_0()
            .gap(px(10.))
            .h(px(34.))
            .px(px(8.))
            .text_size(tokens.text_md)
            .child(Icon::new(group.icon()).size(px(14.)).colour(tokens.fg_dim))
            .child(
                div()
                    .flex_none()
                    .max_w(gpui::relative(0.6))
                    .truncate()
                    .font_weight(tokens.medium)
                    .child(name),
            )
            .child(div().flex_1().min_w_0().truncate().text_color(tokens.fg_dim).child(id.clone()));
        let hover = SharedString::from("repo");
        let button = |what: &'static str,
                      icon: Icon,
                      label: SharedString,
                      shown: bool,
                      window: &mut Window,
                      cx: &mut App| {
            let mut press = Press::new(what, label.clone());
            press.tooltip = Some(label);
            let focus = crate::ui::focus_of(&press.id, window, cx);
            let shown = shown || crate::ui::is_ringed(&focus, window, cx);
            press.focus = Some(focus);
            (press, icon, shown)
        };
        let draw = |(press, icon, shown): (Press, Icon, bool), window: &mut Window, cx: &mut App| {
            press
                .element(1., tokens.radius_sm, window, cx)
                .justify_center()
                .size(px(28.))
                .border_1()
                .border_color(gpui::transparent_black())
                .rounded(tokens.radius_sm)
                .text_color(tokens.fg_dim)
                .when(!shown, |this| this.opacity(0.).group_hover(hover.clone(), |style| style.opacity(1.)))
                .hover(|style| style.bg(tokens.wash_white_strong).text_color(tokens.fg))
                .child(icon.size(px(15.)))
        };
        let forget = (group == Group::Recent).then(|| {
            let icon = Icon::new(IconName::Cross);
            let mut parts = button("forget", icon, cx.t("mgmt.removeRecentTitle"), false, window, cx);
            let (model, path) = (self.model.clone(), path.clone());
            parts.0.on_click =
                Some(Box::new(move |_, _, cx| model.update(cx, |model, cx| model.remove_recent(&path, cx))));
            draw(parts, window, cx)
        });
        let is_favorite = group == Group::Favorites;
        let label = if is_favorite { cx.t("mgmt.unstarTitle") } else { cx.t("mgmt.starTitle") };
        let star = Icon::star(is_favorite);
        let star = if is_favorite { star.colour(tokens.amber) } else { star };
        let mut parts = button("star", star, label, is_favorite, window, cx);
        parts.0.pressed = Some(is_favorite);
        let model = self.model.clone();
        parts.0.on_click = Some(Box::new(move |_, _, cx| {
            model.update(cx, |model, cx| model.set_favorite(&path, !is_favorite, cx));
        }));
        let star = draw(parts, window, cx);
        div()
            .id(id.clone())
            .group(SharedString::from("repo"))
            .flex()
            .items_center()
            .rounded(tokens.radius_sm)
            .tooltip(tooltip(id))
            .map(|this| match is_marked {
                true => this.bg(tokens.wash_selected),
                false => this.hover(|style| style.bg(tokens.wash_row)),
            })
            .child(main)
            .children(forget)
            .child(star)
    }
}

fn open(path: &str, cx: &mut App) {
    let path = path.to_owned();
    // Not from inside of the update of whoever is asked.
    cx.defer(move |cx| {
        AppModel::get(cx).update(cx, |model, cx| {
            model.open(&path, cx);
        });
    });
}

/// Each repository once, in the group that says most.
fn rows(typed: &str, library: &crate::app::Library) -> Vec<Row> {
    let words: Vec<String> = typed.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    let known = |paths: &[String]| -> Vec<(String, String)> {
        paths.iter().map(|path| (path.clone(), repo_name(path).to_owned())).collect()
    };
    let discovered = library.discovered.iter().flatten();
    let discovered = discovered.map(|repo| (repo.path.display().to_string(), repo.name.clone())).collect();
    for (group, repos) in [
        (Group::Favorites, known(&library.favorites)),
        (Group::Recent, known(&library.recent)),
        (Group::Discovered, discovered),
    ] {
        let mut shown: Vec<Row> = Vec::new();
        for (path, name) in repos {
            let text = format!("{name} {path}").to_lowercase();
            if seen.insert(path.to_lowercase()) && words.iter().all(|word| text.contains(word)) {
                shown.push(Row::Repo { group, path, name });
            }
        }
        if !shown.is_empty() {
            rows.push(Row::Head(group, shown.len()));
            rows.append(&mut shown);
        }
    }
    let is_empty = rows.is_empty();
    // A path that is typed usually narrows down the list, so it comes last.
    let can_open = is_path(typed) && !rows.iter().any(|row| row.path() == Some(typed));
    if can_open {
        rows.push(Row::Path(typed.to_owned()));
    }
    if library.discovered.is_none() {
        rows.push(Row::Looking);
    } else if is_empty && !can_open {
        rows.push(if words.is_empty() { Row::Nothing } else { Row::NoMatch });
    }
    rows
}

impl Focusable for Finder {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl Render for Finder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let search = div()
            .flex_none()
            .relative()
            .key_context(FINDER)
            .on_action(cx.listener(|this, _: &Next, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &Clear, window, cx| {
                if this.query.read(cx).text(cx).is_empty() {
                    return cx.propagate();
                }
                this.query.update(cx, |query, cx| query.set_text("", window, cx));
                this.cursor = 0;
                this.fill(cx);
            }))
            .child(self.query.clone())
            .child(
                div()
                    .absolute()
                    .left(px(10.))
                    .top(px(9.))
                    .child(Icon::new(IconName::Search).size(px(14.)).colour(tokens.fg_dim)),
            );
        let room = self.list.viewport_bounds().size.height;
        if room == px(0.) {
            // Only the second picture knows whether everything fits.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let is_long = room > px(0.) && self.height() > room;
        let rows = list(
            self.list.clone(),
            cx.processor(move |this, at, window, cx| {
                let row = this.row(at, window, cx);
                div().w_full().when(is_long, |this| this.pr(SCROLLBAR)).child(row).into_any_element()
            }),
        );
        div().size_full().flex().flex_col().gap(px(8.)).child(search).child(
            div()
                .id("repos")
                .test_support()
                .relative()
                .flex_1()
                .min_h_0()
                .child(rows.size_full())
                .child(Scrollbar::vertical(&self.list)),
        )
    }
}

#[cfg(test)]
mod tests {
    use gud_repos::RepoInfo;

    use super::*;
    use crate::app::Library;

    fn library() -> Library {
        Library {
            favorites: vec![r"C:\dev\One".into()],
            recent: vec![r"C:\dev\two".into(), r"c:\DEV\one".into()],
            discovered: Some(vec![
                RepoInfo { path: r"C:\dev\two".into(), name: "two".into() },
                RepoInfo { path: r"C:\dev\three".into(), name: "three".into() },
            ]),
        }
    }

    fn paths(rows: &[Row]) -> Vec<&str> {
        rows.iter().filter_map(Row::path).collect()
    }

    #[test]
    fn a_repository_is_listed_once() {
        let rows = rows("", &library());
        assert_eq!(paths(&rows), [r"C:\dev\One", r"C:\dev\two", r"C:\dev\three"]);
        let heads: Vec<_> = rows.iter().filter(|row| matches!(row, Row::Head(..))).collect();
        assert_eq!(heads.len(), 3);
    }

    #[test]
    fn every_word_has_to_be_there() {
        assert_eq!(paths(&rows("DEV t", &library())), [r"C:\dev\two", r"C:\dev\three"]);
        assert_eq!(rows("nowhere", &library()), [Row::NoMatch]);
    }

    #[test]
    fn a_path_can_be_opened_that_nobody_has_seen() {
        for path in [r"D:\x", "/home/x", "~/x", r"\\server\x"] {
            assert_eq!(rows(path, &library()), [Row::Path(path.into())]);
        }
        // Known already, or not a path.
        assert_eq!(paths(&rows(r"C:\dev\two", &library())), [r"C:\dev\two"]);
        assert!(!is_path("dev") && !is_path("") && !is_path("a:"));
    }

    #[test]
    fn nothing_is_said_too_early() {
        let mut library = Library::default();
        assert_eq!(rows("", &library), [Row::Looking]);
        library.discovered = Some(Vec::new());
        assert_eq!(rows("", &library), [Row::Nothing]);
    }
}
