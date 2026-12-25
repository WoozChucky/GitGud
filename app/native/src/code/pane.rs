//! Lines of code that scroll: what is seen of them, what is selected, and what
//! the mouse and the keyboard do. `surface` draws it.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    div, point, prelude::*, px, size, Bounds, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    Modifiers, MouseButton, MouseDownEvent, Pixels, Point, Role, ScrollDelta, ScrollEvent, SharedString,
    Size, Subscription, Task, Window,
};
use gpui_base::{Scrollbar, ScrollbarHandle, TestSupportExt as _};
use gud_diff::{Edge, Layout, Side};

use super::colours::Colours;
use super::columns::Columns;
use super::folds::{self, Fold};
use super::sheet::{Arranged, Content, Kind, Place, Sheet, HUNK_GAP, NONE, ROW};
use super::surface::{self, Lanes, Surface};
use super::{caret, finder, motion, ruler};
use crate::ui::SCROLLBAR;

/// Room above the first line, as in the web interface.
pub const TOP: f64 = 6.;
/// Below this width the two sides are too narrow to stand next to each other.
const SPLIT: f32 = 600.;
/// So long Ctrl+K waits for the next key, as in Monaco.
const CHORD: Duration = Duration::from_secs(5);
/// How far a notch of the wheel goes: Monaco's way, and that of a web page.
const NOTCH: f32 = 50.;
const NOTCH_OF_PAGE: f32 = 100.;
/// Lines that a click on the edge of a bar shows.
const MORE: u32 = 20;

/// Neither side can be narrower than this part of the width.
pub const MIN_RATIO: f32 = 0.1;
/// Around a message, as in the web interface.
const MESSAGE_TOP: f64 = 12.;

pub enum PaneEvent {
    /// Stage this hunk, or take it back. Its button cannot be pressed again
    /// until `end_staging` was called with the number.
    Hunk { hunk: usize, staging: u64 },
    /// Show this commit in the graph.
    Jump(String),
    /// Open this address in the browser.
    Link(SharedString),
}

/// A hunk that is being staged or taken back.
struct Staging {
    id: u64,
    /// Where it is now.
    hunk: usize,
    /// Git is done with it, and what it looks like now is being read.
    is_done: bool,
}

/// What is scrolled how far. Shared with the scrollbars.
#[derive(Clone, Default)]
pub struct Scroll(Rc<Scrolled>);

#[derive(Default)]
struct Scrolled {
    /// From the top left corner. Exact also in files of millions of lines.
    at: Cell<(f64, f64)>,
    content: Cell<(f64, f64)>,
    view: Cell<Bounds<Pixels>>,
}

impl Scroll {
    pub fn at(&self) -> (f64, f64) {
        self.0.at.get()
    }

    /// Without looking whether there is so much. `fit` does.
    pub(super) fn put(&self, x: f64, y: f64) {
        self.0.at.set((x, y));
    }

    pub(super) fn set(&self, x: f64, y: f64) {
        let ((width, height), view) = (self.0.content.get(), self.0.view.get().size);
        let most = |content: f64, view: Pixels| (content - f64::from(view)).max(0.);
        self.0.at.set((x.clamp(0., most(width, view.width)), y.clamp(0., most(height, view.height))));
    }

    pub fn view(&self) -> Bounds<Pixels> {
        self.0.view.get()
    }

    /// How large everything is that scrolls.
    pub fn content(&self) -> (f64, f64) {
        self.0.content.get()
    }
}

impl ScrollbarHandle for Scroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.view()
    }

    fn offset(&self) -> Point<Pixels> {
        let (x, y) = self.at();
        point(px(-x as f32), px(-y as f32))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.set(-f64::from(offset.x), -f64::from(offset.y));
    }

    fn content_size(&self) -> Size<Pixels> {
        let (width, height) = self.0.content.get();
        size(px(width as f32), px(height as f32))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Place,
    pub head: Place,
    /// Side by side each file has its own.
    pub side: Option<Side>,
}

impl Selection {
    pub fn range(&self) -> Range<Place> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unit {
    Character,
    Word,
    Line,
}

pub(super) enum Drag {
    /// A column is being selected.
    Columns {
        at: Point<Pixels>,
    },
    /// Text is being selected, starting with this much of it.
    Select {
        unit: Unit,
        first: Range<Place>,
        at: Point<Pixels>,
    },
    /// An edge of a bar is being pulled.
    Edge {
        region: u32,
        above: bool,
        /// Where the mouse was and what was shown when that began.
        from: Pixels,
        shown: u32,
        moved: bool,
    },
    Divider,
}

/// What came of reading.
pub struct Shown {
    pub rows: Arranged,
    pub old: Colours,
    pub new: Colours,
}

/// A place to scroll to, once it is known how high the lines are.
#[derive(Clone, Copy)]
pub(super) enum Aim {
    /// As little as needed.
    Near(Place),
    /// In the middle, when it is not there yet.
    Middle(Place),
}

pub struct Pane {
    focus: FocusHandle,
    pub scroll: Scroll,
    /// The name of the file, for screen readers.
    label: SharedString,
    pub shown: Option<Shown>,
    /// What the button of a hunk says. `None` when it cannot be staged.
    pub action: Option<SharedString>,
    staging: Vec<Staging>,
    last_staging: u64,
    /// The hunk that was pressed with the keyboard: once it is gone, the focus
    /// goes to the one that takes its place.
    pressed_hunk: Option<usize>,
    wants_split: bool,
    /// The part of the width that the old file gets.
    ratio: f32,
    pub(super) selection: Option<Selection>,
    /// Counts only as long as nothing else was selected.
    pub(super) columns: Option<Columns>,
    /// Where Up and Down want to be, in pixels from the start of the text.
    pub(super) goal: Option<f32>,
    pub(super) drag: Option<Drag>,
    pub(super) aim: Option<Aim>,
    /// Ctrl+K was pressed, and the next key says what it is for, until this ends.
    chord: Option<Task<()>>,
    /// The mouse is beside the text, where blocks are folded.
    pub(super) is_beside: bool,
    pub(super) lanes: Lanes,
    /// How far it was scrolled when it was last drawn.
    before: f64,
    last_top: f64,
    focused_row: Option<usize>,
    pub finder: finder::Search,
    pub(super) ruler: ruler::Ruler,
    pub(super) around: caret::Around,
    _blur: Subscription,
}

impl EventEmitter<PaneEvent> for Pane {}

impl Focusable for Pane {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Pane {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |this, _, cx| {
            this.chord = None;
            cx.notify();
        });
        Self {
            focus,
            scroll: Scroll::default(),
            label: SharedString::default(),
            shown: None,
            action: None,
            staging: Vec::new(),
            last_staging: 0,
            pressed_hunk: None,
            wants_split: false,
            ratio: 0.5,
            selection: None,
            columns: None,
            goal: None,
            drag: None,
            aim: None,
            chord: None,
            is_beside: false,
            lanes: Lanes::default(),
            before: 0.,
            last_top: 0.,
            focused_row: None,
            finder: finder::Search::default(),
            ruler: ruler::Ruler::default(),
            around: caret::Around::default(),
            _blur: blur,
        }
    }

    // ---- what is shown ----

    /// Shows something else, from its beginning.
    pub fn show(&mut self, label: SharedString, sheet: Arc<Sheet>, cx: &mut Context<Self>) {
        self.label = label;
        self.staging.clear();
        self.pressed_hunk = None;
        self.finder.end();
        self.set_sheet(sheet, cx);
        (self.selection, self.goal, self.drag, self.aim) = (None, None, None, None);
        self.before = 0.;
        self.scroll.0.at.set((0., 0.));
        self.search_again(Vec::new(), cx);
    }

    /// Shows a newer version of the same, at the same place.
    pub fn replace(&mut self, sheet: Arc<Sheet>, cx: &mut Context<Self>) {
        // What was selected may be something else now.
        (self.selection, self.drag) = (None, None);
        let steps = self.finder.steps();
        self.finder.end();
        self.follow_staging(&sheet);
        self.set_sheet(sheet, cx);
        self.search_again(steps, cx);
    }

    fn set_sheet(&mut self, sheet: Arc<Sheet>, cx: &mut Context<Self>) {
        // As it will most likely be drawn. If not, `fit` changes it.
        let is_split = self.wants_split && !self.is_too_narrow();
        let layout = if is_split { Layout::SideBySide } else { Layout::Inline };
        let rows = Arranged::new(sheet, layout, [u32::MAX; 2]);
        self.shown = Some(Shown { rows, old: Colours::default(), new: Colours::default() });
        cx.notify();
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = None;
        self.end_go_to(window, cx);
        (self.selection, self.drag, self.aim) = (None, None, None);
        cx.notify();
    }

    pub fn add_colours(&mut self, side: Side, colours: Colours, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.shown else { return };
        match side {
            Side::Old => shown.old.append(colours),
            Side::New => shown.new.append(colours),
        }
        cx.notify();
    }

    pub fn sheet(&self) -> Option<&Arc<Sheet>> {
        self.shown.as_ref().map(|shown| &shown.rows.sheet)
    }

    // ---- hunks that are being staged ----

    /// The button goes away or cannot be pressed meanwhile, so the focus goes to
    /// the text.
    pub fn press_hunk(&mut self, hunk: usize, is_key: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.pressed_hunk = is_key.then_some(hunk);
        // At once: a picture can be made before anybody hears of it.
        let staging = self.start_staging(hunk, cx);
        cx.emit(PaneEvent::Hunk { hunk, staging });
    }

    fn start_staging(&mut self, hunk: usize, cx: &mut Context<Self>) -> u64 {
        self.last_staging += 1;
        self.staging.push(Staging { id: self.last_staging, hunk, is_done: false });
        cx.notify();
        self.last_staging
    }

    /// Its button stays as it is until the hunks were read again.
    pub fn end_staging(&mut self, id: u64) {
        self.staging.iter_mut().filter(|one| one.id == id).for_each(|one| one.is_done = true);
    }

    /// What is shown now is what there is.
    pub fn settle_staging(&mut self, cx: &mut Context<Self>) {
        let before = self.staging.len();
        self.staging.retain(|one| !one.is_done);
        if self.staging.len() < before {
            cx.notify();
        }
    }

    pub fn is_staging(&self, hunk: usize) -> bool {
        self.staging.iter().any(|one| one.hunk == hunk)
    }

    /// The others have moved when one is gone.
    fn follow_staging(&mut self, new: &Sheet) {
        let old = self.shown.as_ref().map(|shown| shown.rows.sheet.clone());
        let (Some(Kind::Hunks(old)), Kind::Hunks(new)) = (old.as_ref().map(|old| &old.kind), &new.kind)
        else {
            self.staging.clear();
            return;
        };
        self.staging.retain_mut(|one| {
            let Some(own) = old.all.get(one.hunk) else { return false };
            let is_it = |&n: &usize| new.all.get(n).is_some_and(|hunk| hunk.lines == own.lines);
            let found = (0..new.all.len()).filter(is_it).min_by_key(|n| n.abs_diff(one.hunk));
            // When it is gone, its button is that of another one.
            found.map(|n| one.hunk = n).is_some()
        });
    }

    /// Where the keyboard goes on, as soon as that is known.
    pub fn next_hunk(&self) -> Option<usize> {
        self.pressed_hunk.filter(|_| self.staging.is_empty())
    }

    pub fn go_to_hunk(&mut self, button: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        // Unless it went somewhere else meanwhile.
        if self.pressed_hunk.take().is_some() && self.focus.is_focused(window) {
            window.focus(button, cx);
        }
    }

    pub fn set_split(&mut self, split: bool, cx: &mut Context<Self>) {
        self.wants_split = split;
        cx.notify();
    }

    /// Whether there is room for two sides. Known once it was drawn.
    pub fn is_too_narrow(&self) -> bool {
        let width = f32::from(self.scroll.view().size.width);
        width > 0. && width < SPLIT
    }

    /// Those of the last picture.
    pub fn lanes(&self) -> &Lanes {
        &self.lanes
    }

    /// Whether there are two sides, also before they are drawn.
    pub fn is_split(&self) -> bool {
        self.shown.as_ref().is_some_and(|shown| shown.rows.is_split())
    }

    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    /// Whether a place in the text is shown, as opposed to only a selection.
    /// In hunks and blame there is none, as on a web page.
    pub fn has_caret(&self) -> bool {
        let kind = self.sheet().map(|sheet| &sheet.kind);
        matches!(kind, Some(Kind::Diff | Kind::File))
    }

    pub fn dragged_edge(&self) -> Option<(u32, bool)> {
        match self.drag {
            Some(Drag::Edge { region, above, .. }) => Some((region, above)),
            _ => None,
        }
    }

    // ---- where it is ----

    pub(super) fn top(&self) -> f64 {
        let first = match self.sheet().map(|sheet| &sheet.kind) {
            Some(Kind::Diff | Kind::File) => TOP,
            Some(Kind::Message) => MESSAGE_TOP,
            _ => 0.,
        };
        // The box for searching covers nothing.
        first + if self.finder.is_open() { finder::HEIGHT } else { 0. }
    }

    /// Fits everything to the size it has now. Runs before each picture.
    pub fn fit(&mut self, view: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let top = self.top();
        let moved = top - std::mem::replace(&mut self.last_top, top);
        let was = self.scroll.0.view.replace(view);
        let room_for_stuck = self.room_for_stuck();
        let Some(shown) = &mut self.shown else { return };
        let rows = &mut shown.rows;
        let is_split = self.wants_split && rows.sheet.is_diff() && f32::from(view.size.width) >= SPLIT;
        let layout = if is_split { Layout::SideBySide } else { Layout::Inline };
        let (mut x, mut y) = self.scroll.at();
        if y > 0. {
            y += moved;
        }

        // Whatever is at the top stays there, whatever becomes higher or lower.
        let first = rows.at(y - top);
        let into = y - top - rows.top(first);
        self.lanes = Lanes::new(rows, view.size, self.ratio, is_split, window);
        let room = self.lanes.room();
        if rows.layout != layout {
            let flat = match rows.get(first) {
                Content::Line(old, new) => new.or(old),
                Content::Bar(region) => rows
                    .reveal
                    .regions()
                    .get(region as usize)
                    .and_then(|region| rows.sheet.flat_of(Side::New, region.hidden_new().start)),
            };
            rows.set_layout(layout, room);
            if y > 0. {
                y = flat.map_or(0., |flat| rows.top(rows.row_of(flat))) + into + top;
            }
        } else if rows.set_room(room, window.scale_factor()) && y > top {
            y = rows.top(first) + into + top;
        }
        // What is selected belongs to one of two texts now, or to both.
        if let Some(selection) = self.selection.as_mut().filter(|one| one.side.is_some() != is_split) {
            let is_old = rows.sheet.flat(selection.head.flat).new == NONE;
            selection.side = is_split.then_some(if is_old { Side::Old } else { Side::New });
        }

        let height = f64::from(view.size.height);
        if let Some(aim) = self.aim.take() {
            let (place, middle) = match aim {
                Aim::Near(place) => (place, false),
                Aim::Middle(place) => (place, true),
            };
            let row = rows.row_of(place.flat);
            rows.look_at(row);
            let side = self.selection.and_then(|selection| selection.side);
            if let Some(spot) = surface::spot(&self.lanes, rows, place, side, window) {
                let line = spot.y + top;
                let (above, below) = (line, line + f64::from(spot.height));
                if above < y + room_for_stuck || below > y + height {
                    y = if middle {
                        above - (height - f64::from(spot.height)) / 2.
                    } else if above < y + room_for_stuck {
                        above - room_for_stuck
                    } else {
                        below - height
                    };
                }
                if let Some(lane) = self.lanes.of(side) {
                    let width = f64::from(lane.width - lane.text) - 2. * f64::from(SCROLLBAR);
                    let at = f64::from(spot.x);
                    if at < x {
                        x = (at - 30.).max(0.);
                    } else if at > x + width {
                        x = at - width + 30.;
                    }
                }
            }
        }

        // Rows whose height was only guessed are measured as they come into view.
        let mut row = rows.at(y - top);
        let grown = rows.look_at(row);
        if grown != 0. && y < self.before {
            // Coming from below, what is below it must not move.
            y += grown;
        }
        while row < rows.len() && rows.top(row) + top < y + height {
            rows.look_at(row);
            row += 1;
        }

        let ends = match self.sheet().map(|sheet| &sheet.kind) {
            Some(Kind::Hunks(_)) => f64::from(HUNK_GAP),
            Some(Kind::Message) => MESSAGE_TOP,
            _ => 0.,
        };
        let Some(shown) = &self.shown else { return };
        let content = (self.lanes.content_width(&shown.rows), top + shown.rows.height() + ends);
        self.scroll.0.content.set(content);
        self.scroll.set(x, y);
        self.before = self.scroll.at().1;
        if was.size.width != view.size.width {
            // The button above says whether there is room for two sides.
            let this = cx.entity().downgrade();
            cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
        }
        if self.finder.is_of_other_layout(is_split) {
            // Between the lines of one text the removed ones are found too.
            self.search_again(self.finder.steps(), cx);
        }
        self.keep_dragging(window, cx);
        self.fit_ruler();
        self.fit_around();
    }

    /// The rows that are seen, with some of the next one.
    pub fn visible(&self) -> Range<usize> {
        let Some(shown) = &self.shown else { return 0..0 };
        let y = self.scroll.at().1 - self.top();
        let end = y + f64::from(self.scroll.view().size.height);
        shown.rows.at(y)..(shown.rows.at(end) + 1).min(shown.rows.len())
    }

    /// How far from the top of the view a row begins.
    pub fn offset(&self, row: usize) -> f32 {
        let top = self.shown.as_ref().map_or(0., |shown| shown.rows.top(row));
        (top + self.top() - self.scroll.at().1) as f32
    }

    pub fn wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let notch = if self.has_caret() { NOTCH } else { NOTCH_OF_PAGE };
        let mut delta = match event.delta {
            ScrollDelta::Pixels(delta) => point(f32::from(delta.x), f32::from(delta.y)),
            // Windows says how many lines a notch is, three unless it was changed.
            ScrollDelta::Lines(lines) => point(lines.x * notch / 3., lines.y * notch / 3.),
        };
        if event.modifiers.shift && delta.x == 0. {
            delta = point(delta.y, 0.);
        }
        let factor = if event.modifiers.alt && self.has_caret() { 5. } else { 1. };
        let (x, y) = self.scroll.at();
        self.scroll.set(x - f64::from(delta.x * factor), y - f64::from(delta.y * factor));
        if self.scroll.at() != (x, y) {
            cx.notify();
        }
    }

    pub fn scroll_by(&mut self, lines: f64, cx: &mut Context<Self>) {
        let (x, y) = self.scroll.at();
        self.scroll.set(x, y + lines * f64::from(ROW));
        cx.notify();
    }

    /// Scrolls to a row that the keyboard went to although it is not seen.
    pub fn bring(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else { return };
        let (from, to) = (shown.rows.top(row) + self.top(), shown.rows.top(row + 1) + self.top());
        let (x, y) = self.scroll.at();
        let height = f64::from(self.scroll.view().size.height);
        let wanted = if from < y { from } else { y.max(to - height) };
        if wanted != y {
            self.scroll.set(x, wanted);
            cx.notify();
        }
    }

    // ---- hidden lines ----

    /// What was pressed is gone afterwards, so the focus goes to the text.
    pub fn show_region(&mut self, region: u32, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.reveal(cx, |rows| rows.reveal.show_all(region));
    }

    /// Shows some more lines at one end of a bar.
    pub fn show_more(&mut self, region: u32, above: bool, window: &mut Window, cx: &mut Context<Self>) {
        let find = |pane: &Self| pane.shown.as_ref()?.rows.reveal.regions().get(region as usize).cloned();
        let Some(old) = find(self) else { return };
        let (over, under) = old.shown();
        self.set_edge(region, above, if above { over } else { under }.saturating_add(MORE), cx);
        if find(self).is_none_or(|region| region.hidden_new().is_empty()) {
            // There is no bar any more.
            window.focus(&self.focus, cx);
        }
    }

    pub fn fold_region(&mut self, region: u32, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.reveal(cx, |rows| rows.reveal.fold(region));
    }

    fn reveal(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Arranged)) {
        let Some(shown) = &mut self.shown else { return };
        change(&mut shown.rows);
        shown.rows.arrange();
        cx.notify();
    }

    /// Lines at an end of a region, `lines` in all. Those below a bar push up
    /// what is above them, so that the mouse stays on the bar.
    fn set_edge(&mut self, region: u32, above: bool, lines: u32, cx: &mut Context<Self>) {
        let Some(rows) = self.shown.as_mut().map(|shown| &mut shown.rows) else { return };
        let shown = |rows: &Arranged| rows.reveal.regions().get(region as usize).map(|region| region.shown());
        let (old, before) = (shown(rows), rows.height());
        match above {
            true => rows.reveal.set_above(region, lines),
            false => rows.reveal.set_below(region, lines),
        }
        if shown(rows) == old {
            return; // the mouse has not come to the next line yet
        }
        rows.arrange();
        let grown = rows.height() - before;
        cx.notify();
        if above {
            return;
        }
        let (x, y) = self.scroll.at();
        let (width, height) = self.scroll.0.content.get();
        self.scroll.0.content.set((width, height + grown));
        self.scroll.set(x, y + grown);
        self.before = self.scroll.at().1;
    }

    pub fn pull_edge(&mut self, region: u32, above: bool, from: Pixels, cx: &mut Context<Self>) {
        let regions = self.shown.as_ref().map(|shown| shown.rows.reveal.regions());
        let Some((over, under)) =
            regions.and_then(|all| all.get(region as usize)).map(|region| region.shown())
        else {
            return;
        };
        let shown = if above { over } else { under };
        self.drag = Some(Drag::Edge { region, above, from, shown, moved: false });
        cx.notify();
    }

    pub fn focused_row(&self) -> Option<usize> {
        self.focused_row
    }

    /// The keyboard went to something in this row, or away from it.
    pub fn set_focused_row(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
        self.focused_row = row;
        if let Some(row) = row {
            self.bring(row, cx);
        }
    }

    pub fn pull_divider(&mut self, cx: &mut Context<Self>) {
        self.drag = Some(Drag::Divider);
        cx.notify();
    }

    pub fn is_pulling_divider(&self) -> bool {
        matches!(self.drag, Some(Drag::Divider))
    }

    pub fn ratio(&self) -> f32 {
        self.ratio
    }

    pub fn set_ratio(&mut self, ratio: f32, cx: &mut Context<Self>) {
        self.ratio = ratio.clamp(MIN_RATIO, 1. - MIN_RATIO);
        cx.notify();
    }

    // ---- the mouse ----

    fn line_at(&self, place: Place, side: Option<Side>) -> Range<Place> {
        let Some(sheet) = self.sheet() else { return place..place };
        let start = Place { flat: place.flat, byte: 0 };
        // With its end, which is where the next line begins, and with what is
        // folded below it.
        let hidden = self.shown.as_ref().and_then(|shown| shown.rows.hidden_below(place.flat));
        let place = Place { flat: hidden.map_or(place.flat, |hidden| hidden.end - 1), ..place };
        let end = match sheet.beside(place.flat, side, true) {
            Some(flat) => Place { flat, byte: 0 },
            None => Place { flat: place.flat, byte: sheet.at(place.flat, side).len() as u32 },
        };
        start..end
    }

    fn word_at(&self, place: Place, side: Option<Side>) -> Range<Place> {
        let Some(sheet) = self.sheet() else { return place..place };
        let word = motion::word_at(sheet.at(place.flat, side), place.byte as usize);
        let at = |byte: usize| Place { flat: place.flat, byte: byte as u32 };
        at(word.start)..at(word.end)
    }

    fn unit_at(&self, unit: Unit, place: Place, side: Option<Side>) -> Range<Place> {
        match unit {
            Unit::Character => place..place,
            Unit::Word => self.word_at(place, side),
            Unit::Line => self.line_at(place, side),
        }
    }

    /// Pressing the other button outside of what is selected puts the caret there.
    pub fn put_caret_for_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.as_ref().filter(|_| self.has_caret()) else { return };
        if self.columns().is_some() {
            return;
        }
        let Some(hit) = surface::place_at(self, shown, at, None, window) else { return };
        let old = self.selection.filter(|old| old.side == hit.side);
        if !old.is_some_and(|old| old.range().contains(&hit.place)) {
            self.selection = Some(Selection { anchor: hit.place, head: hit.place, side: hit.side });
            cx.notify();
        }
    }

    pub fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else { return };
        let Some(spot) = surface::place_at(self, shown, event.position, None, window) else { return };
        let side = spot.side;
        let unit = match event.click_count {
            _ if spot.is_number && self.has_caret() => Unit::Line,
            1 => Unit::Character,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        self.goal = None;
        if let Some((block, _)) = spot.fold.filter(|_| event.click_count == 1) {
            self.toggle_fold(block, event.modifiers.shift, cx);
            return;
        }
        // As with the middle button of the mouse, and with Alt from the caret.
        if self.has_caret() && (event.modifiers.alt || event.button == MouseButton::Middle) {
            self.start_columns(&spot, event.position, event.modifiers.shift, cx);
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        let first = self.unit_at(unit, spot.place, side);
        let old = self.selection.filter(|old| event.modifiers.shift && old.side == side);
        self.selection = Some(match old {
            Some(old) => Selection { head: spot.place, ..old },
            None => Selection { anchor: first.start, head: first.end, side },
        });
        let first = old.map_or(first, |old| old.anchor..old.anchor);
        self.drag = Some(Drag::Select { unit, first, at: event.position });
        cx.notify();
    }

    /// Whether the mouse is held on something here.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn mouse_move(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.drag {
            Some(Drag::Select { at: to, .. }) => {
                *to = at;
                self.select_to(at, window, cx);
            }
            Some(Drag::Columns { at: to }) => {
                *to = at;
                self.pull_columns(at, window, cx);
            }
            Some(Drag::Edge { region, above, from, shown, moved }) => {
                let way = if *above { at.y - *from } else { *from - at.y };
                *moved |= way.abs() > px(2.);
                if !*moved {
                    return;
                }
                let lines = (f32::from(way) / ROW).round() as i64 + i64::from(*shown);
                let (region, above) = (*region, *above);
                self.set_edge(region, above, lines.clamp(0, i64::from(u32::MAX)) as u32, cx);
            }
            Some(Drag::Divider) => {
                let view = self.scroll.view();
                let ratio = (at.x - view.origin.x) / view.size.width.max(px(1.));
                self.set_ratio(ratio, cx);
            }
            None => {}
        }
    }

    fn select_to(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(shown), Some(selection)) = (&self.shown, self.selection) else { return };
        let Some(Drag::Select { unit, first, .. }) = &self.drag else { return };
        let Some(spot) = surface::place_at(self, shown, at, Some(selection.side), window) else { return };
        let part = self.unit_at(*unit, spot.place, selection.side);
        let (anchor, head) =
            if part.start < first.start || (part.start == first.start && spot.place < first.start) {
                (first.end, part.start)
            } else {
                (first.start, part.end.max(first.end))
            };
        let new = Selection { anchor, head, side: selection.side };
        if new != selection {
            self.selection = Some(new);
            cx.notify();
        }
    }

    pub fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if let Some(Drag::Edge { region, above, shown, moved: false, .. }) = self.drag.take() {
            self.set_edge(region, above, shown.saturating_add(MORE), cx);
        }
        cx.notify();
    }

    /// With the mouse held outside, the text comes to it.
    fn keep_dragging(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Drag::Select { at, .. } | Drag::Columns { at }) = self.drag else { return };
        let view = self.scroll.view();
        let beyond =
            |at: Pixels, from: Pixels, to: Pixels| f32::from((at - to).max(px(0.)) - (from - at).max(px(0.)));
        let (dx, dy) = (beyond(at.x, view.left(), view.right()), beyond(at.y, view.top(), view.bottom()));
        if dx == 0. && dy == 0. {
            return;
        }
        let (x, y) = self.scroll.at();
        self.scroll.set(x + f64::from(dx / 4.), y + f64::from(dy / 4.));
        if self.scroll.at() == (x, y) {
            return;
        }
        self.select_to(at, window, cx);
        self.pull_columns(at, window, cx);
        window.on_next_frame({
            let this = cx.entity().downgrade();
            move |_, cx| drop(this.update(cx, |_, cx| cx.notify()))
        });
    }

    // ---- selecting and copying ----

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet() else { return };
        let side = self.side();
        self.selection = Some(Selection { anchor: sheet.first(side), head: sheet.last(side), side });
        cx.notify();
    }

    /// What Ctrl+C puts on the clipboard: what is selected, or else the line.
    pub fn copied(&self, removed: bool) -> Option<String> {
        if self.columns().is_some() {
            return self.copied_columns();
        }
        let (sheet, selection) = (self.sheet()?, self.selection?);
        if !selection.is_empty() {
            return Some(sheet.copied(selection.range(), selection.side, removed));
        }
        if !self.has_caret() {
            return None;
        }
        let line = self.line_at(selection.head, selection.side);
        let last = if line.end.byte == 0 && line.end.flat > line.start.flat { "" } else { "\r\n" };
        Some(sheet.copied(line, selection.side, false) + last)
    }

    /// Whether Ctrl+C would copy anything.
    pub fn can_copy(&self) -> bool {
        if self.columns().is_some() {
            return self.has_columns_to_copy();
        }
        let (Some(sheet), Some(selection)) = (self.sheet(), self.selection) else { return false };
        match selection.is_empty() {
            true => self.has_caret(),
            false => sheet.has_text(selection.range(), selection.side),
        }
    }

    pub fn copy(&self, removed: bool, cx: &mut Context<Self>) {
        if let Some(text) = self.copied(removed).filter(|text| !text.is_empty()) {
            crate::clipboard::copy(text, cx, |_| ());
        }
    }

    /// The web address that the caret is in.
    pub fn link(&self) -> Option<SharedString> {
        let selection = self.selection.filter(|_| self.has_caret())?;
        let line = self.sheet()?.at(selection.head.flat, selection.side);
        let byte = selection.head.byte as usize;
        let links = surface::links_in(line, &(byte.saturating_sub(1)..byte + 1));
        let link = links.into_iter().find(|link| link.start <= byte && byte <= link.end)?;
        Some(line.get(link)?.to_owned().into())
    }

    /// Selects something and makes sure that it is seen.
    pub fn go_to(&mut self, range: Range<Place>, side: Option<Side>, cx: &mut Context<Self>) {
        self.selection = Some(Selection { anchor: range.start, head: range.end, side });
        self.goal = None;
        self.unhide(range.start, side);
        self.unhide(range.end, side);
        self.aim = Some(Aim::Middle(range.end));
        cx.notify();
    }

    /// Shows a hidden line and those between it and the nearer end of the bar.
    fn unhide(&mut self, place: Place, side: Option<Side>) {
        let Some(shown) = &mut self.shown else { return };
        if !shown.rows.is_hidden(place.flat) {
            return;
        }
        if !shown.rows.sheet.is_diff() {
            shown.rows.open_to(place.flat);
            shown.rows.arrange();
        } else if let Some((side, line)) = shown.rows.sheet.line(place.flat, side) {
            shown.rows.reveal.show_line(side, line, Edge::Nearer);
            shown.rows.arrange();
        }
    }

    /// Goes to a line by its number, which counts from 1.
    pub fn go_to_line(&mut self, number: u32, cx: &mut Context<Self>) {
        let side = self.side();
        let Some(sheet) = self.sheet() else { return };
        let of = side.unwrap_or(Side::New);
        let line = number.clamp(1, sheet.text(of).len().max(1)) - 1;
        if let Some(flat) = sheet.flat_of(of, line) {
            let place = Place { flat, byte: 0 };
            self.go_to(place..place, side, cx);
        }
    }

    /// To the next change, or the one before.
    pub fn go_to_change(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet().filter(|sheet| sheet.is_diff()) else { return };
        let side = self.side();
        let start = |change: &gud_diff::Change| {
            let has_old = !change.old.is_empty() && !sheet.diff.is_new;
            let of = side.unwrap_or(if has_old { Side::Old } else { Side::New });
            let lines = if of == Side::Old { &change.old } else { &change.new };
            // Where this side has nothing of it, to the line after the place.
            sheet.flat_of(of, lines.start.min(sheet.text(of).len().saturating_sub(1)))
        };
        let mut starts = sheet.diff.changes.iter().filter_map(start);
        let now = self.selection.map(|selection| selection.head.flat);
        let flat = match (now, down) {
            (Some(now), true) => starts.find(|&flat| flat > now),
            (Some(now), false) => starts.rfind(|&flat| flat < now),
            (None, true) => starts.next(),
            (None, false) => starts.next_back(),
        };
        let all = || sheet.diff.changes.iter().filter_map(start);
        // After the last one comes the first again.
        if let Some(flat) = flat.or_else(|| if down { all().next() } else { all().next_back() }) {
            let place = Place { flat, byte: 0 };
            self.go_to(place..place, side, cx);
        }
    }

    // ---- the keyboard ----

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.finder.is_focused(window, cx) {
            return;
        }
        let Modifiers { control, alt, shift, .. } = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let page = (f64::from(self.scroll.view().size.height) / f64::from(ROW)).floor().max(1.);
        if !matches!(key, "control" | "shift" | "alt") && self.chord.take().is_some() {
            if let Some(fold) = folds::after_chord(key).filter(|_| control && !alt) {
                self.fold(fold, cx);
            }
            cx.stop_propagation();
            return;
        }
        if control && alt && shift && self.has_caret() && self.step_columns(key, page as i32, window, cx) {
            cx.stop_propagation();
            return;
        }
        match (key, control, alt) {
            ("f", true, false) if !shift => self.open_finder(window, cx),
            ("g", true, false) if self.has_caret() => self.open_go_to(window, cx),
            ("f3", _, false) => self.next_match(!shift, window, cx),
            ("\\" | "|", true, false) if (shift || key == "|") && self.has_caret() => self.go_to_bracket(cx),
            ("f7", false, false) => self.go_to_change(!shift, cx),
            ("a", true, false) => self.select_all(cx),
            ("c", true, false) | ("insert", true, false) => self.copy(false, cx),
            ("l", true, false) if self.has_caret() => {
                if let Some(old) = self.selection {
                    let line = self.line_at(old.head, old.side);
                    let head = line.end;
                    let anchor = if old.is_empty() { line.start } else { old.anchor };
                    self.selection = Some(Selection { anchor, head, ..old });
                    self.aim = Some(Aim::Near(head));
                    cx.notify();
                }
            }
            ("k", true, false) if !shift && self.can_fold() => self.wait_for_chord(cx),
            ("[" | "{", true, false) if (shift || key == "{") && self.can_fold() => {
                self.fold(Fold::Close, cx)
            }
            ("]" | "}", true, false) if (shift || key == "}") && self.can_fold() => self.fold(Fold::Open, cx),
            ("up", true, false) => self.scroll_by(-1., cx),
            ("down", true, false) => self.scroll_by(1., cx),
            // With Shift they move the tab of the repository.
            ("pageup" | "pagedown", true, false) if shift => return,
            ("pageup", ..) if control || alt => self.scroll_by(-page, cx),
            ("pagedown", ..) if control || alt => self.scroll_by(page, cx),
            ("escape", false, false) if self.finder.is_open() => self.close_bar(window, cx),
            ("menu", ..) => self.open_menu(None, window, cx),
            ("f10", false, false) if shift => self.open_menu(None, window, cx),
            _ => {
                let Some(step) = motion::step(key, control, alt, page as u32) else { return };
                if !self.has_caret() && !(shift && self.selection.is_some()) {
                    self.scroll_as_page(key, control, cx);
                } else {
                    self.go(step, shift, window, cx);
                }
            }
        }
        cx.stop_propagation();
    }

    /// Not for ever: by then nobody remembers it, and a key would do nothing.
    fn wait_for_chord(&mut self, cx: &mut Context<Self>) {
        let time = cx.background_executor().timer(CHORD);
        self.chord = Some(cx.spawn(async move |this, cx| {
            time.await;
            let _ = this.update(cx, |this, _| this.chord = None);
        }));
    }

    /// Hunks and blame have no caret: the keys scroll them, as a web page.
    fn scroll_as_page(&mut self, key: &str, control: bool, cx: &mut Context<Self>) {
        let (x, y) = self.scroll.at();
        let page = f64::from(self.scroll.view().size.height) * 0.875;
        let (x, y) = match key {
            "up" => (x, y - 40.),
            "down" => (x, y + 40.),
            "left" if !control => (x - 40., y),
            "right" if !control => (x + 40., y),
            "pageup" => (x, y - page),
            "pagedown" => (x, y + page),
            "home" => (x, 0.),
            "end" => (x, f64::MAX),
            _ => return,
        };
        self.scroll.set(x, y);
        cx.notify();
    }

    fn go(&mut self, step: motion::Step, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.side();
        let old = self.selection.unwrap_or_else(|| {
            let start = self.sheet().map(|sheet| sheet.first(side)).unwrap_or_default();
            Selection { anchor: start, head: start, side }
        });
        let Some(shown) = &self.shown else { return };
        let range = old.range();
        let head = match step {
            // They only end a selection.
            motion::Step::Left if !extend && !old.is_empty() => range.start,
            motion::Step::Right if !extend && !old.is_empty() => range.end,
            motion::Step::Rows(rows) => {
                let goal = self
                    .goal
                    .or_else(|| Some(surface::spot(&self.lanes, &shown.rows, old.head, old.side, window)?.x));
                self.goal = goal;
                surface::rows_away(&self.lanes, &shown.rows, old, rows, goal.unwrap_or(0.), window)
            }
            motion::Step::RowStart | motion::Step::RowEnd => {
                let is_end = step == motion::Step::RowEnd;
                surface::end_of_row(&self.lanes, &shown.rows, old, is_end)
            }
            _ => self.over_folds(motion::moved(&shown.rows.sheet, old.head, old.side, step), step),
        };
        if !matches!(step, motion::Step::Rows(_)) {
            self.goal = None;
        }
        self.selection = Some(Selection { anchor: if extend { old.anchor } else { head }, head, ..old });
        self.unhide(head, old.side);
        self.aim = Some(Aim::Near(head));
        cx.notify();
    }

    /// The side that a click or a search belongs to.
    pub fn side(&self) -> Option<Side> {
        let chosen = self.selection.and_then(|selection| selection.side);
        self.is_split().then(|| chosen.unwrap_or(Side::New))
    }
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let finder = self.render_finder(cx);
        div()
            .id("code")
            .test_support()
            .role(Role::Document)
            .aria_label(self.label.clone())
            .key_context("Code")
            .track_focus(&self.focus.clone().tab_stop(true))
            .on_key_down(cx.listener(Self::key))
            // With Ctrl links can be pressed, which the mouse shows.
            .on_modifiers_changed(cx.listener(|_, _, _, cx| cx.notify()))
            .relative()
            .size_full()
            .overflow_hidden()
            .child(Surface::new(cx.entity()))
            .child(Scrollbar::new(&self.scroll))
            .child(self.render_ruler(cx))
            .children(finder)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, Modifiers, MouseButton, TestAppContext, WindowHandle};
    use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
    use gud_diff::Text;

    use super::*;
    use crate::code::words::Word;

    struct Holder(Entity<Pane>);

    impl Render for Holder {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    fn open(sheet: Sheet, cx: &mut TestAppContext) -> (WindowHandle<Holder>, Entity<Pane>) {
        open_as_wide(400., sheet, cx)
    }

    fn open_as_wide(
        width: f32,
        sheet: Sheet,
        cx: &mut TestAppContext,
    ) -> (WindowHandle<Holder>, Entity<Pane>) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::texts::init(Some("en"), cx);
        });
        let window = cx.open_window(size(px(width), px(300.)), |window, cx| {
            let pane = cx.new(|cx| Pane::new(window, cx));
            pane.update(cx, |pane, cx| pane.show("a".into(), Arc::new(sheet), cx));
            Holder(pane)
        });
        let pane = window.read_with(cx, |holder, _| holder.0.clone()).unwrap();
        (window, pane)
    }

    /// Only here, because the whole view would open the browser.
    #[gpui_kit::test]
    fn ctrl_and_a_click_open_a_web_address(cx: &mut TestAppContext) {
        let url = "https://example.com/a";
        let (window, pane) = open(Sheet::file("a.ts", Text::new(format!("see {url}, or not"))), cx);
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let of = opened.clone();
        let _events = cx.update(|cx| {
            cx.subscribe(&pane, move |_, event: &PaneEvent, _| {
                if let PaneEvent::Link(url) = event {
                    of.borrow_mut().push(url.to_string());
                }
            })
        });
        let mut with = |act: &mut dyn FnMut(&mut Window, &mut gpui::App)| {
            cx.update_window(window.into(), |_, window, cx| act(window, cx)).unwrap();
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.render_frame(cx)).unwrap();
            cx.run_until_parked();
        };
        let mut at = Point::default();
        with(&mut |window, _| at = window.find_by_label(url).bounds().center());
        for control in [false, true] {
            with(&mut |window, cx| {
                window.change_modifiers(Modifiers { control, ..Default::default() }, cx);
            });
            with(&mut |window, cx| window.pointer_move(at, None, cx));
            with(&mut |window, cx| window.pointer_down(at, MouseButton::Left, cx));
            with(&mut |window, cx| window.pointer_up(at, MouseButton::Left, cx));
            assert_eq!(opened.borrow().len(), usize::from(control));
        }
        assert_eq!(*opened.borrow(), [url]);
        // The menu has it for the keyboard: the caret is in it now.
        assert_eq!(pane.read_with(cx, |pane, _| pane.link()).as_deref(), Some(url));
        pane.update(cx, |pane, cx| pane.go_to_line(1, cx));
        assert_eq!(pane.read_with(cx, |pane, _| pane.link()), None);
    }

    #[gpui_kit::test]
    fn a_message_is_wrapped_and_selected(cx: &mut TestAppContext) {
        let text = "fatal: ".repeat(20) + "\nend";
        let (window, pane) = open(Sheet::message(&text), cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.focus(&pane.focus_handle(cx), cx);
            window.render_frame(cx);
            window.press("ctrl-a", cx);
        })
        .unwrap();
        cx.run_until_parked();
        pane.read_with(cx, |pane, _| {
            assert_eq!(pane.copied(false), Some(text.replace('\n', "\r\n")));
            let shown = pane.shown.as_ref().unwrap();
            assert!(shown.rows.height() > 3. * 14., "{}", shown.rows.height());
            assert_eq!(pane.lanes().content_width(&shown.rows), 400.);
        });
    }

    #[gpui_kit::test]
    fn a_hunk_that_is_being_staged_is_followed(cx: &mut TestAppContext) {
        let hunk = |n: u32| gud_app::diffs::HunkView {
            header: format!("@@ -{n} +{n} @@"),
            lines: vec![format!("+{n}")],
        };
        let sheet = |all: &[u32]| Sheet::hunks(all.iter().map(|&n| hunk(n)).collect(), true);
        let (window, pane) = open(sheet(&[1, 2, 3]), cx);
        cx.update_window(window.into(), |_, _, cx| {
            pane.update(cx, |pane, cx| {
                let first = pane.start_staging(0, cx);
                pane.start_staging(2, cx);
                pane.end_staging(first);
                pane.replace(Arc::new(sheet(&[2, 3])), cx);
                // The first is gone, and the other one moved.
                assert_eq!([0, 1].map(|n| pane.is_staging(n)), [false, true]);
                pane.settle_staging(cx);
                assert!(pane.is_staging(1), "it is not done yet");
            });
        })
        .unwrap();
    }

    fn compare(old: &str, new: &str) -> Sheet {
        let (old, new) = (Text::new(old), Text::new(new));
        let go_on = std::sync::atomic::AtomicBool::new(false);
        let diff = gud_diff::diff(&old, &new, &Default::default(), &go_on).unwrap();
        Sheet::diff("a.ts", old, new, diff)
    }

    fn lines(range: Range<u32>, changed: &[u32], word: &str) -> String {
        let word = |n: &u32| if changed.contains(n) { word } else { "same" };
        range.map(|n| format!("let {} {n}\n", word(&n))).collect()
    }

    /// Changes something, and then draws until nothing more comes.
    fn after<R>(
        window: WindowHandle<Holder>,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Pane, &mut Window, &mut Context<Pane>) -> R,
    ) -> R {
        let mut act = Some(act);
        let mut result = None;
        for _ in 0..3 {
            cx.update_window(window.into(), |view, window, cx| {
                if let Some(act) = act.take() {
                    let pane = view.downcast::<Holder>().unwrap().read(cx).0.clone();
                    result = Some(pane.update(cx, |pane, cx| act(pane, window, cx)));
                }
                window.render_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
        result.unwrap()
    }

    /// How many matches are marked in what is seen of each lane, and which of
    /// how many is the selected one.
    fn found(pane: &Pane) -> (Vec<usize>, Option<usize>, usize) {
        let rows = &pane.shown.as_ref().unwrap().rows;
        let marked = pane.lanes().all().iter().map(|lane| {
            let of = |row: usize| match rows.get(row) {
                Content::Line(old, new) => {
                    if lane.side == Some(Side::Old) {
                        old
                    } else {
                        new
                    }
                }
                Content::Bar(_) => None,
            };
            let flats = pane.visible().filter_map(of);
            flats.map(|flat| pane.finder.matches_in(flat, lane.side).count()).sum()
        });
        (marked.collect(), pane.finder.chosen(pane.selection()), pane.finder.count())
    }

    fn look_for(pane: &mut Pane, text: &str, window: &mut Window, cx: &mut Context<Pane>) {
        pane.finder.set_text(text);
        pane.open_finder(window, cx);
    }

    #[gpui_kit::test]
    fn the_search_follows_the_number_of_sides(cx: &mut TestAppContext) {
        let sheet = compare(&lines(0..8, &[4, 5], "old"), &lines(0..8, &[4], "new"));
        // Eight lines, and two removed ones between them.
        let (window, _) = open_as_wide(1000., sheet, cx);
        after(window, cx, |pane, window, cx| look_for(pane, "let", window, cx));
        after(window, cx, |pane, window, cx| pane.next_match(true, window, cx));
        after(window, cx, |pane, window, cx| pane.next_match(true, window, cx));
        assert_eq!(after(window, cx, |pane, _, _| found(pane)), (vec![10], Some(1), 10));

        after(window, cx, |pane, _, cx| pane.set_split(true, cx));
        let (marked, chosen, count) = after(window, cx, |pane, _, _| found(pane));
        assert_eq!((marked, chosen, count), (vec![0, 8], Some(1), 8), "the same one");
        after(window, cx, |pane, window, cx| pane.next_match(true, window, cx));
        assert_eq!(after(window, cx, |pane, _, _| found(pane).1), Some(2));

        after(window, cx, |pane, _, cx| pane.set_split(false, cx));
        assert_eq!(after(window, cx, |pane, _, _| found(pane)), (vec![10], Some(2), 10));
        // A removed line is one of the old file, so that is where it goes on.
        for _ in 0..2 {
            after(window, cx, |pane, window, cx| pane.next_match(true, window, cx));
        }
        let head =
            after(window, cx, |pane, _, _| pane.sheet().unwrap().flat(pane.selection().unwrap().head.flat));
        assert_eq!((head.old, head.new), (4, NONE));
        after(window, cx, |pane, _, cx| pane.set_split(true, cx));
        assert_eq!(after(window, cx, |pane, _, _| found(pane)), (vec![8, 0], Some(4), 8));
    }

    #[gpui_kit::test]
    fn the_search_is_right_when_the_room_changes(cx: &mut TestAppContext) {
        let sheet = compare(&lines(0..8, &[4], "old"), &lines(0..8, &[4], "new"));
        let (window, _) = open_as_wide(SPLIT, sheet, cx);
        after(window, cx, |pane, window, cx| {
            pane.set_split(true, cx);
            look_for(pane, "let", window, cx);
            pane.next_match(true, window, cx);
        });
        assert_eq!(after(window, cx, |pane, _, _| found(pane)), (vec![0, 8], Some(0), 8));
        for (width, marked) in [(SPLIT - 1., vec![9]), (SPLIT, vec![0, 8])] {
            cx.simulate_window_resize(window.into(), size(px(width), px(300.)));
            after(window, cx, |_, _, _| ());
            let all = marked.iter().sum();
            assert_eq!(after(window, cx, |pane, _, _| found(pane)), (marked, Some(0), all), "{width}");
        }
    }

    #[gpui_kit::test]
    fn the_search_is_right_in_another_kind_of_file(cx: &mut TestAppContext) {
        let diff = || compare("let a\nold\n", "let a\nlet b\n");
        let hunk = gud_app::diffs::HunkView {
            header: "@@ -1 +1 @@".into(),
            lines: vec!["-let a".into(), "+let b".into(), "+let c".into()],
        };
        let (window, _) = open_as_wide(1000., diff(), cx);
        after(window, cx, |pane, window, cx| {
            pane.set_split(true, cx);
            look_for(pane, "let", window, cx);
        });
        assert_eq!(after(window, cx, |pane, _, _| found(pane).0), [0, 2]);
        let hunks = Arc::new(Sheet::hunks(vec![hunk], true));
        after(window, cx, |pane, _, cx| {
            pane.show("b".into(), hunks, cx);
            assert_eq!(pane.side(), None, "also before it is drawn");
        });
        assert_eq!(after(window, cx, |pane, _, _| found(pane)), (vec![3], None, 3));
        after(window, cx, |pane, window, cx| pane.next_match(true, window, cx));
        assert_eq!(after(window, cx, |pane, _, _| found(pane).1), Some(0));
        // And back, where the keys are faster than the picture.
        after(window, cx, |pane, window, cx| {
            pane.show("a".into(), Arc::new(diff()), cx);
            pane.next_match(true, window, cx);
            pane.next_match(true, window, cx);
        });
        assert_eq!(after(window, cx, |pane, _, _| found(pane)), (vec![0, 2], Some(1), 2));
    }

    #[gpui_kit::test]
    fn an_edge_follows_the_mouse_however_slow_it_is(cx: &mut TestAppContext) {
        let old = lines(0..200, &[], "");
        let (window, pane) = open_as_wide(1000., compare(&old, &lines(0..200, &[100], "new")), cx);
        for above in [true, false] {
            let shown = |pane: &Pane| {
                let (over, under) = pane.shown.as_ref().unwrap().rows.reveal.regions()[0].shown();
                if above {
                    over
                } else {
                    under
                }
            };
            let start = px(200.);
            after(window, cx, |pane, _, cx| pane.pull_edge(0, above, start, cx));
            // To 160 pixels, back to where it began, and beyond that.
            let steps = (1..=40).chain((-5..40).rev());
            for step in steps {
                let way = 4. * step as f32;
                let at = point(px(300.), if above { start + px(way) } else { start - px(way) });
                let shown = after(window, cx, |pane, window, cx| {
                    pane.mouse_move(at, window, cx);
                    shown(pane)
                });
                let lines = (way / ROW).round().max(0.) as u32;
                assert_eq!(shown, lines, "after {way} pixels, above: {above}");
            }
            // Within a line there is nothing to draw.
            let count = Rc::new(Cell::new(0));
            let of = count.clone();
            let _changes = cx.update(|cx| cx.observe(&pane, move |_, _| of.set(of.get() + 1)));
            for (y, drawn) in [(-1., 0), (1., 0), (0., 0), (if above { 9. } else { -9. }, 1)] {
                count.set(0);
                after(window, cx, |pane, window, cx| {
                    pane.mouse_move(point(px(300.), start + px(y)), window, cx);
                });
                assert_eq!(count.get(), drawn, "{y}");
            }
            after(window, cx, |pane, _, cx| pane.mouse_up(cx));
            assert_eq!(after(window, cx, |pane, _, _| shown(pane)), 1, "it was no click");
        }
    }

    #[gpui_kit::test]
    fn nothing_is_drawn_again_when_no_hunk_was_staged(cx: &mut TestAppContext) {
        let hunk = gud_app::diffs::HunkView { header: "@@ -1 +1 @@".into(), lines: vec!["+a".into()] };
        let (_window, pane) = open(Sheet::hunks(vec![hunk], true), cx);
        let count = Rc::new(Cell::new(0));
        let of = count.clone();
        let _changes = cx.update(|cx| cx.observe(&pane, move |_, _| of.set(of.get() + 1)));
        let mut told = |act: &mut dyn FnMut(&mut Pane, &mut Context<Pane>)| {
            count.set(0);
            pane.update(cx, |pane, cx| act(pane, cx));
            cx.run_until_parked();
            count.get()
        };
        assert_eq!(told(&mut |pane, cx| pane.settle_staging(cx)), 0);
        let mut id = 0;
        assert_eq!(told(&mut |pane, cx| id = pane.start_staging(0, cx)), 1);
        assert_eq!(told(&mut |pane, cx| pane.settle_staging(cx)), 0, "it is not done yet");
        assert_eq!(told(&mut |pane, _| pane.end_staging(id)), 0);
        assert_eq!(told(&mut |pane, cx| pane.settle_staging(cx)), 1, "its button can be pressed again");
    }

    #[gpui_kit::test]
    fn each_side_is_searched_on_its_own(cx: &mut TestAppContext) {
        let sheet = compare(&lines(0..8, &[2, 4], "old"), &lines(0..8, &[4], "new"));
        let (window, _) = open_as_wide(1000., sheet, cx);
        after(window, cx, |pane, window, cx| {
            pane.set_split(true, cx);
            look_for(pane, "let", window, cx);
        });
        let of = |line: u32, side| {
            move |pane: &mut Pane, _: &mut Window, _: &mut Context<Pane>| {
                let flat = pane.sheet().unwrap().flat_of(side, line).unwrap();
                let place = |byte| Place { flat, byte };
                pane.selection = Some(Selection { anchor: place(0), head: place(3), side: Some(side) });
                found(pane)
            }
        };
        assert_eq!(after(window, cx, of(1, Side::New)).1, Some(1));
        // The same place of the other file is none of what is marked.
        assert_eq!(after(window, cx, of(1, Side::Old)), (vec![0, 8], None, 8));
        after(window, cx, |pane, window, cx| pane.next_match(true, window, cx));
        assert_eq!(after(window, cx, |pane, _, _| found(pane)), (vec![8, 0], Some(2), 8));
        after(window, cx, |pane, window, cx| pane.next_match(false, window, cx));
        assert_eq!(after(window, cx, |pane, _, _| found(pane).1), Some(1));
    }

    #[gpui_kit::test]
    fn a_search_in_a_part_ends_with_its_box(cx: &mut TestAppContext) {
        let (window, _) = open_as_wide(1000., Sheet::file("a.ts", Text::new(lines(0..8, &[], ""))), cx);
        after(window, cx, |pane, window, cx| {
            let place = |flat, byte| Place { flat, byte };
            pane.selection = Some(Selection { anchor: place(1, 0), head: place(2, 5), side: None });
            look_for(pane, "let", window, cx);
            pane.set_option(Word::Within, cx);
        });
        assert_eq!(after(window, cx, |pane, _, _| found(pane)), (vec![2], Some(0), 2));
        after(window, cx, |pane, window, cx| pane.close_bar(window, cx));
        for _ in 0..3 {
            after(window, cx, |pane, window, cx| pane.next_match(true, window, cx));
        }
        let selection = after(window, cx, |pane, _, _| pane.selection().unwrap());
        assert_eq!(selection.head.flat, 4, "it goes on behind what was selected");
    }

    #[gpui_kit::test]
    fn what_is_typed_is_found_in_newer_hunks_too(cx: &mut TestAppContext) {
        let hunk = |n: u32| gud_app::diffs::HunkView {
            header: "@@ -1 +1 @@".into(),
            lines: vec![format!("+let {n}")],
        };
        let (window, _) = open(Sheet::hunks(vec![hunk(1)], true), cx);
        after(window, cx, |pane, window, cx| look_for(pane, "let", window, cx));
        after(window, cx, |pane, _, cx| {
            // Typed, and the file changes before the first search has ended.
            pane.search(vec![finder::Step::Here], cx);
            pane.replace(Arc::new(Sheet::hunks(vec![hunk(1), hunk(2)], true)), cx);
        });
        assert_eq!(after(window, cx, |pane, _, _| found(pane)), (vec![2], Some(0), 2));
    }

    #[gpui_kit::test]
    fn keys_go_to_changes_and_lines_of_one_side(cx: &mut TestAppContext) {
        // One line is changed, one is gone, and so is the last one.
        let old = "a\nb\nc\nd\ne\nf\ng\n";
        let (window, _) = open_as_wide(1000., compare(old, "a\nB\nc\ne\nf"), cx);
        after(window, cx, |pane, _, cx| pane.set_split(true, cx));
        let mut goes = |act: &dyn Fn(&mut Pane, &mut Context<Pane>)| {
            after(window, cx, |pane, _, cx| act(pane, cx));
            after(window, cx, |pane, _, _| {
                let selection = pane.selection().unwrap();
                (selection.side, pane.sheet().unwrap().at(selection.head.flat, selection.side).to_owned())
            })
        };
        let new = |line: &str| (Some(Side::New), line.to_owned());
        assert_eq!(goes(&|pane, cx| pane.go_to_change(true, cx)), new("B"));
        assert_eq!(goes(&|pane, cx| pane.go_to_change(true, cx)), new("e"), "after the one that is gone");
        assert_eq!(goes(&|pane, cx| pane.go_to_change(true, cx)), new("f"), "there is nothing after it");
        assert_eq!(goes(&|pane, cx| pane.go_to_change(true, cx)), new("B"));
        assert_eq!(goes(&|pane, cx| pane.go_to_line(4, cx)), new("e"));
    }

    #[gpui_kit::test]
    fn the_box_for_searching_fits(cx: &mut TestAppContext) {
        for (width, field, has_count) in [(290., 70., false), (400., 111., true), (1000., 200., true)] {
            let (window, _) = open_as_wide(width, Sheet::file("a.ts", Text::new("let a\n")), cx);
            after(window, cx, |pane, window, cx| look_for(pane, "let", window, cx));
            let all = cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(!window.find_all_by_label("? of 1").is_empty(), has_count, "{width}");
                let of = |label| window.find_by_label(label).bounds();
                // The box and the text in its field have the same name.
                let all = window.find_all_by_label("Find").into_iter().map(|one| one.bounds());
                let text = all.min_by_key(|bounds| f32::from(bounds.size.width) as i32).unwrap();
                (text, of("Match case"), of("Previous match"), of("Close the search"))
            });
            let (text, case, previous, close) = all.unwrap();
            assert_eq!(text.size.width, px(field - 20.), "{width}");
            assert!(text.left() > px(0.), "{width}: the field is seen");
            let count = if has_count { 69. } else { 0. };
            assert_eq!(previous.left() - case.left(), px(69. + count), "{width}: no button is squeezed");
            assert_eq!(close.right(), px(width - 18. - 7.), "{width}: beside the scrollbar");
        }
    }

    /// What a user may do in any order, and what is true whenever nothing moves.
    #[gpui_kit::test]
    fn everything_fits_together_in_any_order(cx: &mut TestAppContext) {
        let old = lines(0..90, &[10, 11, 40, 70], "old");
        let new = lines(0..90, &[10, 40, 41], "new").replace("let same 60\n", "") + &"let long ".repeat(40);
        let sheets = move |n: u32| {
            Arc::new(match n {
                0..=4 => compare(&old, &new),
                5 => compare("", "let a\nlet b\n"),
                6 => Sheet::file("a.ts", Text::new(new.clone())),
                7 => Sheet::message("let it be\nfatal"),
                _ => {
                    let hunk = |n: u32| gud_app::diffs::HunkView {
                        header: format!("@@ -{n} +{n} @@"),
                        lines: vec![format!("-let {n}"), format!("+let new {n}")],
                    };
                    Sheet::hunks((1..=n).map(hunk).collect(), true)
                }
            })
        };
        let mut seed = 7u32;
        let mut any = |most: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % most
        };
        let (window, _) = open_as_wide(900., Arc::into_inner(sheets(0)).unwrap(), cx);
        let mut done = Vec::new();
        for _ in 0..500 {
            let (what, n) = (any(18), any(60));
            done.push((what, n));
            if what == 0 {
                let width = [300., 599., 600., 900., 1200.][n as usize % 5];
                cx.simulate_window_resize(window.into(), size(px(width), px(300.)));
            }
            let sheet = sheets(n % 10);
            after(window, cx, |pane, window, cx| match what {
                1 => pane.show("a".into(), sheet, cx),
                2 => {
                    if matches!(sheet.kind, Kind::Hunks(_)) {
                        pane.replace(sheet, cx);
                    }
                }
                3 | 4 => pane.set_split(n % 3 > 0, cx),
                5 => look_for(pane, ["let", "new", "nothing", "l.*g"][n as usize % 4], window, cx),
                6 => pane.close_bar(window, cx),
                7 | 8 => pane.next_match(n % 3 > 0, window, cx),
                9 => {
                    let words = [Word::Case, Word::Whole, Word::Regex, Word::Within];
                    pane.set_option(words[n as usize % 4], cx);
                }
                10 => pane.go_to_change(n % 3 > 0, cx),
                11 => pane.go_to_line(n * 2, cx),
                12 => pane.select_all(cx),
                13 => pane.show_more(n % 3, n % 2 == 0, window, cx),
                14 => pane.fold_region(n % 3, window, cx),
                15 | 16 => {
                    let at = point(px(7. * n as f32), px(290. - 3. * n as f32));
                    if what == 15 {
                        let click_count = n as usize % 3 + 1;
                        pane.mouse_down(
                            &MouseDownEvent { position: at, click_count, ..Default::default() },
                            window,
                            cx,
                        );
                    } else {
                        pane.pull_edge(n % 3, n % 2 == 0, px(150.), cx);
                    }
                    pane.mouse_move(at + point(px(40.), px(60.)), window, cx);
                    pane.mouse_up(cx);
                }
                17 => {
                    let step =
                        [motion::Step::Left, motion::Step::Rows(9), motion::Step::RowEnd][n as usize % 3];
                    pane.go(step, n % 2 == 0, window, cx);
                }
                _ => {}
            });
            after(window, cx, |pane, _, _| {
                let last = &done[done.len().saturating_sub(6)..];
                let rows = &pane.shown.as_ref().unwrap().rows;
                let is_split = pane.lanes().is_split();
                assert_eq!(rows.is_split(), is_split, "{last:?}");
                let selection = pane.selection();
                assert!(selection.is_none_or(|one| one.side.is_some() == is_split), "{selection:?} {last:?}");
                pane.finder.is_right(&rows.sheet, is_split, last);
                pane.copied(false);
                let goes = match what {
                    7 | 8 => pane.finder.is_open() && pane.finder.count() > 0,
                    10 => rows.sheet.is_diff(),
                    11 => true,
                    _ => false,
                };
                let Some(head) = selection.map(|one| one.head).filter(|_| goes) else { return };
                let row = rows.row_of(head.flat);
                assert!(!rows.is_hidden(head.flat), "{last:?}");
                assert!(pane.visible().contains(&row), "{head:?} is out of sight {last:?}");
                if matches!(what, 7 | 8) {
                    assert!(pane.finder.chosen(selection).is_some(), "{last:?}");
                }
            });
        }
    }

    /// A file of 5,000 lines, of which two changed, all of them shown.
    fn long(cx: &mut TestAppContext) -> WindowHandle<Holder> {
        let (old, new) = (lines(0..5000, &[1000, 4000], "old"), lines(0..5000, &[1000, 4000], "new"));
        let (window, _) = open(compare(&old, &new), cx);
        after(window, cx, |pane, window, cx| {
            for region in 0..3 {
                pane.show_region(region, window, cx);
            }
        });
        window
    }

    fn marked(pane: &Pane, lane: ruler::Lane) -> Vec<f32> {
        pane.ruler.marks().iter().filter(|mark| mark.lane == lane).map(|mark| mark.top).collect()
    }

    #[gpui_kit::test]
    fn a_click_goes_there(cx: &mut TestAppContext) {
        let window = long(cx);
        let mark = after(window, cx, |pane, _, _| marked(pane, ruler::Lane::Added)[1]);
        let click = |y: f32, cx: &mut TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| {
                let at = point(px(395.), px(y));
                window.pointer_down(at, MouseButton::Left, cx);
                window.pointer_up(at, MouseButton::Left, cx);
            })
            .unwrap();
            after(window, cx, |pane, _, _| (pane.visible(), pane.selection()))
        };
        // One pixel stands for 17 lines, and yet the one that changed is in the middle.
        let (seen, caret) = click(mark + 1., cx);
        let row = 4000 + 1; // the first change has two rows
        assert!(seen.contains(&row) && seen.contains(&(row + 1)), "{seen:?}");
        assert!((seen.start + 6..seen.end - 6).contains(&row), "{seen:?}");
        assert_eq!(caret, None, "the caret stays where it is");
        // Where nothing is marked it is the scrollbar that is pressed.
        let (seen, _) = click(150., cx);
        assert!(seen.contains(&2500), "{seen:?}");
    }

    #[gpui_kit::test]
    fn scrolling_computes_nothing(cx: &mut TestAppContext) {
        let window = long(cx);
        after(window, cx, |pane, window, cx| look_for(pane, "let", window, cx));
        let count = after(window, cx, |pane, _, _| pane.ruler.count);
        for step in 0..50 {
            let at = after(window, cx, |pane, _, cx| {
                pane.scroll_by(if step < 40 { 97. } else { -50. }, cx);
                pane.scroll.at()
            });
            assert!(at.1 > 0.);
        }
        assert_eq!(after(window, cx, |pane, _, _| pane.ruler.count), count);
        // What does change it does.
        after(window, cx, |pane, _, cx| pane.go_to_line(4000, cx));
        assert_eq!(after(window, cx, |pane, _, _| pane.ruler.count), count + 1);
    }

    #[gpui_kit::test]
    fn the_strip_follows_what_is_shown_and_found(cx: &mut TestAppContext) {
        let window = long(cx);
        let changed = after(window, cx, |pane, _, _| marked(pane, ruler::Lane::Removed));
        // Rows 1,000 and 4,001 of 5,003, in 300 pixels.
        assert_eq!(changed, [59., 239.]);
        // The caret is at the start until it is put elsewhere.
        assert_eq!(after(window, cx, |pane, _, _| pane.ruler.one()), Some((false, 0..2)));
        after(window, cx, |pane, _, cx| pane.go_to_line(2501, cx));
        assert_eq!(after(window, cx, |pane, _, _| pane.ruler.one()), Some((false, 149..151)));

        after(window, cx, |pane, window, cx| {
            // Otherwise it looks for the word at the caret.
            pane.selection = None;
            look_for(pane, "new", window, cx);
        });
        let found = after(window, cx, |pane, _, _| marked(pane, ruler::Lane::Matches));
        assert_eq!(found.len(), 2);
        after(window, cx, |pane, window, cx| pane.next_match(true, window, cx));
        assert!(after(window, cx, |pane, _, _| pane.ruler.one()).is_some_and(|(is_match, _)| is_match));
        after(window, cx, |pane, window, cx| pane.close_bar(window, cx));
        assert!(after(window, cx, |pane, _, _| marked(pane, ruler::Lane::Matches)).is_empty());

        // With the lines between them hidden again, both are in the middle, and one.
        after(window, cx, |pane, window, cx| pane.fold_region(1, window, cx));
        let nearer = after(window, cx, |pane, _, _| marked(pane, ruler::Lane::Removed));
        assert_eq!(nearer, [149.]);

        // A whole file has no changes, only what is found, and where the caret is.
        after(window, cx, |pane, _, cx| {
            pane.show("b".into(), Arc::new(Sheet::file("a.ts", Text::new(lines(0..5000, &[7], "new")))), cx);
        });
        let marks = after(window, cx, |pane, _, _| pane.ruler.marks().to_vec());
        assert!(marks.is_empty(), "{marks:?}");
        assert_eq!(after(window, cx, |pane, _, _| pane.ruler.one()), Some((false, 0..2)));
    }

    /// Code with its colours, as a file or as something that changed.
    fn coloured(sheet: Sheet, cx: &mut TestAppContext) -> WindowHandle<Holder> {
        let of = |side| {
            let go_on = std::sync::atomic::AtomicBool::new(false);
            crate::code::colours::whole_with_brackets("a.ts", sheet.text(side), &go_on)
        };
        let (old, new) = (of(Side::Old), of(Side::New));
        let (window, _) = open(sheet, cx);
        after(window, cx, |pane, window, cx| {
            pane.add_colours(Side::Old, old, cx);
            pane.add_colours(Side::New, new, cx);
            window.focus(&pane.focus, cx);
        });
        window
    }

    fn put(pane: &mut Pane, flat: u32, byte: u32, cx: &mut Context<Pane>) {
        let place = Place { flat, byte };
        pane.go_to(place..place, pane.side(), cx);
    }

    const CODE: &str = "class A {\n  one(a) {\n    b(')');\n  }\n\n  two() {}\n}\nend\n";

    #[gpui_kit::test]
    fn the_matching_bracket_has_a_frame(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new(CODE)), cx);
        let framed = |pane: &Pane| {
            let of = |line| pane.around.in_line(Side::New, line).map(move |byte| (line, byte));
            (0..9).flat_map(of).collect::<Vec<_>>()
        };
        after(window, cx, |pane, _, cx| put(pane, 1, 9, cx));
        assert_eq!(after(window, cx, |pane, _, _| framed(pane)), [(1, 9), (3, 2)]);
        // Ctrl+Shift+\\ goes to the other one and back.
        for there in [(3, 2), (1, 9)] {
            cx.update_window(window.into(), |_, window, cx| window.press("ctrl-shift-\\", cx)).unwrap();
            let head = after(window, cx, |pane, _, _| pane.selection().unwrap().head);
            assert_eq!((head.flat, head.byte), there);
        }
        // Not while something is selected.
        after(window, cx, |pane, _, cx| pane.select_all(cx));
        assert_eq!(after(window, cx, |pane, _, _| framed(pane)), []);
    }

    #[gpui_kit::test]
    fn the_block_of_the_caret_is_brighter(cx: &mut TestAppContext) {
        let window = coloured(compare(CODE, &CODE.replace("b(", "c(")), cx);
        let bright = |pane: &Pane, side| {
            let of = |line| Some((line, pane.around.guide(side, line)?));
            (0..9).filter_map(of).collect::<Vec<_>>()
        };
        after(window, cx, |pane, _, cx| put(pane, 5, 0, cx));
        let seen = after(window, cx, |pane, _, _| (bright(pane, Side::New), bright(pane, Side::Old)));
        assert_eq!(seen, ([1, 2, 3, 4, 5].map(|line| (line, 0)).to_vec(), vec![]));
        // A removed line is one of the old file.
        after(window, cx, |pane, _, cx| put(pane, 2, 5, cx));
        let seen = after(window, cx, |pane, _, _| (bright(pane, Side::New), bright(pane, Side::Old)));
        assert_eq!(seen, (vec![], vec![(2, 1)]));

        let count = after(window, cx, |pane, _, _| pane.around.count);
        after(window, cx, |pane, _, cx| pane.scroll_by(1., cx));
        assert_eq!(after(window, cx, |pane, _, _| pane.around.count), count, "nothing for scrolling");
    }

    /// The lines that are seen, counted from 0, and how many there are.
    fn seen(pane: &Pane) -> Vec<u32> {
        let rows = &pane.shown.as_ref().unwrap().rows;
        (0..rows.len()).map(|row| rows.line_of(row)).collect()
    }

    fn press(window: WindowHandle<Holder>, keys: &str, cx: &mut TestAppContext) {
        for key in keys.split(' ') {
            cx.update_window(window.into(), |_, window, cx| window.press(key, cx)).unwrap();
            cx.run_until_parked();
        }
        after(window, cx, |_, _, _| ());
    }

    #[gpui_kit::test]
    fn a_block_is_folded_and_what_is_found_unfolds_it(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new(CODE)), cx);
        after(window, cx, |pane, _, cx| put(pane, 2, 5, cx));
        press(window, "ctrl-shift-[", cx);
        let state = |pane: &Pane| (seen(pane), pane.selection().unwrap().head);
        let (lines, head) = after(window, cx, |pane, _, _| state(pane));
        assert_eq!(lines, [0, 1, 3, 4, 5, 6, 7, 8]);
        assert_eq!(head, Place { flat: 1, byte: 10 }, "the caret is where it can be seen");
        // Again, and the one around it is folded.
        press(window, "ctrl-shift-[", cx);
        assert_eq!(
            after(window, cx, |pane, _, _| state(pane)),
            (vec![0, 6, 7, 8], Place { flat: 0, byte: 9 })
        );

        // The keys go over what is hidden, and the mouse shows it again.
        press(window, "right", cx);
        assert_eq!(after(window, cx, |pane, _, _| state(pane).1), Place { flat: 6, byte: 0 });
        press(window, "left", cx);
        assert_eq!(after(window, cx, |pane, _, _| state(pane).1), Place { flat: 0, byte: 9 });
        press(window, "down up ctrl-end ctrl-home", cx);
        assert_eq!(after(window, cx, |pane, _, _| seen(pane)), [0, 6, 7, 8]);

        // It says that something was found in it, and looking for it opens it.
        after(window, cx, |pane, window, cx| {
            pane.selection = None;
            look_for(pane, "b(", window, cx);
        });
        assert_eq!(after(window, cx, |pane, _, _| (pane.found_in(1..6, None), pane.finder.count())), (1, 1));
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.find_by_label("Show these lines: 5 hidden lines · 1 found");
        })
        .unwrap();
        after(window, cx, |pane, window, cx| pane.next_match(true, window, cx));
        assert_eq!(
            after(window, cx, |pane, _, _| state(pane)),
            ((0..9).collect(), Place { flat: 2, byte: 6 })
        );
    }

    #[gpui_kit::test]
    fn what_is_folded_is_copied_too(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new(CODE)), cx);
        after(window, cx, |pane, _, cx| put(pane, 1, 0, cx));
        press(window, "ctrl-k ctrl-l", cx);
        let copied = |pane: &Pane| pane.copied(false).unwrap();
        let block = "  one(a) {\r\n    b(')');\r\n";
        assert_eq!(after(window, cx, |pane, _, _| copied(pane)), block, "the line at the caret");
        after(window, cx, |pane, _, cx| pane.select_all(cx));
        assert_eq!(after(window, cx, |pane, _, _| copied(pane)), CODE.replace('\n', "\r\n"));
        // Selected up to the next line that is seen.
        after(window, cx, |pane, _, cx| put(pane, 1, 0, cx));
        press(window, "shift-down", cx);
        assert_eq!(after(window, cx, |pane, _, _| copied(pane)), block);
        assert_eq!(after(window, cx, |pane, _, _| seen(pane)).len(), 8);
    }

    #[gpui_kit::test]
    fn blocks_are_folded_with_the_keys_of_monaco(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new(CODE.repeat(2))), cx);
        let mut after_keys = |keys: &str| {
            press(window, keys, cx);
            after(window, cx, |pane, _, _| seen(pane))
        };
        let all: Vec<u32> = (0..17).collect();
        assert_eq!(after_keys("ctrl-k ctrl-0"), [0, 6, 7, 8, 14, 15, 16]);
        // What is within is folded too.
        assert_eq!(after_keys("ctrl-shift-]"), [0, 1, 3, 4, 5, 6, 7, 8, 14, 15, 16]);
        assert_eq!(after_keys("ctrl-k ctrl-j"), all);
        // Not the one with the caret in it, which is in the first line.
        assert_eq!(after_keys("ctrl-k ctrl-1"), [0, 1, 2, 3, 4, 5, 6, 7, 8, 14, 15, 16]);
        assert_eq!(after_keys("ctrl-k ctrl-j ctrl-k ctrl-2").len(), 15);
        assert_eq!(after_keys("ctrl-k ctrl-j ctrl-k ctrl-[ ctrl-shift-]").len(), 16);
        assert_eq!(after_keys("ctrl-k ctrl-]"), all);
        // Another key ends it, and does nothing else.
        assert_eq!(after_keys("ctrl-k ctrl-a l"), all);
        assert!(after(window, cx, |pane, _, _| pane.selection().is_none()));
    }

    #[gpui_kit::test]
    fn the_mouse_folds_beside_the_text(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new(CODE)), cx);
        let x = after(window, cx, |pane, _, _| pane.lanes().all()[0].text - 12.);
        let click = |cx: &mut TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| {
                let at = point(px(x), px(6. + 8.));
                window.pointer_move(at, None, cx);
                window.pointer_down(at, MouseButton::Left, cx);
                window.pointer_up(at, MouseButton::Left, cx);
            })
            .unwrap();
            after(window, cx, |pane, _, _| (seen(pane).len(), pane.is_beside, pane.selection()))
        };
        assert_eq!(click(cx), (4, true, None));
        assert_eq!(click(cx), (9, true, None));
    }

    #[gpui_kit::test]
    fn folding_in_a_long_file_is_quick_and_moves_nothing(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new(CODE.repeat(6250))), cx);
        after(window, cx, |pane, _, cx| pane.go_to_line(40_003, cx));
        let top = |pane: &Pane| {
            let rows = &pane.shown.as_ref().unwrap().rows;
            (rows.line_of(pane.visible().start), pane.offset(pane.visible().start))
        };
        let before = after(window, cx, |pane, _, _| top(pane));
        // All above it are folded, and yet the same line is at the top.
        after(window, cx, |pane, _, cx| pane.fold(Fold::Level(2), cx));
        let now = after(window, cx, |pane, _, _| top(pane));
        assert!(now.0.abs_diff(before.0) <= 1, "{before:?} {now:?}");
        let mut best = std::time::Duration::MAX;
        for _ in 0..6 {
            let start = std::time::Instant::now();
            cx.update_window(window.into(), |view, window, cx| {
                let pane = view.downcast::<Holder>().unwrap().read(cx).0.clone();
                pane.update(cx, |pane, cx| pane.fold(Fold::Toggle, cx));
                window.render_frame(cx);
            })
            .unwrap();
            best = best.min(start.elapsed());
        }
        println!("folded and drawn in {best:?}");
        assert!(best.as_millis() < 100, "{best:?} without optimization");
    }

    #[gpui_kit::test]
    fn up_to_five_lines_of_the_surrounding_blocks_stay(cx: &mut TestAppContext) {
        // Seven blocks in each other, and much in the innermost.
        let deep: String = (0..7).map(|n| format!("{}in{n} {{\n", "  ".repeat(n))).collect();
        let many: String = (0..60).map(|n| format!("{}a{n};\n", "  ".repeat(7))).collect();
        let ends: String = (0..7).rev().map(|n| format!("{}}}\n", "  ".repeat(n))).collect();
        let sheet = Sheet::file("a.ts", Text::new(format!("{deep}{many}{ends}{}", "end\n".repeat(30))));
        let window = coloured(sheet, cx);
        let mut stuck = |y: f64| {
            after(window, cx, |pane, _, _| {
                pane.scroll.set(0., y);
                pane.stuck()
            })
        };
        assert_eq!(stuck(0.), [], "everything is seen");
        assert_eq!(stuck(TOP), []);
        // 300 pixels have room for four.
        assert_eq!(stuck(400.), [(0, 0.), (1, 16.), (2, 32.), (3, 48.)]);
        // The last line of the outermost block is 72, which ends at 6 + 73 * 16.
        assert_eq!(stuck(6. + 73. * 16. - 10.), [(0, -6.)]);
        assert_eq!(stuck(6. + 73. * 16. + 1.), []);

        // The caret does not go behind them, and a press on one goes to its line.
        after(window, cx, |pane, window, cx| {
            put(pane, 40, 0, cx);
            window.focus(&pane.focus, cx);
        });
        press(window, "pageup", cx);
        let head = after(window, cx, |pane, _, _| {
            let rows = &pane.shown.as_ref().unwrap().rows;
            pane.offset(rows.row_of(pane.selection().unwrap().head.flat))
        });
        assert!(head >= 64., "{head}");
        cx.update_window(window.into(), |_, window, cx| {
            let at = window.find_by_label("Go to line 3: in2 {").bounds().center();
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        })
        .unwrap();
        assert_eq!(
            after(window, cx, |pane, _, _| pane.selection().unwrap().head),
            Place { flat: 2, byte: 4 }
        );
    }

    #[gpui_kit::test]
    fn a_column_is_selected_with_alt_and_copied(cx: &mut TestAppContext) {
        let text = "one two\n\tthree\nab\nlonger line\nx\n";
        let window = coloured(Sheet::file("a.ts", Text::new(text)), cx);
        let (left, advance) =
            after(window, cx, |pane, _, _| (pane.lanes().all()[0].text, pane.lanes().advance));
        let drag =
            |from: (f32, f32), to: (f32, f32), button, modifiers: Modifiers, cx: &mut TestAppContext| {
                let at = |(column, row): (f32, f32)| {
                    point(px(left + column * advance + 1.), px(6. + 16. * row + 8.))
                };
                cx.update_window(window.into(), |_, window, cx| {
                    window.change_modifiers(modifiers, cx);
                    window.pointer_move(at(from), None, cx);
                    window.pointer_down(at(from), button, cx);
                    window.render_frame(cx);
                    window.pointer_move(at(to), Some(button), cx);
                    window.pointer_up(at(to), button, cx);
                })
                .unwrap();
                after(window, cx, |pane, _, _| pane.copied(false))
            };
        let alt = Modifiers { alt: true, ..Default::default() };
        // Columns 3 to 6 of four lines. The third is too short for them.
        let dragged = drag((3., 0.), (6., 3.), MouseButton::Left, alt, cx);
        assert_eq!(dragged.as_deref(), Some(" tw\r\nth\r\nger"));
        let none = Modifiers::default();
        assert_eq!(drag((6., 3.), (3., 2.), MouseButton::Middle, none, cx).as_deref(), Some("ger"));
        // With Shift it goes on from the caret.
        after(window, cx, |pane, _, cx| put(pane, 0, 4, cx));
        let both = Modifiers { alt: true, shift: true, ..Default::default() };
        assert_eq!(drag((7., 1.), (7., 1.), MouseButton::Left, both, cx).as_deref(), Some("two\r\nthr"));
        // Without Alt it is an ordinary selection again.
        assert_eq!(drag((0., 3.), (1., 3.), MouseButton::Left, none, cx).as_deref(), Some("l"));

        // The same with the keys, as far as the longest line goes.
        after(window, cx, |pane, window, cx| {
            put(pane, 2, 1, cx);
            window.focus(&pane.focus, cx);
        });
        let keys = |keys: &str, cx: &mut TestAppContext| {
            press(window, keys, cx);
            after(window, cx, |pane, _, _| pane.copied(false))
        };
        assert_eq!(keys("ctrl-alt-shift-right ctrl-alt-shift-right", cx).as_deref(), Some("b"));
        assert_eq!(keys("ctrl-alt-shift-down ctrl-alt-shift-right", cx).as_deref(), Some("b\r\non"));
        assert_eq!(keys("ctrl-alt-shift-right ctrl-alt-shift-up", cx).as_deref(), Some("b"));
        assert_eq!(keys("right", cx).as_deref(), Some("longer line\r\n"), "a caret, and its line");
    }

    #[gpui_kit::test]
    fn what_ctrl_k_waits_for_does_not_come_too_late(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new(CODE)), cx);
        let head = |cx: &mut TestAppContext| after(window, cx, |pane, _, _| pane.selection().unwrap().head);
        let is_folded = |cx: &mut TestAppContext| after(window, cx, |pane, _, _| seen(pane)).len() < 9;
        let start = |cx: &mut TestAppContext| {
            after(window, cx, |pane, window, cx| {
                // Otherwise it does not hear that the focus goes.
                window.activate_window();
                put(pane, 0, 0, cx);
                window.focus(&pane.focus, cx);
            });
            press(window, "ctrl-k", cx);
        };
        // In time, it is for that.
        start(cx);
        cx.executor().advance_clock(CHORD / 2);
        press(window, "right", cx);
        assert_eq!(head(cx).byte, 0);
        press(window, "right", cx);
        assert_eq!(head(cx).byte, 1, "only the next one");
        // Escape ends it.
        start(cx);
        press(window, "escape right", cx);
        assert_eq!(head(cx).byte, 1);
        // After a while.
        start(cx);
        cx.executor().advance_clock(CHORD);
        cx.run_until_parked();
        press(window, "right", cx);
        assert_eq!(head(cx).byte, 1);
        // When the keyboard was elsewhere.
        start(cx);
        after(window, cx, |_, window, cx| window.blur(cx));
        after(window, cx, |pane, window, cx| window.focus(&pane.focus, cx));
        press(window, "right", cx);
        assert_eq!(head(cx).byte, 1);
        assert!(!is_folded(cx));
        press(window, "ctrl-k ctrl-0", cx);
        assert!(is_folded(cx));
    }

    #[gpui_kit::test]
    fn a_click_goes_to_the_nearer_side_of_a_letter(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new("abc\n\nx\n")), cx);
        let (left, advance) =
            after(window, cx, |pane, _, _| (pane.lanes().all()[0].text, pane.lanes().advance));
        let click = |row: f32, column: f32, cx: &mut TestAppContext| {
            let at = point(px(left + column * advance), px(6. + 16. * row + 8.));
            cx.update_window(window.into(), |_, window, cx| {
                window.pointer_down(at, MouseButton::Left, cx);
                window.pointer_up(at, MouseButton::Left, cx);
            })
            .unwrap();
            after(window, cx, |pane, _, _| pane.selection().unwrap().head.byte)
        };
        for (column, byte) in [(0.3, 0), (0.7, 1), (1.7, 2), (2.3, 2), (2.7, 3), (9., 3)] {
            assert_eq!(click(0., column, cx), byte, "at {column}");
        }
        assert_eq!((click(1., 0.3, cx), click(2., 0.3, cx), click(2., 0.7, cx)), (0, 0, 1));
        // Up and Down go to the nearer side as well.
        after(window, cx, |pane, _, cx| put(pane, 0, 3, cx));
        press(window, "down down up up", cx);
        assert_eq!(after(window, cx, |pane, _, _| pane.selection().unwrap().head.byte), 3);
    }

    #[gpui_kit::test]
    fn a_column_has_the_hidden_lines_too(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new(CODE)), cx);
        after(window, cx, |pane, _, cx| put(pane, 1, 2, cx));
        press(window, "ctrl-k ctrl-l ctrl-alt-shift-down ctrl-alt-shift-right", cx);
        assert_eq!(after(window, cx, |pane, _, _| seen(pane)).len(), 8);
        assert_eq!(after(window, cx, |pane, _, _| pane.copied(false)).as_deref(), Some("o\r\n \r\n}"));
    }

    #[gpui_kit::test]
    fn a_bar_names_the_function_that_starts_in_it(cx: &mut TestAppContext) {
        let before = "class Tree {\n  one() {\n    a;\n  }\n  two(b) {\n    if (b) {\n";
        let many: String = (0..30).map(|n| format!("      a{n};\n")).collect();
        // Two changes with much between them, all in the same function.
        let with = |one: &str, two: &str| {
            format!("{before}{many}      {one};\n{many}      {two};\n    }}\n  }}\n}}\n")
        };
        let (old, new) = (with("c", "e"), with("d", "f"));
        let window = coloured(compare(&old, &new), cx);
        let bounds = cx
            .update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let bars = window.find_all_by_label("Show these lines: 24 hidden lines");
                assert_eq!(bars.len(), 1, "the lines between the changes");
                assert_eq!(window.find_all_by_label("Go to Tree").len(), 1, "only where it begins");
                assert!(window.try_find_by_label("Go to one").is_none(), "it ended before");
                window.find_by_label("Go to two").bounds()
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.pointer_down(bounds.center(), MouseButton::Left, cx);
            window.pointer_up(bounds.center(), MouseButton::Left, cx);
        })
        .unwrap();
        after(window, cx, |pane, _, _| {
            let rows = &pane.shown.as_ref().unwrap().rows;
            let head = pane.selection().unwrap().head;
            assert_eq!((rows.sheet.flat(head.flat).new, head.byte), (4, 2));
            assert!(!rows.is_hidden(head.flat));
        });
    }

    #[gpui_kit::test]
    fn a_look_alike_letter_says_which_it_is(cx: &mut TestAppContext) {
        let text = "let p\u{430}ge = 1;\nlet a\u{200b}b;\n";
        let window = coloured(Sheet::file("a.ts", Text::new(text)), cx);
        let (left, advance) =
            after(window, cx, |pane, _, _| (pane.lanes().all()[0].text, pane.lanes().advance));
        let mut hover = |column: f32, row: f32| {
            cx.update_window(window.into(), |_, window, cx| {
                window.pointer_move(point(px(left + 1.), px(200.)), None, cx);
                window.pointer_move(point(px(left + column * advance), px(6. + 16. * row + 8.)), None, cx);
            })
            .unwrap();
            cx.executor().advance_clock(std::time::Duration::from_millis(600));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let all = window.elements();
                let name = |id: &gpui::ElementId| match id {
                    gpui::ElementId::NamedChild(of, name) if **of == "tooltip".into() => {
                        Some(name.to_string())
                    }
                    _ => None,
                };
                all.iter().find_map(|element| element.path().last().and_then(name)).unwrap_or_default()
            })
            .unwrap()
        };
        assert_eq!(
            hover(5.5, 0.),
            "The character U+0430 \"а\" could be confused with the ASCII character U+0061 \"a\", which is more \
             common in source code."
        );
        assert_eq!(hover(4.5, 0.), "", "this one is what it looks like");
        assert_eq!(hover(7., 1.), "The character U+200B is invisible.");

        gpui::VisualTestContext::from_window(window.into(), cx).simulate_accessibility_activation();
        let tree = cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.debug_a11y_tree_json()
        });
        assert!(tree.unwrap().unwrap().contains("could be confused with"), "read aloud with the line");
    }

    #[gpui_kit::test]
    fn what_is_selected_stays_so_when_it_is_folded(cx: &mut TestAppContext) {
        let window = coloured(Sheet::file("a.ts", Text::new(CODE)), cx);
        let place = |flat, byte| Place { flat, byte };
        // Both ways, by the arrow, the keys and the menu, which does as `fold`.
        let copied = |cx: &mut TestAppContext| after(window, cx, |pane, _, _| pane.copied(false));
        for (anchor, head) in
            [(place(0, 6), place(2, 6)), (place(2, 6), place(1, 2)), (place(2, 4), place(3, 3))]
        {
            let selection = Selection { anchor, head, side: None };
            after(window, cx, |pane, window, cx| {
                pane.selection = Some(selection);
                window.focus(&pane.focus, cx);
            });
            let before = copied(cx);
            for way in 0..3 {
                after(window, cx, |pane, _, cx| match way {
                    0 => pane.toggle_fold(0, false, cx),
                    1 => pane.fold(Fold::CloseAll, cx),
                    _ => pane.fold(Fold::Level(1), cx),
                });
                if way == 2 {
                    press(window, "ctrl-shift-[ ctrl-shift-[", cx);
                }
                assert_eq!(after(window, cx, |pane, _, _| pane.selection()), Some(selection), "{way}");
                assert_eq!(after(window, cx, |pane, _, _| seen(pane)).len(), 4, "{way}");
                assert_eq!(copied(cx), before);
                // The key opens what hides it.
                press(window, "ctrl-shift-]", cx);
                assert!(after(window, cx, |pane, _, _| seen(pane)).len() > 4, "{way}");
                after(window, cx, |pane, _, cx| pane.fold(Fold::OpenAll, cx));
                assert_eq!(
                    (after(window, cx, |pane, _, _| pane.selection()), copied(cx)),
                    (Some(selection), before.clone())
                );
            }
        }
        // A column too.
        after(window, cx, |pane, _, cx| put(pane, 1, 2, cx));
        press(window, "ctrl-alt-shift-down ctrl-alt-shift-right", cx);
        let before = copied(cx);
        assert!(before.is_some());
        press(window, "ctrl-k ctrl-0", cx);
        assert_eq!(copied(cx), before);
    }

    #[gpui_kit::test]
    fn a_column_of_a_very_long_line_is_quick(cx: &mut TestAppContext) {
        let line = "\u{e9}1234567 ".repeat(100_000);
        let window = coloured(compare("a\n", &format!("{line}\nend\n")), cx);
        let (time, parts, asked) = after(window, cx, |pane, _, cx| {
            let sheet = pane.sheet().unwrap().clone();
            let flat = (0..sheet.len()).find(|&flat| sheet.flat(flat).new == 0).unwrap();
            put(pane, flat, 0, cx);
            let rows = &pane.shown.as_ref().unwrap().rows;
            let pieces = crate::code::surface::pieces_at(rows, flat, pane.side()).unwrap().2;
            let last = pieces.range(&line, pieces.len() - 1).start as u32;
            let (from, to) = (Place { flat, byte: 0 }, Place { flat, byte: last + 3 });
            let side = pane.side();
            let (from, to) = (pane.corner_of(from, side).unwrap(), pane.corner_of(to, side).unwrap());
            pane.set_columns(from, to, side, cx);
            let start = std::time::Instant::now();
            assert!(pane.can_copy());
            let asked = start.elapsed();
            let copied = pane.copied(false).unwrap();
            (start.elapsed(), (copied.split("\r\n").count() as u32, pieces.len()), asked)
        });
        assert_eq!(parts.0, parts.1, "one part of each row");
        assert!(parts.0 > 1000);
        println!("1 MB: asked in {asked:?}, copied in {time:?}");
        // It took 6 seconds even with optimization.
        assert!(time.as_secs() < 3 && asked.as_millis() < 500, "{asked:?}, {time:?}");
    }
}
