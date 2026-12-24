//! Branches, remotes, stashes and what else a repository has, besides its
//! history and its changes. Selecting a line shows it in the graph; activating
//! it acts on it.

mod column;
mod line;
mod rows;

use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{
    actions, div, prelude::*, px, App, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding,
    KeyDownEvent, Pixels, Point, Role, Subscription, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_git::{BranchInfo, SubmoduleState};
use gud_ui_core::menus::{self, Action, Entry};
use gud_ui_core::Save;
use serde_json::Value;

use self::column::{column, ColumnState};
use self::rows::{folder_key, looked_for, remote_key, Key, Look, Row, Section};
use crate::app::{actions as act, tell, AppModel, Data, RepoEvent, RepoState};
use crate::bridge::Epoch;
use crate::memory;
use crate::overlay::{self, Menu};
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{tooltip, FieldEvent, Icon, IconName, Press, TextField};

actions!(sidebar, [Filter, LeaveFilter, ToLines]);

const FILTER: &str = "SidebarFilter";

/// Before the first window: the keys of this folder.
pub fn init(cx: &mut App) {
    let field = format!("{FILTER} > Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-alt-f", Filter, Some("Workspace")),
        KeyBinding::new("escape", LeaveFilter, Some(&field)),
        KeyBinding::new("down", ToLines, Some(&field)),
    ]);
    cx.on_action(|_: &Filter, cx| {
        if let Some(repo) = AppModel::get(cx).read(cx).active().cloned() {
            repo.update(cx, |_, cx| cx.emit(RepoEvent::Filter));
        }
    });
}

/// What is known about the servers a repository belongs to.
#[derive(Clone, Default, PartialEq, Eq)]
struct Servers {
    /// Where its origin is, by the name the core has for it.
    host: Option<String>,
    jira: bool,
    trello: bool,
}

pub struct SidebarView {
    repo: Entity<RepoState>,
    /// The path the folds were read for.
    path: String,
    filter: Entity<TextField>,
    /// What was typed into it, as it is compared.
    looked_for: String,
    /// The lists the lines were made of.
    data: Data,
    hidden: Vec<String>,
    /// None until the core has said.
    servers: Option<Servers>,
    /// The latest question for them is the one that counts.
    servers_asked: Epoch,
    /// The sections that are open, and the folders that are closed.
    open: BTreeSet<String>,
    closed: BTreeSet<String>,
    rows: Vec<Row>,
    column: ColumnState,
    /// The lines have the focus together. One of them is where the keyboard is.
    focus: FocusHandle,
    cursor: (usize, Option<Key>),
    /// The line whose menu is open.
    menu: Option<Key>,
    _changes: [Subscription; 3],
}

fn same<T>(one: &Option<Arc<T>>, other: &Option<Arc<T>>) -> bool {
    one.as_ref().map(Arc::as_ptr) == other.as_ref().map(Arc::as_ptr)
}

fn names(value: Option<Value>) -> Option<BTreeSet<String>> {
    let list = value?;
    Some(list.as_array()?.iter().filter_map(|name| name.as_str().map(str::to_owned)).collect())
}

fn sections_key(path: &str) -> String {
    format!("gg.sections.{path}")
}

fn folders_key(path: &str) -> String {
    format!("gg.folders.{path}")
}

/// What was open and closed the last time. A new repository starts as all did
/// before each had its own.
fn folds(path: &str, cx: &App) -> (BTreeSet<String>, BTreeSet<String>) {
    let open = names(memory::get(&sections_key(path), cx)).or_else(|| names(memory::get("gg.sections", cx)));
    let first = || ["branches", "remote", "stashes"].map(str::to_owned).into();
    (open.unwrap_or_else(first), names(memory::get(&folders_key(path), cx)).unwrap_or_default())
}

fn is_same_path(one: &str, other: &str) -> bool {
    let plain = |path: &str| path.replace('\\', "/").trim_end_matches('/').to_lowercase();
    plain(one) == plain(other)
}

impl SidebarView {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let label = cx.t("sidebar.filterPlaceholder");
        let filter = cx.new(|cx| {
            TextField::new(label.clone(), window, cx).placeholder(label, window, cx).room(26., 26.)
        });
        let changes = [
            cx.observe(repo, |this, _, cx| this.follow(cx)),
            cx.subscribe_in(repo, window, |this, _, event, window, cx| {
                if *event == RepoEvent::Filter {
                    this.filter.update(cx, |filter, cx| {
                        filter.focus_handle(cx).focus(window, cx);
                        filter.select_all(window, cx);
                    });
                }
            }),
            cx.subscribe(&filter, |this, filter, event, cx| {
                if *event == FieldEvent::Change {
                    this.looked_for = looked_for(&filter.read(cx).text(cx));
                    this.fill(cx);
                    this.column.put(0, 0.);
                }
            }),
        ];
        let path = repo.read(cx).path().to_owned();
        let (open, closed) = folds(&path, cx);
        let mut this = Self {
            repo: repo.clone(),
            path,
            filter,
            looked_for: String::new(),
            data: Data::default(),
            hidden: Vec::new(),
            servers: None,
            servers_asked: Epoch::default(),
            open,
            closed,
            rows: Vec::new(),
            column: ColumnState::default(),
            focus: cx.focus_handle(),
            cursor: (0, None),
            menu: None,
            _changes: changes,
        };
        this.fill(cx);
        this.follow(cx);
        this
    }

    // ---- what there is ----

    /// Takes over what changed in the repository. Most of its changes are none
    /// for the sidebar.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let (new, old) = (repo.data(), &self.data);
        let is_same = same(&new.branches, &old.branches)
            && same(&new.remotes, &old.remotes)
            && same(&new.remote_branches, &old.remote_branches)
            && same(&new.stashes, &old.stashes)
            && same(&new.tags, &old.tags)
            && same(&new.worktrees, &old.worktrees)
            && same(&new.submodules, &old.submodules);
        let has_changes = |data: &Data| data.status.as_ref().is_some_and(|status| !status.entries.is_empty());
        let is_new = !is_same || repo.path() != self.path;
        if !is_new && has_changes(new) == has_changes(old) && repo.view().hidden() == self.hidden {
            return;
        }
        let ask = !same(&new.remotes, &old.remotes);
        let first = self.first_in_view();
        // Not the graph: it is long, and nobody else needs an old one.
        self.data = Data { graph: None, ..new.clone() };
        self.hidden = repo.view().hidden().to_vec();
        if repo.path() != self.path {
            self.path = repo.path().to_owned();
            (self.open, self.closed) = folds(&self.path, cx);
        }
        if is_new {
            self.fill_around(first);
        }
        if ask {
            self.ask_servers(cx);
        }
        cx.notify();
    }

    /// Reads settings and the address of the origin; asks no server.
    fn ask_servers(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let ticket = self.servers_asked.next().and_also(repo.ticket());
        let (bridge, path) = (repo.bridge().clone(), self.path.clone());
        let work = |core: gud_app::Core| async move {
            let host = core.integrations_status(path).await.ok().and_then(|status| status.provider);
            Ok(Servers { host, jira: core.jira_token_status(), trello: core.trello_token_status() })
        };
        let done = |this: &mut Self, servers: Result<Servers, String>, cx: &mut Context<Self>| {
            let servers = servers.ok();
            if servers.is_some() && servers != this.servers {
                this.servers = servers;
                this.fill(cx);
            }
        };
        bridge.call(ticket, work, done, cx);
    }

    /// Makes the lines again. What was in view stays where it is.
    fn fill(&mut self, cx: &mut Context<Self>) {
        self.fill_around(self.first_in_view());
        cx.notify();
    }

    fn first_in_view(&self) -> Option<(Key, f64)> {
        self.column.in_view().find_map(|line| {
            let key = self.rows.get(line)?.key(&self.data)?;
            Some((key, self.column.place(line)))
        })
    }

    /// The same, with this line `y` below the upper edge.
    fn fill_around(&mut self, fixed: Option<(Key, f64)>) {
        let mut sections = vec![Section::Pulls];
        let servers = self.servers.as_ref();
        if servers.and_then(|servers| servers.host.as_deref()).is_some_and(|host| host != "bitbucket") {
            sections.push(Section::Issues);
        }
        let (jira, trello) = servers.map_or((false, false), |servers| (servers.jira, servers.trello));
        sections.extend(jira.then_some(Section::Jira));
        sections.extend(trello.then_some(Section::Trello));
        let look = Look {
            data: &self.data,
            filter: &self.looked_for,
            open: &self.open,
            closed: &self.closed,
            servers: &sections,
            connect: servers.is_some() && !jira && !trello,
        };
        self.rows = look.rows();
        self.column.set_lines(self.rows.iter().map(line::height).collect());
        if let Some((line, y)) = fixed.and_then(|(key, y)| Some((self.find(&key)?, y))) {
            self.column.put(line, y);
        }
        let (at, key) = &self.cursor;
        let at = key.as_ref().and_then(|key| self.find(key)).unwrap_or(*at);
        self.set_cursor(at);
    }

    fn find(&self, key: &Key) -> Option<usize> {
        self.rows.iter().position(|row| row.is(key, &self.data))
    }

    fn is_filtered(&self) -> bool {
        !self.looked_for.is_empty()
    }

    // ---- the keyboard's line ----

    /// The next line the keyboard can be in, from `at` on.
    fn stop(&self, at: usize, back: bool) -> Option<usize> {
        let is_stop = |line: &usize| self.rows.get(*line).is_some_and(Row::is_stop);
        if back {
            (0..self.rows.len().min(at + 1)).rev().find(is_stop)
        } else {
            (at..self.rows.len()).find(is_stop)
        }
    }

    fn set_cursor(&mut self, at: usize) {
        let at = at.min(self.rows.len().saturating_sub(1));
        let at = self.stop(at, true).or_else(|| self.stop(at, false)).unwrap_or(0);
        self.cursor = (at, self.rows.get(at).and_then(|row| row.key(&self.data)));
    }

    /// The mouse was pressed in a line, which is in view then. The focus comes
    /// at the same moment, and marks the line.
    fn press(&mut self, at: usize, cx: &mut Context<Self>) {
        self.set_cursor(at);
        cx.notify();
    }

    fn go(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        if let Some(at) = at {
            self.set_cursor(at);
            self.column.reveal(self.cursor.0);
            cx.notify();
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = event.keystroke.modifiers;
        let (at, last) = (self.cursor.0, self.rows.len().saturating_sub(1));
        let Some(row) = self.rows.get(at).cloned() else { return };
        // A button in the line does with Enter what it does.
        let is_line = self.focus.is_focused(window);
        let key = event.keystroke.key.as_str();
        if key == "menu" || (key == "f10" && held.shift && !held.control && !held.alt) {
            if Self::has_menu(&row) {
                // It may have been scrolled away.
                self.column.reveal(at);
                self.open_menu(at, MenuAt::Below(self.column.bounds(at)), window, cx);
            }
        } else if held.modified() {
            return;
        } else {
            let page = (self.column.in_view().len()).saturating_sub(3).max(1);
            let opens = row.open().filter(|_| !self.is_filtered());
            match key {
                "down" => self.go(self.stop(at + 1, false), cx),
                "up" => self.go(at.checked_sub(1).and_then(|at| self.stop(at, true)), cx),
                "pagedown" => self.go(self.stop((at + page).min(last), true), cx),
                "pageup" => self.go(self.stop(at.saturating_sub(page), false), cx),
                "home" => self.go(self.stop(0, false), cx),
                "end" => self.go(self.stop(last, true), cx),
                "right" if opens == Some(false) => self.toggle(at, cx),
                "right" => {
                    let next = self.stop(at + 1, false);
                    let is_inside =
                        |line: &usize| self.rows.get(*line).is_some_and(|other| other.level() > row.level());
                    self.go(next.filter(is_inside), cx);
                }
                "left" if opens == Some(true) => self.toggle(at, cx),
                "left" => {
                    let mut before = self.rows.get(..at).unwrap_or_default().iter();
                    self.go(before.rposition(|other| other.is_stop() && other.level() < row.level()), cx);
                }
                "enter" if is_line && row.open().is_some() => self.toggle(at, cx),
                "enter" if is_line => self.activate(at, window, cx),
                "space" if is_line && row.open().is_some() => self.toggle(at, cx),
                "space" if is_line => self.select(at, cx),
                _ => return,
            }
            if is_line || !matches!(key, "enter" | "space") {
                self.focus.focus(window, cx);
            }
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    fn on_click(&mut self, at: usize, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.press(at, cx);
        if self.rows.get(at).is_some_and(|row| row.open().is_some()) {
            // Also the second of two quick ones: each opens or closes.
            return self.toggle(at, cx);
        }
        match clicks {
            1 => self.select(at, cx),
            2 => self.activate(at, window, cx),
            _ => {}
        }
    }

    // ---- what a line does ----

    fn toggle(&mut self, at: usize, cx: &mut Context<Self>) {
        // While something is looked for, all that is found shows.
        if self.is_filtered() {
            return;
        }
        let Some(row) = self.rows.get(at) else { return };
        let (names, name, key) = match row {
            Row::Head { section, .. } => (&mut self.open, section.id().to_owned(), sections_key(&self.path)),
            Row::Remote { name, .. } => (&mut self.closed, remote_key(name), folders_key(&self.path)),
            Row::Folder { remote, path, .. } => {
                let name = folder_key(remote.as_ref().map(|name| name.as_str()), path);
                (&mut self.closed, name, folders_key(&self.path))
            }
            _ => return,
        };
        if !names.remove(&name) {
            names.insert(name);
        }
        let value = names.iter().cloned().collect::<Value>();
        let fixed = row.key(&self.data).map(|key| (key, self.column.y(at)));
        memory::set(Save { key, value }, cx);
        self.fill_around(fixed);
        cx.notify();
    }

    /// Shows it in the graph.
    fn select(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(Row::Item { section, index, .. }) = self.rows.get(at) else { return };
        let data = &self.data;
        let oid = match section {
            Section::Branches => data.branches.as_ref().and_then(|list| Some(list.get(*index)?.oid.clone())),
            Section::Remotes => {
                data.remote_branches.as_ref().and_then(|list| Some(list.get(*index)?.oid.clone()))
            }
            Section::Tags => data.tags.as_ref().and_then(|list| {
                let tag = list.get(*index)?;
                // A tag with a message is an object of its own. Which commit it
                // is at is known to the graph.
                let graph = self.repo.read(cx).data().graph.as_ref();
                let is_at = |row: &&gud_git::GraphRow| {
                    row.refs.iter().any(|other| other.kind == "tag" && other.name == tag.name)
                };
                let row = graph.and_then(|graph| graph.rows.iter().find(is_at));
                Some(row.map_or(&tag.oid, |row| &row.oid).clone())
            }),
            _ => None,
        };
        let Some(oid) = oid else { return };
        if !self.repo.update(cx, |repo, cx| repo.go_to_commit(&oid, cx)) {
            tell(cx.t("sidebar.outsideGraph"), cx);
        }
    }

    fn activate(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Row::Item { section, index, .. }) = self.rows.get(at) else { return };
        if let Some(action) = self.activation(*section, *index) {
            let repo = self.repo.clone();
            window.defer(cx, move |window, cx| act::perform(&repo, action, window, cx));
        }
    }

    fn activation(&self, section: Section, index: usize) -> Option<Action> {
        let data = &self.data;
        Some(match section {
            Section::Branches => {
                let branch = data.branches.as_ref()?.get(index).filter(|branch| !branch.is_current)?;
                Action::Checkout(branch.name.clone())
            }
            Section::Remotes => {
                let branch = data.remote_branches.as_ref()?.get(index)?;
                Action::CheckoutRemote { remote: branch.remote.clone(), name: branch.name.clone() }
            }
            Section::Tags => Action::Checkout(data.tags.as_ref()?.get(index)?.name.clone()),
            Section::Worktrees => Action::OpenWorktree(data.worktrees.as_ref()?.get(index)?.path.clone()),
            Section::Submodules => {
                let submodule = data.submodules.as_ref()?.get(index)?;
                let download = matches!(submodule.state, SubmoduleState::Uninitialized);
                Action::OpenSubmodule { path: submodule.path.clone(), download }
            }
            _ => return None,
        })
    }

    /// Whether [`Self::entries`] has some.
    fn has_menu(row: &Row) -> bool {
        match row {
            Row::Remote { index, .. } => index.is_some(),
            Row::Folder { remote, .. } => remote.is_none(),
            Row::Item { .. } => true,
            _ => false,
        }
    }

    fn entries(&self, row: &Row, cx: &App) -> Option<Vec<Entry>> {
        let (data, facts) = (&self.data, self.repo.read(cx).facts());
        Some(match row {
            Row::Remote { index, .. } => menus::remote(data.remotes.as_ref()?.get((*index)?)?),
            Row::Folder { remote: None, path, .. } => {
                // All of them, also while a filter shows only some.
                let is_in = |branch: &&BranchInfo| {
                    branch.name.strip_prefix(path.as_str()).is_some_and(|rest| rest.starts_with('/'))
                };
                menus::folder(&facts, &data.branches.as_ref()?.iter().filter(is_in).collect::<Vec<_>>())
            }
            Row::Item { section, index, .. } => match section {
                Section::Branches => menus::branch(&facts, data.branches.as_ref()?.get(*index)?),
                Section::Remotes => menus::remote_branch(&facts, data.remote_branches.as_ref()?.get(*index)?),
                Section::Stashes => menus::stash(data.stashes.as_ref()?.get(*index)?),
                Section::Tags => menus::tag(&facts, data.tags.as_ref()?.get(*index)?),
                Section::Worktrees => menus::worktree(data.worktrees.as_ref()?.get(*index)?),
                Section::Submodules => menus::submodule(data.submodules.as_ref()?.get(*index)?),
                _ => return None,
            },
            _ => return None,
        })
    }

    fn open_menu(&mut self, at: usize, place: MenuAt, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(at) else { return };
        let Some(entries) = self.entries(row, cx) else { return };
        let key = row.key(&self.data);
        let is_again = matches!(place, MenuAt::Button(_)) && key.is_some() && self.menu == key;
        self.focus.focus(window, cx);
        self.set_cursor(at);
        if is_again {
            return overlay::close_menu_later(window, cx);
        }
        self.menu = key.clone();
        cx.notify();
        let (repo, this) = (self.repo.clone(), cx.weak_entity());
        let closed = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                // Another one may be open already.
                if this.menu == key {
                    this.menu = None;
                    cx.notify();
                }
            });
        };
        window.defer(cx, move |window, cx| {
            let items = act::menu_items(&repo, entries, cx);
            match place {
                MenuAt::Mouse(at) => {
                    overlay::open_menu(Menu::new(at, items).on_close(closed), window, cx);
                }
                MenuAt::Below(anchor) | MenuAt::Button(anchor) => {
                    act::open_menu_below(anchor, items, closed, window, cx);
                }
            }
        });
    }

    // ---- the filter ----

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |filter, cx| filter.set_text("", window, cx));
        if self.is_filtered() {
            self.looked_for.clear();
            self.fill(cx);
        }
    }

    fn filter_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let clear = (!self.filter.read(cx).text(cx).is_empty()).then(|| {
            let mut press = Press::new("clear-filter", cx.t("sidebar.clearFilter"));
            press.tooltip = Some(cx.t("sidebar.clearFilter"));
            press.on_click = Some(Box::new(cx.listener(|this, _, window, cx| {
                this.clear(window, cx);
                this.filter.focus_handle(cx).focus(window, cx);
            })));
            let button = line::small_button(press, IconName::Cross, 22., window, cx);
            div().absolute().right(px(12.)).child(button)
        });
        let focused = self.filter.focus_handle(cx).is_focused(window);
        div()
            .key_context(FILTER)
            .on_action(cx.listener(|this, _: &LeaveFilter, window, cx| {
                this.clear(window, cx);
                this.focus.focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToLines, window, cx| {
                this.focus.focus(window, cx);
                this.go(this.stop(0, false), cx);
            }))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .px(px(10.))
            .py(px(8.))
            .border_b_1()
            .border_color(tokens.border)
            .child(
                div()
                    .id("filter")
                    .w_full()
                    // Whoever types knows already, and it would cover the lines.
                    .when(!focused, |this| this.tooltip(tooltip("Ctrl+Alt+F")))
                    .child(self.filter.clone()),
            )
            .child(
                div()
                    .absolute()
                    .left(px(18.))
                    .child(Icon::new(IconName::Search).size(px(13.)).colour(tokens.fg_dim)),
            )
            .children(clear)
    }
}

/// Where a menu opens.
#[derive(Clone, Copy)]
enum MenuAt {
    Mouse(Point<Pixels>),
    Below(Bounds<Pixels>),
    /// Of a button, which also closes it.
    Button(Bounds<Pixels>),
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = cx.t("sidebar.label");
        let lines = column("lines", &self.column, cx.processor(Self::line));
        div()
            .id("sidebar")
            .role(Role::Complementary)
            .aria_label(label.clone())
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens(cx).bg_alt)
            .child(self.filter_bar(window, cx))
            .child(
                div()
                    .id("sidebar-sections")
                    .test_support()
                    .role(Role::Tree)
                    .aria_label(label)
                    .track_focus(&self.focus.clone().tab_stop(true))
                    .on_key_down(cx.listener(Self::on_key))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(lines)
                    .child(Scrollbar::vertical(self.column.scroll())),
            )
    }
}
