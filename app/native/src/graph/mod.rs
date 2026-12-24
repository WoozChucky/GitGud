//! The commits with their lanes. It stays while a file covers it, so that it is
//! where it was afterwards.
//!
//! The list is one element that draws all rows by itself (`list`): what a frame
//! costs depends on how much is visible, never on how long the history is. What
//! can be seen is worked out before it is drawn (`frame`), so that tests and the
//! mouse see the same as the user.

mod frame;
mod header;
mod list;
mod rows;
mod scroll;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    div, point, prelude::*, px, size, AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable,
    KeyDownEvent, Pixels, Point, Role, ScrollEvent, Subscription, Task, Window,
};
use gpui_base::TestSupportExt as _;
use gud_graph::geometry::{
    fit_columns, fit_lanes, max_pan, rows_reached, visible_rows, wanted_width, ROW_HEIGHT,
};
use gud_graph::paint::{band, View};
use gud_graph::{GraphModel, Oid};

pub use self::frame::{Frame, Part, Under};
use self::header::Header;
pub use self::rows::Row;
use self::rows::{RowTexts, Shape, Shaper};
use self::scroll::{wheel, Extent, Scroll};
use crate::app::{now, settings, RepoEvent, RepoState};
use crate::texts::Translate as _;
use crate::ui::{EmptyState, IconName, SCROLLBAR};

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

/// What it needs of the repository. When something else changes there, nothing
/// is drawn here.
#[derive(Clone, Default)]
struct Shown {
    model: Arc<GraphModel>,
    /// How many files are changed.
    changes: usize,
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
            selected: repo.view().commit().and_then(Oid::from_hex),
            is_reading: repo.is_reading_history(),
            is_growing: repo.is_loading_more(),
        }
    }

    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.model, &other.model)
            && (self.changes, self.selected) == (other.changes, other.selected)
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
    pressed: Option<Row>,
    /// Until the times that are shown are out of date.
    clock: Option<Task<()>>,
    _changes: [Subscription; 2],
}

impl GraphView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let changes = [cx.observe(repo, |this, _, cx| this.follow(cx)), cx.subscribe(repo, Self::hear)];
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
            header: Header::new(cx),
            texts: RowTexts::default(),
            frame: Rc::default(),
            pointer: None,
            hover: None,
            grip: None,
            pressed: None,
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
        self.shown = now;
        cx.notify();
    }

    /// The commits that are visible stay where they are when others come above
    /// them. At the upper end of the list the new ones are shown instead.
    fn keep_place(&mut self, now: &Shown) {
        if self.scroll.target() < 1. {
            return;
        }
        let model = &self.shown.model;
        let height = self.frame.extent.height;
        let visible = visible_rows(self.scroll.top(), height, self.shown.changes > 0, model.len());
        let found = visible.skip(1).find_map(|row| Some((row, now.model.row_of(&model.oid(row)?)?)));
        if let Some((before, after)) = found {
            let moved = f64::from(after + now.offset()) - f64::from(before + self.shown.offset());
            self.scroll.shift(moved * ROW_HEIGHT);
        }
    }

    fn hear(&mut self, _: Entity<RepoState>, event: &RepoEvent, cx: &mut Context<Self>) {
        if let RepoEvent::Reveal(oid) = event {
            self.reveal = Oid::from_hex(oid);
            cx.notify();
        }
    }

    // ---- what the user does ----

    fn select(&mut self, row: Row, cx: &mut Context<Self>) {
        let commit = self.shown.oid(row).map(|oid| oid.to_string());
        if row == Row::Changes || commit.is_some() {
            self.repo.update(cx, |repo, cx| repo.select(commit, cx));
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (key, extent) = (&event.keystroke, self.frame.extent);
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
        let columns = fit_columns(width, wanted_width(lanes), self.header.saved());
        let scale = fit_lanes(lanes, columns.band);
        let max_pan = max_pan(lanes, scale.pitch, columns.band);
        if let Some(lane) = revealed.and_then(|row| model.lane(row)) {
            let x = gud_graph::geometry::lane_x(lane, scale.pitch);
            if x < self.pan || x > self.pan + columns.band {
                self.pan = x - columns.band / 2.;
            }
        }
        self.pan = self.pan.clamp(0., max_pan);

        let view = View {
            width: columns.band,
            height: extent.height,
            scroll: top,
            pan: self.pan,
            scale,
            changes: has_changes,
            pictures: None,
        };
        let commits = view.rows(model.len());
        let band = band(&model, commits.clone(), &view);
        let shape = Shape {
            revision: model.revision,
            columns,
            width,
            changes: self.shown.changes,
            minute: now() / 60_000,
            absolute: settings(cx).display.author_date == "absolute",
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
            unfolded: None,
            loading,
            selected: self.selected,
            hover: None,
        };
        self.unfold(&mut frame, &shaper);
        self.hover = frame.hover;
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

    /// Tells the repository how far down the user is, and asks for more when
    /// the end of a very long history comes near.
    fn after_frame(&mut self, cx: &mut Context<Self>) {
        let len = self.shown.model.len();
        let at_end = rows_reached(self.frame.top, self.frame.extent.height, self.frame.has_changes) >= len;
        let is_whole = self.shown.model.complete || self.shown.is_reading || self.shown.is_growing;
        let asks = at_end && !is_whole && self.asked_at != Some(len);
        // Once for each end, or after an error it would be asked for ever.
        self.asked_at = if asks { Some(len) } else { self.asked_at.filter(|_| at_end) };
        let (repo, reach) = (self.repo.clone(), self.frame.commits.end);
        // Nothing changes there that is drawn, so nobody has to know.
        repo.update(cx, |repo, _| repo.set_reach(if self.scroll.target() < 1. { 0 } else { reach }));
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
        let label = cx.t("tabLabels.commits");
        let rows = list::Rows::new(cx.entity(), frame.clone(), self.focus.clone());
        let list = div()
            .id("commits")
            .test_support()
            .role(Role::ListBox)
            .aria_label(label)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .a11y_synthetic_children(list::options(frame, self.shown.clone()))
            .size_full()
            .child(rows);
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
        div().size_full().relative().child(list::List::new(cx.entity())).when(is_empty, |this| {
            let nothing = EmptyState::new(IconName::Commit, cx.t("empty.graphTitle"));
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(nothing.hint(cx.t("empty.graphHint"))),
            )
        })
    }
}
