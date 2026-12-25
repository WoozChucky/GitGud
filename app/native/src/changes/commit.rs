//! A commit: its message, who wrote it, and the files it changes.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{
    div, list, prelude::*, px, AnyElement, Context, Entity, FocusHandle, FontWeight, KeyDownEvent,
    KeyUpEvent, ListAlignment, ListState, MouseButton, MouseDownEvent, Role, SharedString, Subscription,
    Window,
};
use gpui_base::{Scrollbar, SelectableText, TestSupportExt as _};
use gud_git::GraphRow;
use gud_ui_core::drafts::{split_message, Message};

use super::files::{Cursor, Does, Files, Hand, Key, Paths, Pressed, Step, MANY};
use super::rows::{self, Letter, Marks};
use super::Compact;
use crate::app::RepoState;
use crate::bridge::Epoch;
use crate::dates;
use crate::shell::view_toggle;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{is_by_keyboard, mono, room_for_bar, tooltip, TreeRow, SCROLLBAR};

/// The files of a commit with what happened to each.
#[derive(Default)]
struct Changed(Vec<(String, char)>);

impl Changed {
    /// Git answers with the paths and with the letters apart.
    fn new(paths: Vec<String>, letters: Vec<gud_git::CommitFileStatus>) -> Self {
        let letters: HashMap<String, char> =
            letters.into_iter().filter_map(|file| Some((file.path, file.status.chars().next()?))).collect();
        let letter = |path: String| {
            let letter = letters.get(&path).copied().unwrap_or('M');
            (path, letter)
        };
        Self(paths.into_iter().map(letter).collect())
    }

    /// "2 modified · 1 added". What was copied or has another type now counts
    /// as modified.
    fn counts(&self, cx: &gpui::App) -> SharedString {
        if self.0.is_empty() {
            return cx.t("tabs.commits.noFiles");
        }
        let count = |wanted: char| self.0.iter().filter(|(_, letter)| *letter == wanted).count();
        let (added, deleted, renamed) = (count('A'), count('D'), count('R'));
        let modified = self.0.len() - added - deleted - renamed;
        let texts = texts(cx);
        let parts = [
            (modified, texts.with("tabs.commits.countModified", &[("n", &modified)])),
            (added, texts.with("tabs.commits.countAdded", &[("n", &added)])),
            (deleted, texts.with("tabs.commits.countDeleted", &[("n", &deleted)])),
            (renamed, texts.with("tabs.commits.countRenamed", &[("n", &renamed)])),
        ];
        let parts: Vec<_> = parts.into_iter().filter(|(n, _)| *n > 0).map(|(_, text)| text).collect();
        parts.join(" · ").into()
    }
}

impl Paths for Changed {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn path(&self, index: usize) -> &str {
        self.0.get(index).map_or("", |(path, _)| path)
    }
}

/// What is known about the files.
enum Known {
    Reading,
    Files(Arc<Changed>, SharedString),
    /// Why they could not be read.
    Not(SharedString),
}

/// A commit. Another one has a view of its own, which begins at the top.
pub struct CommitView {
    repo: Entity<RepoState>,
    oid: String,
    /// As the graph has it.
    row: Option<GraphRow>,
    message: Option<Message>,
    known: Known,
    /// The lines, once they are made, and whether those are in folders.
    files: Files,
    in_folders: bool,
    /// How they are wanted, or None while there are no files.
    asked: Option<bool>,
    making: Epoch,
    closed: HashSet<String>,
    open: Option<String>,
    hand: Hand,
    focus: FocusHandle,
    /// First what is above the files, then the files, then some room.
    list: ListState,
    /// Asked before the lines are made: then the list is busy.
    has_bar: bool,
    _changes: [Subscription; 3],
}

/// How far the lines are drawn beyond what is in view.
const OVERDRAW: gpui::Pixels = px(200.);

impl CommitView {
    pub fn new(repo: &Entity<RepoState>, oid: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let changes = [
            cx.observe(repo, |this, _, cx| this.follow(cx)),
            cx.on_focus(&focus, window, |this, _, cx| this.has_focus(cx)),
            cx.on_blur(&focus, window, |this, _, cx| this.show_waiting(cx)),
        ];
        let mut this = Self {
            repo: repo.clone(),
            oid: oid.to_owned(),
            row: None,
            message: None,
            known: Known::Reading,
            files: Files::default(),
            in_folders: false,
            asked: None,
            making: Epoch::default(),
            closed: HashSet::new(),
            open: None,
            hand: Hand::default(),
            focus,
            list: ListState::new(2, ListAlignment::Top, OVERDRAW),
            has_bar: false,
            _changes: changes,
        };
        this.follow(cx);
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let (ticket, bridge, path) = (repo.ticket(), repo.bridge().clone(), repo.path().to_owned());
        let (of, oid) = (path.clone(), self.oid.clone());
        let message = |core: gud_app::Core| async move { core.commit_message(of, oid).await };
        let read = |this: &mut Self, message: Result<String, String>, cx: &mut Context<Self>| {
            // The first line is there already, from the graph.
            let Ok(message) = message else { return };
            this.message = Some(split_message(&message)).filter(|message| !message.summary.is_empty());
            this.list.remeasure_items(0..1);
            cx.notify();
        };
        bridge.call(ticket.clone(), message, read, cx);
        let oid = self.oid.clone();
        let files = |core: gud_app::Core| async move {
            let (paths, letters) = tokio::try_join!(
                core.commit_files(path.clone(), oid.clone()),
                core.commit_file_statuses(path, oid)
            )?;
            Ok(Arc::new(Changed::new(paths, letters)))
        };
        let read = |this: &mut Self, files: Result<Arc<Changed>, String>, cx: &mut Context<Self>| {
            this.known = match files {
                Ok(files) => {
                    let counts = files.counts(cx);
                    Known::Files(files, counts)
                }
                Err(error) => Known::Not(error.into()),
            };
            this.asked = None;
            this.list.remeasure_items(0..1);
            this.follow(cx);
            cx.notify();
        };
        bridge.call(ticket, files, read, cx);
    }

    /// The repository has changed. The commit itself never does.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let (open, in_folders) = (repo.view().commit_file.clone(), repo.view().is_tree());
        if self.row.is_none() {
            self.row = repo.commit(&self.oid).cloned();
            cx.notify();
        }
        if self.open != open {
            self.open = open;
            cx.notify();
        }
        let Known::Files(files, _) = &self.known else { return };
        if self.asked == Some(in_folders) {
            return;
        }
        self.asked = Some(in_folders);
        let ticket = self.making.next();
        let (paths, closed): (Arc<dyn Paths>, _) = (files.clone(), self.closed.clone());
        if !in_folders || paths.count() <= MANY {
            return self.show(Files::new(vec![paths], in_folders, &closed), in_folders, cx);
        }
        let made = cx.background_executor().spawn(async move { Files::new(vec![paths], true, &closed) });
        cx.spawn(async move |this, cx| {
            let files = made.await;
            let _ = this.update(cx, |this, cx| {
                if ticket.holds() {
                    this.show(files, true, cx);
                    this.files.close(&this.closed); // perhaps others by now
                    this.has_lines(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn show(&mut self, files: Files, in_folders: bool, cx: &mut Context<Self>) {
        self.hand.at = self.hand.at.as_ref().and_then(|at| files.find(0, &at.key));
        self.files = files;
        self.in_folders = in_folders;
        self.has_lines(cx);
    }

    /// The list has another number of lines, and stays where it is.
    fn has_lines(&mut self, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top();
        self.list.splice(1..self.list.item_count().max(1), self.files.len(0) + 1);
        // The bar is right before the lines have been seen.
        let _ = self.list.clone().with_uniform_item_height(rows::LINE);
        self.list.scroll_to(top);
        cx.notify();
    }

    // ---- the keyboard ----

    fn has_focus(&mut self, cx: &mut Context<Self>) {
        if self.hand.at.is_none() && is_by_keyboard(cx) {
            let open = self.open.clone().and_then(|path| self.files.find(0, &Key::File(path)));
            self.hand.at = open.or_else(|| self.files.step(None, Step::First, 1));
            self.reveal();
        }
        cx.notify();
    }

    fn reveal(&self) {
        if let Some(at) = &self.hand.at {
            self.list.scroll_to_reveal_item(at.line + 1);
        }
    }

    fn show_waiting(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.hand.release() {
            self.open_at(&at, false, cx);
        }
    }

    fn key_up(&mut self, _: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.show_waiting(cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The buttons in here have keys of their own.
        if !self.focus.is_focused(window) {
            return;
        }
        let Some(pressed) = Pressed::of(event) else { return };
        let page = rows::page(self.list.viewport_bounds().size.height);
        match self.hand.press(&self.files, pressed, event.is_held, page) {
            Does::Nothing | Does::Moved | Does::Menu(_) => {}
            Does::Show(at) => self.open_at(&at, false, cx),
            Does::Toggle(at) | Does::Space(at) => self.open_at(&at, true, cx),
            Does::Fold(path, close) => self.fold(path, close, cx),
        }
        self.reveal();
        cx.stop_propagation();
        cx.notify();
    }

    fn open_at(&mut self, at: &Cursor, toggles: bool, cx: &mut Context<Self>) {
        let Key::File(path) = &at.key else { return };
        let file = Some(path.clone()).filter(|path| !toggles || self.open.as_ref() != Some(path));
        self.repo.update(cx, |repo, cx| repo.open_commit_file(file, cx));
    }

    fn fold(&mut self, path: String, close: bool, cx: &mut Context<Self>) {
        if close {
            self.closed.insert(path);
        } else {
            self.closed.remove(&path);
        }
        self.files.close(&self.closed);
        self.hand.at = self.hand.at.as_ref().and_then(|at| self.files.after_closing(at));
        self.has_lines(cx);
    }

    fn go_to(&mut self, oid: &str, cx: &mut Context<Self>) {
        self.repo.update(cx, |repo, cx| repo.go_to_commit(oid, cx));
    }

    // ---- drawing ----

    fn item(&mut self, item: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let bar = self.has_bar;
        let line = match item.checked_sub(1) {
            None => Some(self.about(cx).into_any_element()),
            Some(line) => self.line(line, window, cx),
        };
        let line = line.unwrap_or_else(|| div().h(px(12.)).into_any_element());
        div().w_full().when(bar, |this| this.pr(SCROLLBAR)).child(line).into_any_element()
    }

    /// What is above the files.
    fn about(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let row = self.row.as_ref();
        let subject = row.map_or("", |row| &row.subject);
        let (summary, description) = match &self.message {
            Some(message) => (message.summary.as_str(), message.description.as_str()),
            None => (subject, ""),
        };
        let message = div()
            .px(px(14.))
            .pt(px(10.))
            .child(
                div()
                    .text_size(tokens.text_lg)
                    .font_weight(tokens.medium)
                    .child(SelectableText::new("subject", summary.to_owned()).document_order(0)),
            )
            .when(!description.is_empty(), |this| {
                this.child(
                    div()
                        .mt(px(8.))
                        .text_size(tokens.text_md)
                        .text_color(tokens.fg_dim)
                        .child(SelectableText::new("body", description.to_owned()).document_order(1)),
                )
            });
        let name = row.map_or("", |row| row.author_name.trim());
        let initial =
            name.chars().next().map_or_else(|| "?".to_owned(), |first| first.to_uppercase().to_string());
        let authored = row.map(|row| {
            let when = dates::when(row.author_time, cx);
            SharedString::from(format!("{} {when}", cx.t("tabs.commits.authored")))
        });
        let author = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .pt(px(10.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(40.))
                    .rounded_full()
                    .bg(tokens.ref_chip)
                    .text_color(tokens.accent)
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(initial),
            )
            .child(
                div()
                    .min_w_0()
                    .text_size(tokens.text_md)
                    .child(SelectableText::new("author", name.to_owned()).document_order(2)),
            )
            .children(authored.map(|authored| {
                div()
                    .flex_none()
                    .text_size(tokens.text_sm)
                    .text_color(tokens.fg_dim)
                    .whitespace_nowrap()
                    .child(SelectableText::new("authored", authored).document_order(3))
            }));
        let parent = |oid: &String| {
            let to = oid.clone();
            let short = oid.get(..7).unwrap_or(oid).to_owned();
            let go = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| this.go_to(&to, cx));
            let button = Compact::new(SharedString::from(oid.clone()), short, (7., 1.)).link();
            mono(div(), cx).child(button.tooltip(oid.clone()).on_click(go))
        };
        let parents: Vec<_> = row.map(|row| row.parents.iter().map(parent).collect()).unwrap_or_default();
        let counts = match &self.known {
            Known::Reading => cx.t("common.loading"),
            Known::Files(_, counts) => counts.clone(),
            Known::Not(error) => error.clone(),
        };
        div()
            .child(message)
            .child(author)
            .when(!parents.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap(px(6.)).px(px(14.)).pt(px(8.)).children(parents))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .pt(px(10.))
                    .pb(px(4.))
                    .child(
                        div()
                            .id("counts")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(counts.clone())
                            .flex_1()
                            .min_w_0()
                            .text_size(tokens.text_sm)
                            .text_color(tokens.fg_dim)
                            .child(counts),
                    )
                    .child(view_toggle("commit-view", &self.repo, cx)),
            )
    }

    /// None for the room at the end.
    fn line(&self, line: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = self.files.row(0, line)?;
        let in_folders = self.in_folders;
        let active = self.hand.at.as_ref().is_some_and(|at| at.line == line);
        let ringed = active && self.focus.is_focused(window) && is_by_keyboard(cx);
        let marks = Marks { active, ringed, ..Marks::default() };
        let role = if in_folders { Role::TreeItem } else { Role::ListBoxOption };
        let take = cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            this.hand.at = this.files.at(0, line);
            cx.notify();
        });
        let (index, depth) = match row {
            TreeRow::File { index, depth } => (index, depth),
            TreeRow::Folder { path, name, depth, files, collapsed } => {
                let label = SharedString::from(format!("{name}/"));
                let of = path.to_string();
                let fold = cx.listener(move |this, _, _, cx| this.fold(of.clone(), !collapsed, cx));
                return Some(
                    rows::line(path, label, (role, depth), marks, cx)
                        .aria_expanded(!collapsed)
                        .on_mouse_down(MouseButton::Left, take)
                        .on_click(fold)
                        .children(rows::folder(&name, files, collapsed, cx))
                        .into_any_element(),
                );
            }
        };
        let Known::Files(files, _) = &self.known else { return None };
        let (path, letter) = files.0.get(index)?;
        let tokens = tokens(cx);
        let colour = match letter {
            'M' => tokens.amber,
            'A' => tokens.green,
            'D' => tokens.red,
            'R' => tokens.blue,
            _ => tokens.fg_dim,
        };
        let marks = Marks { selected: self.open.as_ref() == Some(path), ..marks };
        let open = cx.listener(move |this, _, _, cx| {
            if let Some(at) = this.files.at(0, line) {
                this.open_at(&at, true, cx);
            }
        });
        let letter = Letter { text: letter.to_string().into(), colour, strong: true, width: 20. };
        let label = format!("{} {path}", letter.text);
        Some(
            rows::line(path.clone().into(), label.into(), (role, depth), marks, cx)
                .tooltip(tooltip(path.clone()))
                .on_mouse_down(MouseButton::Left, take)
                .on_click(open)
                .child(letter.element(cx))
                .child(rows::path(path, in_folders, cx))
                .into_any_element(),
        )
    }
}

impl Render for CommitView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.list.clone();
        let role = if self.in_folders { Role::Tree } else { Role::ListBox };
        div()
            .id("commit-files")
            .test_support()
            .role(role)
            .aria_label(cx.t("tabs.changes.changesSection"))
            .track_focus(&self.focus.clone().tab_stop(self.files.len(0) > 0))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .relative()
            .size_full()
            .child(list(self.list.clone(), cx.processor(Self::item)).size_full())
            .child(room_for_bar(
                self.has_bar,
                move |_, _| now.max_offset_for_scrollbar().y > px(0.),
                |this, bar| this.has_bar = bar,
                cx,
            ))
            .child(Scrollbar::vertical(&self.list))
    }
}
