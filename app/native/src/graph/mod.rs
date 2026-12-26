//! The commits with their lanes. It stays while a file covers it, so that it is
//! where it was afterwards.
//!
//! The list is one element that draws all rows by itself (`list`): what a frame
//! costs depends on how much is visible, never on how long the history is. What
//! can be seen is worked out before it is drawn (`frame`), so that tests and the
//! mouse see the same as the user.

mod drag;
mod find;
mod frame;
mod header;
mod list;
#[cfg(test)]
mod made_up;
mod rows;
mod scroll;
mod told;

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    div, point, prelude::*, px, size, AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, Pixels, Point, Role, ScrollEvent, SharedString, Subscription, Task, Window,
};
use gpui_base::TestSupportExt as _;
use gud_git::ops::graph::GraphRow;
use gud_git::RemoteBranchInfo;
use gud_graph::geometry::{
    fit_columns, fit_lanes, max_pan, rows_reached, visible_rows, wanted_width, Scale, ROW_HEIGHT,
};
use gud_graph::model::RefKind;
use gud_graph::paint::{band, View};
use gud_graph::{GraphModel, Oid};
use gud_ui_core::links::split_remote_ref;
use gud_ui_core::menus::{self, Action};

use self::find::Find;
use self::frame::Pictures;
pub use self::frame::{Frame, Part, Under};
use self::header::Header;
pub use self::rows::Row;
use self::rows::{RowTexts, Shape, Shaper};
use self::scroll::{wheel, Extent, Scroll};
use crate::app::actions::{open_menu, perform};
use crate::app::{now, settings, AppModel, DraggedRef, Grip, RepoEvent, RepoState};
use crate::texts::{texts, Translate as _};
use crate::ui::pictures::{self, PictureOf, Pictures as People};
use crate::ui::{steady, tooltip, EmptyState, IconName, SCROLLBAR};

/// So long after the last movement the list counts as standing still.
const AT_REST: Duration = Duration::from_millis(100);

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

/// What it needs of the repository. When something else changes there, nothing
/// is drawn here.
#[derive(Clone, Default)]
struct Shown {
    model: Arc<GraphModel>,
    /// How many files are changed.
    changes: usize,
    /// How many of them are in conflict.
    conflicts: usize,
    /// None stands for the changes.
    selected: Option<Oid>,
    is_reading: bool,
    is_growing: bool,
}

impl Shown {
    fn of(repo: &RepoState) -> Self {
        Self {
            model: repo.data().history.clone().unwrap_or_default(),
            changes: repo.data().status.as_ref().map_or(0, |status| status.entries.len()),
            conflicts: repo.data().conflicts.len(),
            selected: repo.view().commit().and_then(Oid::from_hex),
            is_reading: repo.is_reading_history(),
            is_growing: repo.is_loading_more(),
        }
    }

    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.model, &other.model)
            && (self.changes, self.conflicts, self.selected)
                == (other.changes, other.conflicts, other.selected)
            && (self.is_reading, self.is_growing) == (other.is_reading, other.is_growing)
    }

    /// Rows above the first commit.
    fn offset(&self) -> u32 {
        u32::from(self.changes > 0)
    }

    fn index(&self, row: Row) -> u32 {
        match row {
            Row::Changes => 0,
            Row::Commit(row) => row + self.offset(),
        }
    }

    fn row_at(&self, index: u32) -> Row {
        index.checked_sub(self.offset()).map_or(Row::Changes, Row::Commit)
    }

    fn selected_row(&self) -> Option<Row> {
        match &self.selected {
            None => (self.changes > 0).then_some(Row::Changes),
            Some(oid) => self.model.row_of(oid).map(Row::Commit),
        }
    }

    /// The commit of a row, or None for the changes.
    fn oid(&self, row: Row) -> Option<Oid> {
        match row {
            Row::Changes => None,
            Row::Commit(row) => self.model.oid(row),
        }
    }
}

/// A label that can be dragged, and where it is.
type Label = (Grip, Bounds<Pixels>);

pub struct GraphView {
    repo: Entity<RepoState>,
    focus: FocusHandle,
    shown: Shown,
    /// The selected row, as long as it is there.
    selected: Option<Row>,
    /// How many commits there will be at the least, while they are still read.
    expected: u32,
    scroll: Scroll,
    pan: f64,
    /// The number of commits down to the lowest that was ever in view. The
    /// lanes of so many have to fit.
    reached: u32,
    /// A commit to scroll to as soon as it is there and the list is visible.
    reveal: Option<Oid>,
    /// So many commits were there when more of them were asked for.
    asked_at: Option<u32>,
    header: Header,
    texts: RowTexts,
    /// The last one that was drawn.
    frame: Rc<Frame>,
    /// Where the mouse is, while it is above the list.
    pointer: Option<Point<Pixels>>,
    hover: Option<Under>,
    /// Where the grip of the scrollbar is held.
    grip: Option<f64>,
    /// What the button of the mouse went down on.
    pressed: Option<(MouseButton, Under)>,
    /// The label under it, and where that is, until it is let go.
    held: Option<Label>,
    find: Option<Find>,
    /// Until the list has stood still for a moment, and where it stood then.
    rest: Option<(f64, u64, Task<()>)>,
    /// The settings that count here.
    author_date: String,
    has_pictures: bool,
    /// Until the times that are shown are out of date.
    clock: Option<Task<()>>,
    _changes: Vec<Subscription>,
}

impl GraphView {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut changes = vec![
            cx.observe(repo, |this, _, cx| this.follow(cx)),
            cx.subscribe_in(repo, window, Self::hear),
            cx.observe(&AppModel::get(cx), |this, _, cx| this.follow_settings(cx)),
        ];
        if let Some(avatars) = pictures::get(cx) {
            changes.push(cx.observe(&avatars, Self::see_pictures));
        }
        let shown = Shown::of(repo.read(cx));
        Self {
            repo: repo.clone(),
            focus: cx.focus_handle().tab_stop(true),
            selected: shown.selected_row(),
            expected: shown.model.len(),
            shown,
            scroll: Scroll::default(),
            pan: 0.,
            reached: 0,
            reveal: None,
            asked_at: None,
            header: Header::default(),
            texts: RowTexts::default(),
            frame: Rc::default(),
            pointer: None,
            hover: None,
            grip: None,
            pressed: None,
            held: None,
            find: None,
            rest: None,
            author_date: settings(cx).display.author_date.clone(),
            has_pictures: pictures::are_wanted(cx),
            clock: None,
            _changes: changes,
        }
    }

    /// What was drawn last, for tests.
    pub fn frame(&self) -> Rc<Frame> {
        self.frame.clone()
    }

    // ---- what the repository says ----

    fn follow(&mut self, cx: &mut Context<Self>) {
        let now = Shown::of(self.repo.read(cx));
        if now.is_same(&self.shown) {
            return;
        }
        self.expected = if now.is_reading { self.expected.max(now.model.len()) } else { now.model.len() };
        self.keep_place(&now);
        self.selected = now.selected_row();
        let before = std::mem::replace(&mut self.shown, now).model;
        if !Arc::ptr_eq(&before, &self.shown.model) {
            self.search_again(&before, cx);
        }
        cx.notify();
    }

    /// Another language draws the whole window anew anyway.
    fn follow_settings(&mut self, cx: &mut Context<Self>) {
        let has_pictures = pictures::are_wanted(cx);
        if let Some(avatars) = pictures::get(cx).filter(|_| self.has_pictures && !has_pictures) {
            // Nor for those that somebody was about to be asked for.
            self.rest = None;
            avatars.update(cx, |avatars, _| avatars.forget_authors());
        }
        let now = settings(cx);
        if now.display.author_date != self.author_date || has_pictures != self.has_pictures {
            (self.author_date, self.has_pictures) = (now.display.author_date.clone(), has_pictures);
            cx.notify();
        }
    }

    /// The commits that are visible stay where they are when others come above
    /// them. At the upper end of the list the new ones are shown instead.
    fn keep_place(&mut self, now: &Shown) {
        if self.scroll.target() < 1. {
            return;
        }
        let model = &self.shown.model;
        let found = self.in_view().find_map(|row| Some((row, now.model.row_of(&model.oid(row)?)?)));
        if let Some((before, after)) = found {
            let moved = f64::from(after + now.offset()) - f64::from(before + self.shown.offset());
            self.scroll.shift(moved * ROW_HEIGHT);
        }
    }

    /// The commits of which anything can be seen.
    fn in_view(&self) -> Range<u32> {
        let (top, offset) = (self.scroll.top(), f64::from(self.shown.offset()));
        let end = ((top + self.frame.extent.height) / ROW_HEIGHT).ceil() - offset;
        // Casting cuts off what is below 0.
        let end = (end as u32).min(self.shown.model.len());
        (((top / ROW_HEIGHT).floor() - offset) as u32).min(end)..end
    }

    fn hear(
        &mut self,
        repo: &Entity<RepoState>,
        event: &RepoEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RepoEvent::Reveal(oid) => {
                self.reveal = Oid::from_hex(oid);
                cx.notify();
            }
            // A file that covers the graph is searched itself.
            RepoEvent::Find if !repo.read(cx).has_open_file() => self.open_find(window, cx),
            RepoEvent::Find | RepoEvent::Filter | RepoEvent::Refreshed => {}
        }
    }

    // ---- what the user does ----

    fn select(&mut self, row: Row, cx: &mut Context<Self>) {
        self.reveal = None;
        let commit = self.shown.oid(row).map(|oid| oid.to_string());
        if row == Row::Changes || commit.is_some() {
            self.repo.update(cx, |repo, cx| repo.select(commit, cx));
        }
    }

    /// The same for whoever means that row, and does not just come past it: what has
    /// to be solved opens at once.
    fn pick(&mut self, row: Row, cx: &mut Context<Self>) {
        self.select(row, cx);
        if row == Row::Changes {
            let first = self.repo.read(cx).data().conflicts.first().map(|file| file.path.clone());
            if let Some(first) = first {
                crate::merge::open(&self.repo, &first, cx);
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, extent) = (&event.keystroke, self.frame.extent);
        if key.key == "menu" || (key.key == "f10" && key.modifiers.shift) {
            if let Some(row) = self.selected {
                self.menu_below(row, window, cx);
                cx.stop_propagation();
            }
            return;
        }
        let total = i64::from(self.shown.model.len() + self.shown.offset());
        if key.modifiers.control || key.modifiers.alt || key.modifiers.platform || total == 0 {
            return;
        }
        let current = match (self.selected, self.shown.selected) {
            (Some(row), _) => i64::from(self.shown.index(row)),
            // As if the newest one were selected.
            (None, None) => 0,
            (None, Some(_)) => i64::from(self.shown.offset()) - 1,
        };
        if key.key == "space" {
            // As in a browser: it only looks further.
            let page = (extent.height - ROW_HEIGHT).max(0.);
            self.scroll_by(if key.modifiers.shift { -page } else { page }, false, cx);
            cx.stop_propagation();
            return;
        }
        if key.key == "enter" && !event.is_held && self.selected == Some(Row::Changes) {
            self.pick(Row::Changes, cx);
            cx.stop_propagation();
            return;
        }
        let page = ((extent.height / ROW_HEIGHT).floor() as i64 - 1).max(1);
        let target = match key.key.as_str() {
            "up" => current - 1,
            "down" => current + 1,
            "pageup" => current - page,
            "pagedown" => current + page,
            "home" => 0,
            "end" => total - 1,
            _ => return,
        };
        cx.stop_propagation();
        let index = target.clamp(0, total - 1) as u32;
        self.select(self.shown.row_at(index), cx);
        self.scroll.show(f64::from(index) * ROW_HEIGHT, ROW_HEIGHT, extent);
        cx.notify();
    }

    fn wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let ((right, down), is_exact) = wheel(event.delta, self.frame.extent, ROW_HEIGHT);
        // Shift, a wheel to the side or two fingers move the lanes. A movement
        // of fingers is never quite straight, so the larger part counts.
        if right.abs() > down.abs() {
            let pan = (self.pan.min(self.frame.max_pan) + right).clamp(0., self.frame.max_pan);
            if pan != self.pan {
                self.pan = pan;
                cx.notify();
            }
            return;
        }
        self.scroll_by(down, is_exact, cx);
    }

    /// Smoothly, unless something has to follow a finger.
    fn scroll_by(&mut self, down: f64, is_exact: bool, cx: &mut Context<Self>) {
        let before = (self.scroll.top(), self.scroll.target());
        if is_exact || cx.reduce_motion() {
            self.scroll.jump(self.scroll.target() + down, self.frame.extent);
        } else {
            self.scroll.glide(down, self.frame.extent);
        }
        if (self.scroll.top(), self.scroll.target()) != before {
            cx.notify();
        }
    }

    /// The mouse is there, or not above the list any more.
    fn point(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        self.pointer = at;
        let hover = at.and_then(|at| self.frame.under(at, self.shown.model.len()));
        if hover != self.hover {
            self.hover = hover;
            cx.notify();
        }
    }

    // ---- menus ----

    /// The menu of a commit, or of the changes, which have none.
    fn commit_menu(&self, row: Row, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Row::Commit(row) = row else { return };
        let Some(commit) = GraphRow::of(&self.shown.model, row) else { return };
        let entries = menus::commit(&self.repo.read(cx).facts(), &commit);
        open_menu(&self.repo, entries, at, window, cx);
    }

    /// With the keyboard: where the subject begins, below it.
    fn menu_below(&self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let (list, columns) = (self.frame.bounds, self.frame.columns());
        let bounds = self.frame.row_bounds(row);
        let left = bounds.left() + px((columns.refs + columns.band) as f32 + 8.);
        let top = bounds.bottom().clamp(list.top(), list.bottom());
        self.commit_menu(row, point(left, top), window, cx);
    }

    /// The menu of a label. When the branch or tag is not known (any more) it
    /// is that of the commit.
    fn label_menu(
        &self,
        row: Row,
        (kind, name): (RefKind, &str),
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = self.repo.read(cx);
        let (data, facts) = (repo.data(), repo.facts());
        let entries = match kind {
            RefKind::Branch => {
                let found = facts.branches.iter().find(|branch| branch.name == name);
                found.map(|branch| menus::branch(&facts, branch))
            }
            RefKind::Remote => {
                let is_it = |branch: &&RemoteBranchInfo| {
                    name.strip_prefix(branch.remote.as_str()).and_then(|rest| rest.strip_prefix('/'))
                        == Some(branch.name.as_str())
                };
                facts.remote_branches.iter().find(is_it).map(|branch| menus::remote_branch(&facts, branch))
            }
            RefKind::Tag => {
                let mut tags = data.tags.iter().flat_map(|tags| tags.iter());
                tags.find(|tag| tag.name == name).map(|tag| menus::tag(&facts, tag))
            }
        };
        match entries {
            Some(entries) => open_menu(&self.repo, entries, at, window, cx),
            None => self.commit_menu(row, at, window, cx),
        }
    }

    /// A double click on a label.
    fn check_out(&self, kind: RefKind, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let action = match kind {
            RefKind::Branch | RefKind::Tag => Action::Checkout(name.to_owned()),
            RefKind::Remote => match split_remote_ref(name, self.repo.read(cx).facts().remotes) {
                (Some(remote), name) => Action::CheckoutRemote { remote: remote.into(), name: name.into() },
                (None, _) => return,
            },
        };
        perform(&self.repo, action, window, cx);
    }

    /// The label there, if it can be dragged.
    fn label(&self, frame: &Frame, under: Under) -> Option<Label> {
        let Under { row, part: Part::Chip(chip) } = under else { return None };
        let chip = frame.chips(row).get(chip)?;
        Some((drag::grip(chip.kind, &chip.name)?, frame.chip_bounds(row, chip)))
    }

    /// What something would be dropped on there, and its commit.
    fn target(&self, frame: &Frame, at: Point<Pixels>) -> Option<(u32, Grip, String)> {
        let model = &self.shown.model;
        let Under { row: Row::Commit(row), part } = frame.under(at, model.len())? else { return None };
        let chip = match part {
            Part::Chip(chip) => frame.chips(Row::Commit(row)).get(chip),
            _ => None,
        };
        Some((row, drag::target(model, row, chip), model.oid(row)?.to_string()))
    }

    // ---- one frame ----

    /// Works out what is visible in `bounds`, and moves on what moves.
    fn prepare(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Rc<Frame> {
        let (model, has_changes) = (self.shown.model.clone(), self.shown.changes > 0);
        let is_loading = self.shown.is_growing || (self.shown.is_reading && !model.complete);
        let rows = self.expected.max(model.len()) + self.shown.offset() + u32::from(is_loading);
        let extent = Extent { content: f64::from(rows) * ROW_HEIGHT, height: f64::from(bounds.size.height) };
        let bar = if extent.is_scrolled() { SCROLLBAR } else { px(0.) };
        let width = f64::from(bounds.size.width - bar);

        self.scroll.step(cx.background_executor().now(), extent);
        let revealed = self.reveal(extent);
        if self.scroll.is_moving() {
            window.request_animation_frame();
        }
        let top = window.pixel_snap_f64(self.scroll.top());
        self.reached = self.reached.max(rows_reached(top, extent.height, has_changes));

        let lanes = model.lanes_for(self.reached);
        let columns = fit_columns(width, wanted_width(lanes), self.header.saved(cx));
        let scale = fit_lanes(lanes, columns.band);
        let max_pan = max_pan(lanes, scale.pitch, columns.band);
        if let Some(lane) = revealed.and_then(|row| model.lane(row)) {
            let x = gud_graph::geometry::lane_x(lane, scale.pitch);
            if x < self.pan || x > self.pan + columns.band {
                self.pan = x - columns.band / 2.;
            }
        }
        self.pan = self.pan.clamp(0., max_pan);

        let commits = visible_rows(top, extent.height, has_changes, model.len());
        let pictures = self.pictures(commits.clone(), scale, cx);
        let has_picture = |author| pictures.iter().any(|(other, _)| *other == author);
        let view = View {
            width: columns.band,
            height: extent.height,
            scroll: top,
            pan: self.pan,
            scale,
            changes: has_changes,
            pictures: (!pictures.is_empty()).then_some(&has_picture),
        };
        let band = band(&model, commits.clone(), &view);
        let shape = Shape {
            revision: model.revision,
            columns,
            width,
            changes: self.shown.changes,
            conflicts: self.shown.conflicts,
            minute: now() / 60_000,
            absolute: self.author_date == "absolute",
            texts: Arc::as_ptr(&texts(cx)) as usize,
        };
        self.tick(&shape, cx);
        let is_visible = |row: &Row| {
            let top = f64::from(self.shown.index(*row)) * ROW_HEIGHT - top;
            top > -ROW_HEIGHT && top < extent.height
        };
        let list = has_changes.then_some(Row::Changes).into_iter().chain(commits.clone().map(Row::Commit));
        let list = list.filter(is_visible);
        let rows = self.texts.take(list, shape, &model, window, cx);
        let shaper = Shaper::new(window, cx);
        let loading = is_loading.then(|| shaper.loading(&cx.t("tabs.commits.loadingMore")));

        let mut frame = Frame {
            bounds,
            columns: Some(columns),
            scale: Some(scale),
            max_pan,
            pan: self.pan,
            extent,
            top,
            has_changes,
            commits,
            rows,
            band,
            pictures,
            unfolded: None,
            loading,
            selected: self.selected,
            hover: None,
            dragged: None,
            drop_row: None,
        };
        self.unfold(&mut frame, &shaper);
        self.hover = frame.hover;
        if let Some(dragged) = DraggedRef::current(cx) {
            // That was no click.
            (self.pressed, self.held) = (None, None);
            frame.dragged = Some(dragged.grip().clone());
            let target = self.target(&frame, window.mouse_position());
            let fits = target.filter(|(_, onto, oid)| dragged.fits(&self.repo, onto, oid, cx));
            frame.drop_row = fits.map(|(row, ..)| Row::Commit(row));
        }
        self.frame = Rc::new(frame);
        self.after_frame(cx);
        self.frame.clone()
    }

    /// Finds what is under the mouse, whose labels are then all shown, which
    /// changes what is under the mouse.
    fn unfold(&self, frame: &mut Frame, shaper: &Shaper) {
        let refs_of = |under: Option<Under>| under.filter(|under| under.is_in_refs()).map(|under| under.row);
        let mut row = refs_of(self.hover);
        for _ in 0..2 {
            // Not for each row that comes by.
            frame.unfolded = match row {
                Some(Row::Commit(commit)) if !self.scroll.is_moving() => {
                    let chips = shaper.unfolded(commit, &self.shown.model, frame.columns().refs);
                    (!chips.is_empty()).then_some((Row::Commit(commit), chips))
                }
                _ => None,
            };
            frame.hover = self.pointer.and_then(|at| frame.under(at, self.shown.model.len()));
            if refs_of(frame.hover) == row {
                return;
            }
            row = refs_of(frame.hover);
        }
    }

    /// Scrolls to the commit that somebody asked for. Answers its row.
    fn reveal(&mut self, extent: Extent) -> Option<u32> {
        let oid = self.reveal?;
        let Some(row) = self.shown.model.row_of(&oid) else {
            if !self.shown.is_reading {
                self.reveal = None;
            }
            return None;
        };
        self.reveal = None;
        let top = f64::from(self.shown.index(Row::Commit(row))) * ROW_HEIGHT;
        let at = self.scroll.target();
        if top < at || top + ROW_HEIGHT > at + extent.height {
            self.scroll.jump(top - extent.height / 2., extent);
        }
        Some(row)
    }

    /// Times get old while nobody does anything.
    fn tick(&mut self, shape: &Shape, cx: &mut Context<Self>) {
        if shape.absolute {
            self.clock = None;
        } else if self.clock.is_none() {
            self.clock = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                let _ = this.update(cx, |this, cx| {
                    this.clock = None;
                    cx.notify();
                });
            }));
        }
    }

    /// The pictures of the authors of these commits, as far as they are there.
    fn pictures(&mut self, rows: Range<u32>, scale: Scale, cx: &mut Context<Self>) -> Pictures {
        let avatars = pictures::get(cx).filter(|_| self.has_pictures && scale.avatar > 0.);
        let Some(avatars) = avatars else {
            self.rest = None;
            return Vec::new();
        };
        let mut found = Pictures::new();
        let mut seen = HashSet::new();
        let mut is_one_new = false;
        for commit in rows.filter_map(|row| self.shown.model.commit(row)) {
            if seen.insert(commit.author_id) {
                let known = avatars.read(cx);
                let of = PictureOf::Mail(commit.author.email.clone().into());
                is_one_new |= known.is_new(&of);
                found.extend(known.picture(&of).map(|picture| (commit.author_id, picture)));
            }
        }
        // Nobody is asked for a picture of those that only come by.
        let place = (self.scroll.top(), self.shown.model.revision);
        if !is_one_new {
            self.rest = None;
        } else if self.rest.as_ref().is_none_or(|(top, revision, _)| (*top, *revision) != place) {
            let wait = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(AT_REST).await;
                let _ = this.update(cx, |this, cx| {
                    let model = this.shown.model.clone();
                    let commits = this.frame.commits.clone().filter_map(|row| model.commit(row));
                    let emails: Vec<_> = commits.map(|commit| commit.author.email.clone().into()).collect();
                    avatars.update(cx, |avatars, cx| avatars.ask_authors(emails, cx));
                });
            });
            self.rest = Some((place.0, place.1, wait));
        }
        found
    }

    /// A picture has come: draws it if it is one of those that are visible.
    fn see_pictures(&mut self, avatars: Entity<People>, cx: &mut Context<Self>) {
        let avatars = avatars.read(cx);
        let mut dots = self.frame.band.dots.iter().filter(|dot| !dot.picture);
        let mut commits = dots.by_ref().filter_map(|dot| self.shown.model.commit(dot.row));
        if self.has_pictures
            && commits
                .any(|commit| avatars.picture(&PictureOf::Mail(commit.author.email.clone().into())).is_some())
        {
            cx.notify();
        }
    }

    /// Tells the repository what the user sees, and asks for more when the end
    /// of a very long history comes near.
    fn after_frame(&mut self, cx: &mut Context<Self>) {
        let len = self.shown.model.len();
        let at_end = rows_reached(self.frame.top, self.frame.extent.height, self.frame.has_changes) >= len;
        let is_whole = self.shown.model.complete || self.shown.is_reading || self.shown.is_growing;
        let asks = at_end && !is_whole && self.asked_at != Some(len);
        // Once for each end, or after an error it would be asked for ever.
        self.asked_at = if asks { Some(len) } else { self.asked_at.filter(|_| at_end) };
        // At the upper end it is the newest ones, whichever those are.
        let in_view = if self.scroll.target() < 1. { 0..0 } else { self.in_view() };
        let (repo, model) = (self.repo.clone(), &self.shown.model);
        // Nothing changes there that is drawn, so nobody has to know.
        repo.update(cx, |repo, _| repo.set_in_view(in_view.filter_map(|row| model.oid(row))));
        if asks {
            cx.defer(move |cx| repo.update(cx, |repo, cx| repo.load_more(cx)));
        }
    }

    /// The heading and the list below it, for this much room.
    fn parts(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement, Point<Pixels>) {
        let heading = header::height(window);
        let below = bounds.origin + point(px(0.), heading);
        let room = size(bounds.size.width, (bounds.size.height - heading).max(px(0.)));
        let frame = self.prepare(Bounds::new(below, room), window, cx);
        let header = self.header(&frame, bounds.size.width, window, cx);
        // The rows are no elements, so what is told about them needs one.
        let cut = frame.cut_text().filter(|_| !self.scroll.is_moving());
        let cut = cut.zip(frame.hover).map(|((bounds, text), Under { row, part })| {
            let at = bounds.origin - below;
            div()
                .id(SharedString::from(format!("cut-{row:?}-{part:?}")))
                .absolute()
                .left(at.x)
                .top(at.y)
                .w(bounds.size.width)
                .h(bounds.size.height)
                .tooltip(tooltip(text))
        });
        let held = self.held.clone().or_else(|| self.label(&frame, frame.hover?));
        let held = held.map(|(grip, bounds)| {
            let at = bounds.origin - below;
            div()
                .id("held")
                .absolute()
                .left(at.x)
                .top(at.y)
                .w(bounds.size.width)
                .h(bounds.size.height)
                .cursor_grab()
                .on_drag(DraggedRef::new(&self.repo, grip), DraggedRef::ghost)
                .child(steady())
        });
        let label = cx.t("tabLabels.commits");
        let told = told::Told::default();
        let rows = list::Rows::new(cx.entity(), frame, self.focus.clone(), told.clone());
        // Nobody listens on most computers.
        let is_told = window.is_a11y_active();
        let options = if is_told { self.told(window.scale_factor(), cx) } else { Vec::new() };
        let list = div()
            .id("commits")
            .test_support()
            .role(Role::ListBox)
            .aria_label(label)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .a11y_synthetic_children(told::tell(options, told))
            .relative()
            .size_full()
            .child(rows)
            .children(cut)
            .children(held)
            .on_drop(cx.listener(|this, dragged: &DraggedRef, window, cx| {
                if let Some((_, onto, oid)) = this.target(&this.frame, window.mouse_position()) {
                    dragged.drop_on(&this.repo, &onto, &oid, window, cx);
                }
            }));
        (header.into_any_element(), list.into_any_element(), below)
    }
}

impl Focusable for GraphView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GraphView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.shown.model.is_empty() && self.shown.changes == 0;
        let empty = is_empty.then(|| {
            let nothing = EmptyState::new(IconName::Commit, cx.t("empty.graphTitle"));
            let nothing = nothing.hint(cx.t("empty.graphHint"));
            div().absolute().inset_0().flex().items_center().justify_center().child(nothing)
        });
        div()
            .size_full()
            .relative()
            .child(list::List::new(cx.entity()))
            .children(empty)
            .children(self.find_box(cx))
    }
}
