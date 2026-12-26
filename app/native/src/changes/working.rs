//! The changed files of a repository, those that are not staged above those
//! that are. While some are in conflict, or were until a moment ago, `panel` puts
//! all of them into one list with those on top.

mod panel;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    div, point, prelude::*, px, relative, AnyElement, Context, Entity, FocusHandle, Global, KeyDownEvent,
    KeyUpEvent, MouseButton, MouseDownEvent, Pixels, Point, Role, ScrollHandle, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_git::ops::conflicts::ConflictFile;
use gud_git::ops::SolvedFile;
use gud_git::StatusReport;
use gud_ui_core::changes::{split, to_discard, to_stage, to_unstage, Change, Kind, OpenFile, Side, Split};
use gud_ui_core::menus::{self, Action};
use gud_ui_core::repo::Operation;
use gud_ui_core::Save;
use serde_json::json;

use super::files::{Cursor, Does, Files, Hand, Key, Paths, Pressed, MANY};
use super::rows::{self, Letter, Marks};
use super::Compact;
use crate::app::{actions, flow, RepoState};
use crate::bridge::Epoch;
use crate::memory;
use crate::overlay::{self, Menu};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    caps, is_by_keyboard, tooltip, EmptyState, IconName, PaneSize, PaneSizeEvent, Splitter, TreeRow,
    SCROLLBAR,
};

/// The lists in their order.
const CONFLICTED: usize = 0;
const SOLVED: usize = 1;
const UNSTAGED: usize = 2;
const STAGED: usize = 3;

fn side(list: usize) -> Side {
    if list == UNSTAGED {
        Side::Unstaged
    } else {
        Side::Staged
    }
}

/// Room for the heading and one file.
const LEAST: Pixels = px(58.);
/// Of both lists, with the line between them.
pub const LEAST_BOTH: Pixels = px(2. * 58. + 5.);

/// The files of one list, but for the solved ones.
struct OneSide {
    status: Arc<StatusReport>,
    split: Arc<Split>,
    list: usize,
}

struct SolvedFiles(Arc<Vec<SolvedFile>>);

impl Paths for SolvedFiles {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn path(&self, index: usize) -> &str {
        self.0.get(index).map_or("", |file| &file.path)
    }
}

/// Which entries of the status a list has.
fn places(split: &Split, list: usize) -> &[usize] {
    match list {
        CONFLICTED => &split.conflicted,
        UNSTAGED => &split.unstaged,
        STAGED => &split.staged,
        _ => &[],
    }
}

fn change<'a>(status: &'a StatusReport, split: &Split, list: usize, index: usize) -> Option<Change<'a>> {
    Change::of(status.entries.get(*places(split, list).get(index)?)?)
}

impl Paths for OneSide {
    fn count(&self) -> usize {
        places(&self.split, self.list).len()
    }

    fn path(&self, index: usize) -> &str {
        change(&self.status, &self.split, self.list, index).map_or("", |change| change.path)
    }
}

/// What a status shows. It is made as a whole, elsewhere if that takes long,
/// and then takes the place of the one before.
struct Listing {
    status: Arc<StatusReport>,
    split: Arc<Split>,
    conflicts: Arc<Vec<ConflictFile>>,
    /// Where a file is in these.
    known: HashMap<String, usize>,
    solved: Arc<Vec<SolvedFile>>,
    /// How many files are in neither. One on both sides counts once.
    others: usize,
    files: Files,
    in_folders: bool,
    closed: HashSet<String>,
}

/// What a [`Listing`] is made from.
#[derive(Clone)]
struct Source {
    status: Arc<StatusReport>,
    conflicts: Arc<Vec<ConflictFile>>,
    solved: Arc<Vec<SolvedFile>>,
    in_folders: bool,
}

impl Source {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.status, &other.status)
            && Arc::ptr_eq(&self.conflicts, &other.conflicts)
            && Arc::ptr_eq(&self.solved, &other.solved)
            && self.in_folders == other.in_folders
    }
}

impl Listing {
    fn new(source: Source, split: Arc<Split>, closed: HashSet<String>) -> Self {
        let Source { status, conflicts, solved, in_folders } = source;
        let side = |list| -> Arc<dyn Paths> {
            Arc::new(OneSide { status: status.clone(), split: split.clone(), list })
        };
        let lists =
            vec![side(CONFLICTED), Arc::new(SolvedFiles(solved.clone())), side(UNSTAGED), side(STAGED)];
        let files = Files::new(lists, in_folders, &closed);
        let known = conflicts.iter().enumerate().map(|(at, file)| (file.path.clone(), at)).collect();
        let both = split.unstaged.iter().filter(|at| split.staged.binary_search(at).is_ok()).count();
        let others = split.unstaged.len() + split.staged.len() - both;
        Self { status, split, conflicts, known, solved, others, files, in_folders, closed }
    }

    fn change(&self, list: usize, index: usize) -> Option<Change<'_>> {
        change(&self.status, &self.split, list, index)
    }

    fn at(&self, cursor: &Cursor) -> Option<Change<'_>> {
        match self.files.row(cursor.list, cursor.line)? {
            TreeRow::File { index, .. } => self.change(cursor.list, index),
            TreeRow::Folder { .. } => None,
        }
    }

    /// The files of a list, also when only its heading is shown.
    fn count(&self, list: usize) -> usize {
        if list == SOLVED {
            self.solved.len()
        } else {
            places(&self.split, list).len()
        }
    }

    /// Those of a list, for its buttons.
    fn all(&self, list: usize) -> impl Iterator<Item = Change<'_>> {
        places(&self.split, list).iter().filter_map(|&at| Change::of(self.status.entries.get(at)?))
    }
}

/// How the lists share their room, the same in every repository.
struct Share(Entity<PaneSize>);

impl Global for Share {}

const SHARE: &str = "gg.split.changes";

fn share(cx: &mut gpui::App) -> Entity<PaneSize> {
    if let Some(Share(size)) = cx.try_global::<Share>() {
        return size.clone();
    }
    let remembered = memory::get(SHARE, cx).and_then(|size| size.as_f64()).map(|size| size as f32);
    let size = cx.new(|_| PaneSize::new(crate::ui::Side::Top, remembered, 50., 10., 90.));
    let remember = |_, PaneSizeEvent(size): &PaneSizeEvent, cx: &mut gpui::App| {
        memory::set(Save { key: SHARE.to_owned(), value: json!(size) }, cx);
    };
    cx.subscribe(&size, remember).detach();
    cx.set_global(Share(size.clone()));
    size
}

pub struct ChangesView {
    repo: Entity<RepoState>,
    focus: FocusHandle,
    listing: Option<Listing>,
    /// What [`Self::listing`] was made from, or will be.
    asked: Option<Source>,
    making: Epoch,
    /// Closed folders, in all lists.
    closed: HashSet<String>,
    /// Lists of which only the heading is shown while there are conflicts.
    folded: HashSet<usize>,
    open: Option<OpenFile>,
    /// The file in conflict that is being solved in the middle.
    solving: Option<String>,
    /// Files in conflict, or solved ones, that something is done to.
    busy: HashSet<String>,
    hand: Hand,
    hovered: Option<(usize, usize)>,
    /// Whose menu is open: the list and the path.
    menu_of: Option<(usize, String)>,
    /// These are being staged or unstaged with a key. The next press is meant
    /// for another file.
    leaving: HashSet<(usize, String)>,
    share: Entity<PaneSize>,
    unstaged: UniformListScrollHandle,
    staged: UniformListScrollHandle,
    /// The one list with conflicts in it.
    all: UniformListScrollHandle,
    /// The pane around the lists, which scrolls when it has no room for them.
    /// They are the last thing in it.
    around: ScrollHandle,
    _changes: [Subscription; 4],
}

impl ChangesView {
    pub fn new(
        repo: &Entity<RepoState>,
        around: ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (focus, share) = (cx.focus_handle(), share(cx));
        let changes = [
            cx.observe(repo, |this, _, cx| this.read(cx)),
            cx.observe(&share, |_, _, cx| cx.notify()),
            cx.on_focus(&focus, window, |this, _, cx| this.has_focus(cx)),
            cx.on_blur(&focus, window, |this, _, cx| this.show_waiting(cx)),
        ];
        let mut this = Self {
            repo: repo.clone(),
            focus,
            listing: None,
            asked: None,
            making: Epoch::default(),
            closed: HashSet::new(),
            folded: HashSet::new(),
            open: None,
            solving: None,
            busy: HashSet::new(),
            hand: Hand::default(),
            hovered: None,
            menu_of: None,
            leaving: HashSet::new(),
            share,
            unstaged: UniformListScrollHandle::new(),
            staged: UniformListScrollHandle::new(),
            all: UniformListScrollHandle::new(),
            around,
            _changes: changes,
        };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let (open, solving) = (repo.view().changed_file.clone(), repo.solving().map(str::to_owned));
        let data = repo.data();
        let source = data.status.clone().map(|status| Source {
            status,
            conflicts: data.conflicts.clone(),
            solved: data.solved.clone(),
            in_folders: repo.view().is_tree(),
        });
        if (&self.open, &self.solving) != (&open, &solving) {
            (self.open, self.solving) = (open, solving);
            cx.notify();
        }
        let Some(source) = source else { return };
        if self.asked.as_ref().is_some_and(|asked| asked.is_same(&source)) {
            return;
        }
        self.asked = Some(source.clone());
        let ticket = self.making.next();
        let solved = source.solved.iter().map(|file| &*file.path).collect();
        let files = Arc::new(split(&source.status).without(&source.status, &solved));
        let closed = self.closed.clone();
        if !source.in_folders || files.total <= MANY {
            return self.show(Listing::new(source, files, closed), cx);
        }
        let made = cx.background_executor().spawn(async move { Listing::new(source, files, closed) });
        cx.spawn(async move |this, cx| {
            let listing = made.await;
            let _ = this.update(cx, |this, cx| {
                if ticket.holds() {
                    this.show(listing, cx);
                }
            });
        })
        .detach();
    }

    fn show(&mut self, mut listing: Listing, cx: &mut Context<Self>) {
        if listing.closed != self.closed {
            listing.files.close(&self.closed);
            listing.closed = self.closed.clone();
        }
        if !listing.is_one() {
            self.folded.clear();
        }
        listing.files.fold(&self.folded);
        self.hand.at = self.hand.at.as_ref().and_then(|at| listing.files.follow(at));
        self.listing = Some(listing);
        cx.notify();
    }

    fn scroll(&self, list: usize) -> &UniformListScrollHandle {
        match list {
            _ if self.listing.as_ref().is_some_and(Listing::is_one) => &self.all,
            UNSTAGED => &self.unstaged,
            _ => &self.staged,
        }
    }

    /// Where a line is in what [`Self::scroll`] scrolls.
    fn place(&self, at: &Cursor) -> usize {
        match self.listing.as_ref().filter(|listing| listing.is_one()) {
            Some(listing) => listing.place(at.list, at.line),
            None => at.line,
        }
    }

    // ---- the keyboard ----

    /// It came with Tab: the line it is on has to show.
    fn has_focus(&mut self, cx: &mut Context<Self>) {
        let Some(listing) = &self.listing else { return };
        if self.hand.at.is_none() && is_by_keyboard(cx) {
            let solving = self
                .solving
                .as_ref()
                .and_then(|path| listing.files.find(CONFLICTED, &Key::File(path.clone())));
            let open = solving.or_else(|| {
                let file = self.open.as_ref()?;
                let lists: &[usize] =
                    if file.side == Side::Unstaged { &[UNSTAGED] } else { &[STAGED, SOLVED] };
                lists.iter().find_map(|&list| listing.files.find(list, &Key::File(file.path.clone())))
            });
            self.hand.at = open.or_else(|| listing.files.step(None, super::files::Step::First, 1));
        }
        if is_by_keyboard(cx) {
            self.reveal();
        }
        cx.notify();
    }

    fn reveal(&self) {
        if let Some(at) = &self.hand.at {
            self.scroll(at.list).scroll_to_item(self.place(at), ScrollStrategy::Nearest);
            self.around.scroll_to_bottom();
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
        // The buttons and the splitter in here have keys of their own.
        if !self.focus.is_focused(window) {
            return;
        }
        let (Some(pressed), Some(listing)) = (Pressed::of(event), &self.listing) else { return };
        let list = self.hand.at.as_ref().map_or(UNSTAGED, |at| at.list);
        let page = rows::page(self.scroll(list).0.borrow().base_handle.bounds().size.height);
        let does = self.hand.press(&listing.files, pressed, event.is_held, page);
        match does {
            Does::Nothing | Does::Moved => {}
            Does::Show(at) => self.open_at(&at, false, cx),
            Does::Toggle(at) => self.open_at(&at, true, cx),
            Does::Space(at) => self.move_at(&at, window, cx),
            Does::Fold(path, close) => self.fold(path, close, cx),
            Does::Menu(at) => {
                let bounds = self.scroll(at.list).0.borrow().base_handle.bounds();
                let down = rows::LINE * (self.place(&at) + 1) as f32
                    + self.scroll(at.list).0.borrow().base_handle.offset().y;
                self.open_menu(&at, bounds.origin + point(px(24.), down), window, cx);
            }
        }
        self.reveal();
        cx.stop_propagation();
        cx.notify();
    }

    // ---- what can be done with a file ----

    /// Shows it in the middle. `toggles` gives the graph back when it is there.
    fn open_at(&mut self, at: &Cursor, toggles: bool, cx: &mut Context<Self>) {
        let Key::File(path) = &at.key else { return };
        if at.list == CONFLICTED {
            // It takes the keyboard, so walking past does not open it.
            if toggles {
                let path = Some(path.clone()).filter(|path| self.solving.as_ref() != Some(path));
                self.repo.update(cx, |repo, cx| repo.solve(path, cx));
            }
            return;
        }
        let file = OpenFile { path: path.clone(), side: side(at.list) };
        let is_shown = self.solving.is_none() && self.open.as_ref() == Some(&file);
        let file = Some(file).filter(|_| !toggles || !is_shown);
        self.repo.update(cx, |repo, cx| {
            // It can be the one that is below the conflict.
            repo.solve(None, cx);
            repo.open_changed_file(file, cx);
        });
    }

    fn fold(&mut self, path: String, close: bool, cx: &mut Context<Self>) {
        if close {
            self.closed.insert(path);
        } else {
            self.closed.remove(&path);
        }
        if let Some(listing) = &mut self.listing {
            listing.files.close(&self.closed);
            listing.closed = self.closed.clone();
            self.hand.at = self.hand.at.as_ref().and_then(|at| listing.files.after_closing(at));
        }
        cx.notify();
    }

    /// Stages or unstages the file with a key, and goes on to the next one.
    fn move_at(&mut self, at: &Cursor, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(listing), Key::File(path)) = (&self.listing, &at.key) else { return };
        // What is solved goes back with a button of its own, and into conflict.
        if matches!(at.list, CONFLICTED | SOLVED) {
            return;
        }
        let Some(action) = listing.at(at).and_then(|change| move_one(change, at.list)) else { return };
        let key = (at.list, path.clone());
        if !self.leaving.insert(key.clone()) {
            return;
        }
        let gone =
            |key: &Key| matches!(key, Key::File(path) if self.leaving.contains(&(at.list, path.clone())));
        if let Some(next) = listing.files.neighbour(at, gone) {
            self.hand.at = Some(next);
        }
        let this = cx.weak_entity();
        run(&self.repo, action, window, cx, move |cx| {
            let _ = this.update(cx, |this, _| this.leaving.remove(&key));
        });
    }

    fn open_menu(&mut self, at: &Cursor, place: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(listing), Key::File(path)) = (&self.listing, &at.key) else { return };
        let items = if matches!(at.list, CONFLICTED | SOLVED) {
            self.solving_items(listing, at.list, path, cx)
        } else {
            let Some(change) = listing.at(at) else { return };
            actions::menu_items(&self.repo, menus::change(&change, side(at.list)), cx)
        };
        let of = (at.list, path.clone());
        let this = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            // One that was open before closes now, and tells that first.
            let menu = Menu::new(place, items);
            let mark = |of: Option<(usize, String)>| {
                let this = this.clone();
                move |cx: &mut gpui::App| {
                    let _ = this.update(cx, |this, cx| {
                        this.menu_of = of;
                        cx.notify();
                    });
                }
            };
            let (opened, closed) = (mark(Some(of)), mark(None));
            overlay::open_menu(menu.on_close(move |_, cx| closed(cx)), window, cx);
            opened(cx);
        });
    }

    // ---- drawing ----

    /// What can be done with all files of a list.
    fn head_buttons(&self, listing: &Listing, list: usize, cx: &Context<Self>) -> Vec<Compact> {
        let tokens = tokens(cx);
        let button = |id: &'static str, label: SharedString| {
            Compact::new(id, label, (8., 1.)).size(tokens.text_xs).dim()
        };
        let all = |action: fn(&Listing) -> Option<Action>| {
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                if let Some(action) = this.listing.as_ref().and_then(action) {
                    run(&this.repo, action, window, cx, |_| ());
                }
            })
        };
        match list {
            _ if listing.count(list) == 0 => vec![],
            UNSTAGED => vec![
                button("discard-all", cx.t("tabs.changes.discardAll"))
                    .ghost()
                    .on_click(all(|listing| to_discard(listing.all(UNSTAGED)).map(Action::Discard))),
                button("stage-all", cx.t("tabs.changes.stageAll"))
                    .tooltip(cx.t("tabs.changes.stageAllTitle"))
                    .on_click(all(|listing| to_stage(listing.all(UNSTAGED)).map(Action::Stage))),
            ],
            _ => vec![button("unstage-all", cx.t("tabs.changes.unstageAll"))
                .on_click(all(|listing| to_unstage(listing.all(STAGED)).map(Action::Unstage)))],
        }
    }

    fn head(&self, listing: &Listing, list: usize, cx: &Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let buttons = self.head_buttons(listing, list, cx);
        let text = heading(listing, list, cx);
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(rows::LINE)
            .px(px(12.))
            .py(px(4.))
            .bg(tokens.bg_alt)
            .border_b_1()
            // The line of the splitter is there already.
            .when(list == UNSTAGED, |this| this.border_t_1())
            .border_color(tokens.border)
            .text_color(tokens.fg_dim)
            .child(
                // In a narrow pane the number goes to a second line instead of
                // being cut off.
                div().flex_1().min_w_0().flex().flex_wrap().gap_x(px(3.)).children(
                    match text.rsplit_once(' ') {
                        Some((text, number)) => vec![text, number],
                        None => vec![text.as_ref()],
                    }
                    .into_iter()
                    .map(|part| caps(part.to_owned(), cx)),
                ),
            )
            .children(buttons)
    }

    fn section(&self, listing: &Listing, list: usize, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let name = if list == UNSTAGED { "unstaged" } else { "staged" };
        let lines =
            cx.processor(move |this, range: Range<usize>, window, cx| this.lines(list, range, window, cx));
        let leave = cx.listener(move |this, inside: &bool, _, cx| {
            if !inside && this.hovered.is_some_and(|(of, _)| of == list) {
                this.hovered = None;
                cx.notify();
            }
        });
        div()
            .id(name)
            .role(Role::Group)
            .aria_label(heading(listing, list, cx))
            .on_hover(leave)
            .min_h(LEAST)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.head(listing, list, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        gpui::uniform_list("lines", listing.files.len(list), lines)
                            .size_full()
                            .track_scroll(self.scroll(list)),
                    )
                    .child(Scrollbar::vertical(self.scroll(list))),
            )
    }

    fn lines(
        &mut self,
        list: usize,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(listing) = &self.listing else { return Vec::new() };
        let bar = rows::has_bar(self.scroll(list), listing.files.len(list));
        range
            .filter_map(|line| self.line(listing, list, line, window, cx))
            .map(|line| div().w_full().when(bar, |this| this.pr(SCROLLBAR)).child(line).into_any_element())
            .collect()
    }

    fn line(
        &self,
        listing: &Listing,
        list: usize,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let row = listing.files.row(list, line)?;
        let has_focus = self.focus.is_focused(window);
        let active = self.hand.at.as_ref().is_some_and(|at| at.list == list && at.line == line);
        let marks =
            Marks { selected: false, lit: false, active, ringed: active && has_focus && is_by_keyboard(cx) };
        let take = cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            this.hand.at = this.listing.as_ref().and_then(|listing| listing.files.at(list, line));
            cx.notify();
        });
        let role = if listing.in_folders { Role::TreeItem } else { Role::ListBoxOption };
        let (index, depth) = match row {
            TreeRow::File { index, depth } => (index, depth),
            TreeRow::Folder { path, name, depth, files, collapsed } => {
                let label = SharedString::from(format!("{name}/"));
                let closing = path.to_string();
                let fold = cx.listener(move |this, _, _, cx| this.fold(closing.clone(), !collapsed, cx));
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
        if matches!(list, CONFLICTED | SOLVED) {
            return self.solving_line(listing, (list, line), (role, index, depth), marks, window, cx);
        }
        let change = listing.change(list, index)?;
        let selected = self.is_open(change.path, list);
        let letter = letter(&change, list, cx);
        let label = format!("{} {}", letter.text, change.path);
        let hint =
            change.old_path.map_or_else(|| change.path.to_owned(), |old| format!("{old} → {}", change.path));
        let hovers = cx.listener(hovers(list, line));
        let open = cx.listener(move |this, _, _, cx| {
            if let Some(at) = this.listing.as_ref().and_then(|listing| listing.files.at(list, line)) {
                this.open_at(&at, true, cx);
            }
        });
        let menu = cx.listener(opens_menu(list, line));
        let lit = self.menu_of.as_ref().is_some_and(|(of, path)| *of == list && path == change.path);
        let shows_actions = lit || self.hovered == Some((list, line)) || (active && has_focus);
        let buttons = if shows_actions { self.buttons(change, list, cx) } else { Vec::new() };
        Some(
            rows::line(
                change.path.to_owned().into(),
                label.into(),
                (role, depth),
                Marks { selected, lit, ..marks },
                cx,
            )
            .tooltip(tooltip(hint))
            .on_hover(hovers)
            .on_mouse_down(MouseButton::Left, take)
            .on_mouse_down(MouseButton::Right, menu)
            .on_click(open)
            .child(letter.element(cx))
            .child(rows::path(change.path, listing.in_folders, cx))
            .when(!buttons.is_empty(), |this| {
                this.child(div().flex_none().flex().items_center().gap(px(2.)).children(buttons))
            })
            .into_any_element(),
        )
    }

    /// Whether the middle shows this side of the file.
    fn is_open(&self, path: &str, list: usize) -> bool {
        let open = self.open.as_ref().filter(|_| self.solving.is_none());
        open.is_some_and(|open| open.path == path && open.side == side(list))
    }

    fn buttons(&self, change: Change, list: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let discard = cx.t("menu.discardFile");
        let (stage, unstage) = (cx.t("tabs.changes.stage"), cx.t("tabs.changes.unstage"));
        let mut button = |icon, label, action: Option<Action>| {
            let (repo, action) = (self.repo.clone(), action?);
            let act = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                run(&repo, action.clone(), window, cx, |_| ());
            };
            Some(rows::action(icon, label, act, cx).into_any_element())
        };
        let buttons = if list == UNSTAGED {
            [
                button(IconName::Trash, discard, to_discard([change]).map(Action::Discard)),
                button(IconName::Plus, stage, move_one(change, list)),
            ]
        } else {
            [None, button(IconName::Minus, unstage, move_one(change, list))]
        };
        buttons.into_iter().flatten().collect()
    }
}

fn hovers(
    list: usize,
    line: usize,
) -> impl Fn(&mut ChangesView, &bool, &mut Window, &mut Context<ChangesView>) {
    move |this, inside, _, cx| {
        if *inside {
            this.hovered = Some((list, line));
        } else if this.hovered == Some((list, line)) {
            this.hovered = None;
        }
        cx.notify();
    }
}

fn opens_menu(
    list: usize,
    line: usize,
) -> impl Fn(&mut ChangesView, &MouseDownEvent, &mut Window, &mut Context<ChangesView>) {
    move |this, event, window, cx| {
        if let Some(at) = this.listing.as_ref().and_then(|listing| listing.files.at(list, line)) {
            this.open_menu(&at, event.position, window, cx);
        }
    }
}

fn move_one(change: Change, list: usize) -> Option<Action> {
    if list == UNSTAGED {
        to_stage([change]).map(Action::Stage)
    } else {
        to_unstage([change]).map(Action::Unstage)
    }
}

/// Does it, and says so when it is over. What can be lost is asked first.
fn run(
    repo: &Entity<RepoState>,
    action: Action,
    window: &mut Window,
    cx: &mut gpui::App,
    done: impl FnOnce(&mut gpui::App) + 'static,
) {
    let (operation, paths) = match action {
        Action::Stage(paths) => (Operation::Stage, paths),
        Action::Unstage(paths) => (Operation::Unstage, paths),
        action => return actions::perform(repo, action, window, cx),
    };
    flow::start(repo, window, cx, async move |flow| {
        let stages = operation == Operation::Stage;
        let work = move |core: gud_app::Core, path| async move {
            match stages {
                true => core.stage_files(path, paths).await,
                false => core.unstage_files(path, paths).await,
            }
        };
        let ended = flow.run(operation, work).await;
        flow.say(ended, None);
        flow.with(done);
    });
}

fn heading(listing: &Listing, list: usize, cx: &gpui::App) -> SharedString {
    let n = listing.count(list);
    let texts = texts(cx);
    match list {
        CONFLICTED => texts.with("conflicts.conflicted", &[("n", &n)]),
        SOLVED => texts.with("conflicts.resolved", &[("n", &n)]),
        UNSTAGED => texts.with("tabs.changes.unstagedFiles", &[("n", &n)]),
        _ => texts.with("tabs.changes.stagedFiles", &[("n", &n)]),
    }
    .into()
}

fn letter(change: &Change, list: usize, cx: &gpui::App) -> Letter {
    let tokens = tokens(cx);
    let colour = match change.kind {
        Kind::Untracked => tokens.green,
        Kind::Modified => tokens.amber,
        Kind::Renamed => tokens.blue,
        Kind::Conflicted => tokens.red,
    };
    Letter {
        text: change.letter(side(list)).to_string().into(),
        colour,
        strong: change.kind == Kind::Conflicted,
        width: 14.,
    }
}

impl Render for ChangesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty =
            self.listing.as_ref().is_some_and(|listing| listing.split.total == 0 && !listing.is_one());
        let (in_folders, has_files) = (
            self.listing.as_ref().is_some_and(|listing| listing.in_folders),
            self.listing.is_some() && !is_empty,
        );
        let content = div()
            .id("changes")
            .test_support()
            .role(if in_folders { Role::Tree } else { Role::ListBox })
            .aria_label(cx.t("tabs.changes.changesSection"))
            // It keeps the focus also while there is nothing to see: the next
            // change may be there in a moment.
            .track_focus(&self.focus.clone().tab_stop(has_files))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .size_full()
            .relative()
            .flex()
            .flex_col();
        let Some(listing) = &self.listing else { return content };
        if is_empty {
            return content.child(
                EmptyState::new(IconName::Check, cx.t("empty.changesTitle"))
                    .hint(cx.t("empty.changesHint"))
                    .compact(),
            );
        }
        if listing.is_one() {
            return content.child(self.one_list(listing, cx));
        }
        let share = self.share.read(cx).size() / 100.;
        let above =
            self.section(listing, UNSTAGED, cx).flex_grow(0.).flex_shrink(1.).flex_basis(relative(share));
        let below = self.section(listing, STAGED, cx).flex_1();
        content
            .child(PaneSize::measure_whole(&self.share))
            .child(above.relative().child(PaneSize::measure(&self.share)))
            .child(Splitter::new("share", cx.t("tabs.changes.resizeLists"), &self.share))
            .child(below)
    }
}
