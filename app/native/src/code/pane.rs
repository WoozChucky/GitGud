//! Lines of code that scroll: what is seen of them, what is selected, and what
//! the mouse and the keyboard do. `surface` draws it.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    div, point, prelude::*, px, size, Bounds, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, Modifiers, MouseDownEvent, Pixels, Point, Role, ScrollDelta, ScrollEvent, SharedString,
    Size, Subscription, Window,
};
use gpui_base::{Scrollbar, ScrollbarHandle, TestSupportExt as _};
use gud_diff::{Edge, Layout, Side};

use super::colours::Colours;
use super::sheet::{Arranged, Content, Kind, Place, Sheet, HUNK_GAP, NONE, ROW};
use super::surface::{self, Lanes, Surface};
use super::{finder, motion};
use crate::ui::SCROLLBAR;

/// Room above the first line, as in the web interface.
pub const TOP: f64 = 6.;
/// Below this width the two sides are too narrow to stand next to each other.
const SPLIT: f32 = 600.;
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

    fn set(&self, x: f64, y: f64) {
        let ((width, height), view) = (self.0.content.get(), self.0.view.get().size);
        let most = |content: f64, view: Pixels| (content - f64::from(view)).max(0.);
        self.0.at.set((x.clamp(0., most(width, view.width)), y.clamp(0., most(height, view.height))));
    }

    pub fn view(&self) -> Bounds<Pixels> {
        self.0.view.get()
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
enum Unit {
    Character,
    Word,
    Line,
}

enum Drag {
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
enum Aim {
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
    selection: Option<Selection>,
    /// Where Up and Down want to be, in pixels from the start of the text.
    goal: Option<f32>,
    drag: Option<Drag>,
    aim: Option<Aim>,
    lanes: Lanes,
    /// How far it was scrolled when it was last drawn.
    before: f64,
    last_top: f64,
    focused_row: Option<usize>,
    pub finder: finder::Search,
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
        let blur = cx.on_blur(&focus, window, |_, _, cx| cx.notify());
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
            goal: None,
            drag: None,
            aim: None,
            lanes: Lanes::default(),
            before: 0.,
            last_top: 0.,
            focused_row: None,
            finder: finder::Search::default(),
            _blur: blur,
        }
    }

    // ---- what is shown ----

    /// Shows something else, from its beginning.
    pub fn show(
        &mut self,
        label: SharedString,
        sheet: Arc<Sheet>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.label = label;
        self.staging.clear();
        self.pressed_hunk = None;
        self.finder.end();
        self.set_sheet(sheet, cx);
        (self.selection, self.goal, self.drag, self.aim) = (None, None, None, None);
        self.before = 0.;
        self.scroll.0.at.set((0., 0.));
        self.search_again(window, cx);
    }

    /// Shows a newer version of the same, at the same place.
    pub fn replace(&mut self, sheet: Arc<Sheet>, window: &mut Window, cx: &mut Context<Self>) {
        // What was selected may be something else now.
        (self.selection, self.drag) = (None, None);
        self.finder.end();
        self.follow_staging(&sheet);
        self.set_sheet(sheet, cx);
        self.search_again(window, cx);
    }

    fn set_sheet(&mut self, sheet: Arc<Sheet>, cx: &mut Context<Self>) {
        let layout = if self.wants_split { Layout::SideBySide } else { Layout::Inline };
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
        self.staging.retain(|one| !one.is_done);
        cx.notify();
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

    pub fn lanes(&self) -> &Lanes {
        &self.lanes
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

    fn top(&self) -> f64 {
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
            // What is selected belongs to one of two texts now, or to both.
            if let Some(selection) = &mut self.selection {
                let is_old = rows.sheet.flat(selection.head.flat).new == NONE;
                selection.side = is_split.then_some(if is_old { Side::Old } else { Side::New });
            }
            if y > 0. {
                y = flat.map_or(0., |flat| rows.top(rows.row_of(flat))) + into + top;
            }
        } else if rows.set_room(room, window.scale_factor()) && y > top {
            y = rows.top(first) + into + top;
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
                if above < y || below > y + height {
                    y = if middle {
                        above - (height - f64::from(spot.height)) / 2.
                    } else if above < y {
                        above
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
        self.keep_dragging(window, cx);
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
        let before = self.shown.as_ref().map_or(0., |shown| shown.rows.height());
        self.reveal(cx, |rows| match above {
            true => rows.reveal.set_above(region, lines),
            false => rows.reveal.set_below(region, lines),
        });
        if above {
            return;
        }
        let grown = self.shown.as_ref().map_or(0., |shown| shown.rows.height()) - before;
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
        // With its end, which is where the next line begins.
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
            Some(Drag::Edge { region, above, from, shown, moved }) => {
                let way = if *above { at.y - *from } else { *from - at.y };
                *moved |= way.abs() > px(2.);
                if !*moved {
                    return;
                }
                let lines = (f32::from(way) / ROW).round() as i64 + i64::from(*shown);
                let (region, above) = (*region, *above);
                self.set_edge(region, above, lines.clamp(0, i64::from(u32::MAX)) as u32, cx);
                if !above {
                    // The lines moved up under it.
                    if let Some(Drag::Edge { from, shown, .. }) = &mut self.drag {
                        (*from, *shown) = (at.y, lines.max(0) as u32);
                    }
                }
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
        let Some(Drag::Select { at, .. }) = self.drag else { return };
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
        window.on_next_frame({
            let this = cx.entity().downgrade();
            move |_, cx| drop(this.update(cx, |_, cx| cx.notify()))
        });
    }

    // ---- selecting and copying ----

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet() else { return };
        let side = self
            .selection
            .and_then(|selection| selection.side)
            .or(self.lanes.is_split().then_some(Side::New));
        self.selection = Some(Selection { anchor: sheet.first(side), head: sheet.last(side), side });
        cx.notify();
    }

    /// What Ctrl+C puts on the clipboard: what is selected, or else the line.
    pub fn copied(&self, removed: bool) -> Option<String> {
        let (sheet, selection) = (self.sheet()?, self.selection?);
        if !selection.is_empty() {
            return Some(sheet.copied(selection.range(), selection.side, removed));
        }
        let line = sheet.at(selection.head.flat, selection.side);
        self.has_caret().then(|| format!("{line}\r\n"))
    }

    /// Whether Ctrl+C would copy anything.
    pub fn can_copy(&self) -> bool {
        let (Some(sheet), Some(selection)) = (self.sheet(), self.selection) else { return false };
        match selection.is_empty() {
            true => self.has_caret(),
            false => sheet.has_text(selection.range(), selection.side),
        }
    }

    pub fn copy(&self, removed: bool, cx: &mut Context<Self>) {
        if let Some(text) = self.copied(removed).filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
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
        if let Some((side, line)) = shown.rows.sheet.line(place.flat, side) {
            shown.rows.reveal.show_line(side, line, Edge::Nearer);
            shown.rows.arrange();
        }
    }

    /// Goes to a line by its number, which counts from 1.
    pub fn go_to_line(&mut self, number: u32, cx: &mut Context<Self>) {
        let side = self.selection.and_then(|selection| selection.side);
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
        let side = self.selection.and_then(|selection| selection.side);
        let start = |change: &gud_diff::Change| {
            let new = (Side::New, change.new.start, !change.new.is_empty());
            let old = (Side::Old, change.old.start, !change.old.is_empty() && !sheet.diff.is_new);
            let wanted = match side {
                Some(Side::New) => [new, new],
                Some(Side::Old) => [old, old],
                None => [old, new],
            };
            wanted.into_iter().find(|wanted| wanted.2).and_then(|(side, line, _)| sheet.flat_of(side, line))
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
        match (key, control, alt) {
            ("f", true, false) if !shift => self.open_finder(window, cx),
            ("g", true, false) if self.has_caret() => self.open_go_to(window, cx),
            ("f3", _, false) => self.next_match(!shift, window, cx),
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
            ("up", true, false) => self.scroll_by(-1., cx),
            ("down", true, false) => self.scroll_by(1., cx),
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
        let side = self.lanes.is_split().then_some(Side::New);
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
            _ => motion::moved(&shown.rows.sheet, old.head, old.side, step),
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
        self.lanes.is_split().then(|| chosen.unwrap_or(Side::New))
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let finder = self.render_finder(window, cx);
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
            .children(finder)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, Modifiers, MouseButton, TestAppContext, WindowHandle};
    use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
    use gud_diff::Text;

    use super::*;

    struct Holder(Entity<Pane>);

    impl Render for Holder {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    fn open(sheet: Sheet, cx: &mut TestAppContext) -> (WindowHandle<Holder>, Entity<Pane>) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::texts::init(Some("en"), cx);
        });
        let window = cx.open_window(size(px(400.), px(300.)), |window, cx| {
            let pane = cx.new(|cx| Pane::new(window, cx));
            pane.update(cx, |pane, cx| pane.show("a".into(), Arc::new(sheet), window, cx));
            Holder(pane)
        });
        let pane = window.read_with(cx, |holder, _| holder.0.clone()).unwrap();
        (window, pane)
    }

    /// Only here, because the whole view would open the browser.
    #[gpui_kit::test]
    fn ctrl_and_a_click_open_a_web_address(cx: &mut TestAppContext) {
        let url = "https://example.com/a";
        let (window, pane) = open(Sheet::file(Text::new(format!("see {url}, or not"))), cx);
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
        cx.update_window(window.into(), |_, window, cx| {
            pane.update(cx, |pane, cx| {
                let first = pane.start_staging(0, cx);
                pane.start_staging(2, cx);
                pane.end_staging(first);
                pane.replace(Arc::new(sheet(&[2, 3])), window, cx);
                // The first is gone, and the other one moved.
                assert_eq!([0, 1].map(|n| pane.is_staging(n)), [false, true]);
                pane.settle_staging(cx);
                assert!(pane.is_staging(1), "it is not done yet");
            });
        })
        .unwrap();
    }
}
