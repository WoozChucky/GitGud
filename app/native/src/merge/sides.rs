//! Ours on the left, theirs on the right, and a tick at every line there is to
//! take. What Git could join by itself is the same on both, so the lines stand
//! beside each other without comparing anything.
//!
//! Only the rows in view are drawn, and of a very long line only the part in
//! view. All of it is one stop for Tab: the keys go from one conflicting line
//! to the next.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    div, prelude::*, px, AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, FontStyle,
    FontWeight, HighlightStyle, Hsla, KeyDownEvent, Pixels, Point, Role, ScrollStrategy, SharedString, Size,
    StyledText, Subscription, Task, Toggled, UniformListScrollHandle, Window,
};
use gpui_base::{Scrollbar, ScrollbarHandle, TestSupportExt as _};
use gud_diff::Text;
use gud_merge::{Merge, Side, State};
use gud_ui_core::t;

use super::colours::{legible, Whose};
use super::solving::Solving;
use crate::code::colours::{self, Colours, Painter, Token};
use crate::code::line::{byte_at, columns, Drawn};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{is_by_keyboard, mono, Icon, IconName, SCROLLBAR};

const ROW: Pixels = px(18.);
/// The column with the ticks.
const TICKS: f32 = 26.;
/// The bar at the edge of a conflict.
pub(super) const BAR: Pixels = px(3.);
/// So many columns of a line are drawn at most, which is more than a screen has.
const WINDOW: u32 = 600;
/// Only so much of a line that is not plain is looked at to find its window.
const FARTHEST: usize = 1_000_000;
/// So long is coloured before some of it is shown.
const PART: Duration = Duration::from_millis(40);

/// One of something for each side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Both<T> {
    pub ours: T,
    pub theirs: T,
}

impl<T> Both<T> {
    pub fn of(&self, side: Side) -> &T {
        match side {
            Side::Ours => &self.ours,
            Side::Theirs => &self.theirs,
        }
    }

    fn of_mut(&mut self, side: Side) -> &mut T {
        match side {
            Side::Ours => &mut self.ours,
            Side::Theirs => &mut self.theirs,
        }
    }

    fn new(mut each: impl FnMut(Side) -> T) -> Self {
        Self { ours: each(Side::Ours), theirs: each(Side::Theirs) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// Between two conflicts: the number of the line in each side, from 0.
    Same(Both<u32>),
    /// Above the lines of a conflict, with the tick for all of them.
    Head(u32),
    /// The line with this number in the conflict, where a side has so many.
    Lines { conflict: u32, line: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    head: usize,
    /// Its lines in each side, from 0.
    lines: Both<Range<u32>>,
}

/// All rows and the texts of both sides. None of it changes any more.
pub struct Sheet {
    rows: Vec<Row>,
    places: Vec<Place>,
    texts: Both<Text>,
    /// Of the longest line, in columns.
    widest: u32,
    tab: u32,
}

impl Sheet {
    pub fn new(merge: &Merge) -> Self {
        let sides = Both::new(|side| merge.side(side));
        let mut rows = Vec::new();
        let mut places: Vec<Place> = Vec::new();
        let mut next = Both::<usize>::default();
        let mut conflicts = merge.conflicts().iter();
        loop {
            let of = Both::new(|side| sides.of(side).get(*next.of(side)));
            let is_over = of.ours.is_none() && of.theirs.is_none();
            let is_conflict = [of.ours, of.theirs].iter().flatten().any(|row| row.conflict.is_some());
            // One that is empty on both sides has no line to be found by.
            if is_conflict || is_over {
                let Some(conflict) = conflicts.next() else { break };
                let lines = Both::new(|side| {
                    let start = *next.of(side);
                    *next.of_mut(side) += conflict.side(side).len();
                    start as u32..*next.of(side) as u32
                });
                let most = lines.ours.len().max(lines.theirs.len()) as u32;
                let conflict = places.len() as u32;
                places.push(Place { head: rows.len(), lines });
                rows.push(Row::Head(conflict));
                rows.extend((0..most).map(|line| Row::Lines { conflict, line }));
            } else {
                rows.push(Row::Same(Both::new(|side| *next.of(side) as u32)));
                next.ours += 1;
                next.theirs += 1;
            }
        }
        let tab = 4;
        let texts = Both::new(|side| {
            // A mark in front of it is no part of the first line. The one here is
            // left out, so that one of the file is seen.
            let mut all = String::from('\u{feff}');
            for (n, row) in sides.of(side).iter().enumerate() {
                if n > 0 {
                    all.push('\n');
                }
                // To GitGud's lists it would end a line, and to Git it does not.
                match row.text.contains('\r') {
                    true => all.push_str(&row.text.replace('\r', "\u{240d}")),
                    false => all.push_str(row.text),
                }
            }
            Text::new(all)
        });
        let width = |text: &Text| (0..text.len()).map(|line| columns(text.line(line), tab)).max();
        let widest = width(&texts.ours).max(width(&texts.theirs)).unwrap_or(0);
        Self { rows, places, texts, widest, tab }
    }

    /// How many lines a side has in a conflict.
    fn count(&self, conflict: u32, side: Side) -> u32 {
        self.places.get(conflict as usize).map_or(0, |place| place.lines.of(side).len() as u32)
    }

    /// The line of a side in this row, from 0.
    fn line(&self, row: usize, side: Side) -> Option<u32> {
        match *self.rows.get(row)? {
            Row::Same(lines) => Some(*lines.of(side)),
            Row::Head(_) => None,
            Row::Lines { conflict, line } => {
                let lines = self.places.get(conflict as usize)?.lines.of(side);
                (line < lines.len() as u32).then(|| lines.start + line)
            }
        }
    }

    /// Whether there is something to tick.
    fn has_tick(&self, row: usize, side: Side) -> bool {
        match self.rows.get(row) {
            Some(Row::Head(_)) => true,
            Some(Row::Lines { .. }) => self.line(row, side).is_some(),
            _ => false,
        }
    }

    /// The next row up or down with a tick on this side.
    fn beside(&self, from: usize, side: Side, down: bool) -> Option<usize> {
        let is_there = |row: &usize| self.has_tick(*row, side);
        match down {
            true => (from + 1..self.rows.len()).find(is_there),
            false => (0..from).rev().find(is_there),
        }
    }

    fn conflict(&self, row: usize) -> Option<usize> {
        match self.rows.get(row)? {
            Row::Same(_) => None,
            Row::Head(conflict) | Row::Lines { conflict, .. } => Some(*conflict as usize),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tick {
    On,
    Some,
    Off,
}

/// How a tick looks: that of one line, or with `None` that of the block.
fn tick_of(merge: &Merge, conflict: usize, side: Side, line: Option<u32>) -> Tick {
    let Some(conflict) = merge.conflicts().get(conflict) else { return Tick::Off };
    let count = conflict.side(side).len();
    match (&conflict.state, line) {
        (State::Taken { lines }, Some(line)) if lines.contains(&(side, line)) => Tick::On,
        (State::Taken { lines }, None) => match lines.iter().filter(|(of, _)| *of == side).count() {
            0 => Tick::Off,
            taken if taken == count => Tick::On,
            _ => Tick::Some,
        },
        // To take a side without lines means to take nothing.
        (State::Neither, None) if count == 0 => Tick::On,
        _ => Tick::Off,
    }
}

/// How far both texts are moved sideways. Shared with the scrollbar.
#[derive(Clone, Default)]
struct Slide(Rc<Slid>);

#[derive(Default)]
struct Slid {
    at: Cell<f32>,
    /// Of the text, and of the place for it.
    width: Cell<f32>,
    view: Cell<Bounds<Pixels>>,
}

impl Slide {
    fn set(&self, at: f32) {
        let most = (self.0.width.get() - f32::from(self.0.view.get().size.width)).max(0.);
        self.0.at.set(at.clamp(0., most));
    }

    fn is_needed(&self) -> bool {
        self.0.width.get() > f32::from(self.0.view.get().size.width)
    }
}

impl ScrollbarHandle for Slide {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.view.get()
    }

    fn offset(&self) -> Point<Pixels> {
        gpui::point(px(-self.0.at.get()), px(0.))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.set(-f32::from(offset.x));
    }

    fn content_size(&self) -> Size<Pixels> {
        gpui::size(px(self.0.width.get()), self.0.view.get().size.height)
    }
}

pub struct Sides {
    solving: Entity<Solving>,
    sheet: Arc<Sheet>,
    names: Both<SharedString>,
    colours: Both<Colours>,
    focus: FocusHandle,
    /// The row and the side that the keyboard is on.
    hand: (usize, Side),
    /// The conflict that was brought into view last.
    shown: Option<usize>,
    scroll: UniformListScrollHandle,
    slide: Slide,
    _painting: Task<()>,
    _changes: Subscription,
}

impl Focusable for Sides {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Sides {
    pub fn new(
        solving: &Entity<Solving>,
        sheet: Arc<Sheet>,
        path: &str,
        names: Both<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let hand = (sheet.places.first().map_or(0, |place| place.head), Side::Ours);
        let changes = cx.observe(solving, |this: &mut Self, _, cx| {
            this.follow(cx);
            cx.notify();
        });
        let painting = Self::paint(&sheet, path, cx);
        let mut this = Self {
            solving: solving.clone(),
            sheet,
            names,
            colours: Default::default(),
            focus: cx.focus_handle(),
            hand,
            shown: None,
            scroll: UniformListScrollHandle::new(),
            slide: Slide::default(),
            _painting: painting,
            _changes: changes,
        };
        this.follow(cx);
        this
    }

    fn paint(sheet: &Arc<Sheet>, path: &str, cx: &mut Context<Self>) -> Task<()> {
        let of = |side| {
            let text = sheet.texts.of(side);
            let bytes = (0..text.len()).map(|line| text.line(line).len()).sum();
            (side, colours::language(path, text, bytes))
        };
        let languages = [of(Side::Ours), of(Side::Theirs)];
        let sheet = sheet.clone();
        cx.spawn(async move |this, cx| {
            for (side, language) in languages {
                let Some(language) = language else { return };
                let mut painter = Painter::new(language, false);
                loop {
                    let sheet = sheet.clone();
                    let part = cx.background_spawn(async move {
                        let start = Instant::now();
                        let more = || start.elapsed() < PART;
                        let part = painter.next(sheet.texts.of(side), &AtomicBool::new(false), more);
                        (painter, part)
                    });
                    let (back, part) = part.await;
                    painter = back;
                    let Some(part) = part else { break };
                    let shown = this.update(cx, |this, cx| {
                        this.colours.of_mut(side).append(part);
                        cx.notify();
                    });
                    if shown.is_err() {
                        return;
                    }
                }
            }
        })
    }

    /// Brings the conflict into view that is looked at now.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let current = self.solving.read(cx).current();
        if current == self.shown {
            return;
        }
        self.shown = current;
        let Some(place) = current.and_then(|current| self.sheet.places.get(current)) else { return };
        if self.sheet.conflict(self.hand.0) != current {
            self.hand.0 = place.head;
        }
        // Also when its head can be seen already: its lines are below that.
        self.scroll.scroll_to_item_strict_with_offset(place.head, ScrollStrategy::Top, 2);
    }

    fn move_to(&mut self, row: usize, side: Side, cx: &mut Context<Self>) {
        self.hand = (row, side);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        if let Some(conflict) = self.sheet.conflict(row) {
            self.shown = Some(conflict);
            self.solving.update(cx, |solving, cx| solving.look_at(conflict, cx));
        }
        cx.notify();
    }

    /// Takes the line in this row, or takes it back.
    fn toggle(&mut self, row: usize, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        self.hand = (row, side);
        let (conflict, line) = match self.sheet.rows.get(row) {
            Some(&Row::Head(conflict)) => (conflict, None),
            Some(&Row::Lines { conflict, line }) if self.sheet.has_tick(row, side) => (conflict, Some(line)),
            _ => return,
        };
        let count = self.sheet.count(conflict, side);
        let conflict = conflict as usize;
        self.shown = Some(conflict);
        self.solving.update(cx, |solving, cx| {
            let on = tick_of(solving.merge(), conflict, side, line) != Tick::On;
            solving.pick(conflict, window, cx, |merge| {
                if count == 0 && !on {
                    merge.reopen(conflict);
                } else {
                    let lines = line.map_or(0..count, |line| line..line + 1);
                    merge.tick(conflict, side, lines, on);
                }
            });
        });
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if keys.modifiers.modified() {
            return;
        }
        let (row, side) = self.hand;
        let page = (f32::from(self.view_height()) / f32::from(ROW)) as usize;
        let last = self.sheet.rows.len();
        let to = |row: Option<usize>| row.map(|row| (row, side));
        let next = match keys.key.as_str() {
            "down" => to(self.sheet.beside(row, side, true)),
            "up" => to(self.sheet.beside(row, side, false)),
            "home" => to((0..last).find(|&row| self.sheet.has_tick(row, side))),
            "end" => to(self.sheet.beside(last, side, false)),
            "pagedown" => to(self.sheet.beside((row + page).min(last), side, false).filter(|&to| to > row))
                .or(to(self.sheet.beside(row, side, true))),
            "pageup" => {
                to(self.sheet.beside(row.saturating_sub(page + 1), side, true).filter(|&to| to < row))
                    .or(to(self.sheet.beside(row, side, false)))
            }
            "left" | "right" => {
                let side = if keys.key == "left" { Side::Ours } else { Side::Theirs };
                // Where the other side has no such line, its last one or the head.
                let row = (0..=row).rev().find(|&row| self.sheet.has_tick(row, side));
                row.map(|row| (row, side))
            }
            "space" => {
                if !event.is_held {
                    self.toggle(row, side, window, cx);
                }
                None
            }
            _ => return,
        };
        cx.stop_propagation();
        window.prevent_default();
        if let Some((row, side)) = next {
            self.move_to(row, side, cx);
        }
    }

    fn view_height(&self) -> Pixels {
        self.scroll.0.borrow().base_handle.bounds().size.height
    }

    // ---- drawing ----

    fn rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let advance = {
            let system = window.text_system();
            let font = system.resolve_font(&gpui::font("Consolas"));
            system.advance(font, px(12.), '0').map_or(6.6, |advance| f32::from(advance.width))
        };
        let most = self.sheet.texts.ours.len().max(self.sheet.texts.theirs.len());
        let number = (most.ilog10() + 1).max(3) as f32 * advance + 8.;
        let bar = if self.view_height() < ROW * self.sheet.rows.len() as f32 { SCROLLBAR } else { px(0.) };
        let has_focus = self.focus.is_focused(window) && is_by_keyboard(cx);
        // What the text has of the width of its half.
        let whole = f32::from(self.scroll.0.borrow().base_handle.bounds().size.width) - f32::from(bar);
        let room = (whole / 2. - TICKS - number - 8.).max(0.);
        self.slide.0.width.set(self.sheet.widest as f32 * advance + 2. * advance);
        let view = self.slide.0.view.get();
        self.slide.0.view.set(Bounds { size: gpui::size(px(room), view.size.height), ..view });
        self.slide.set(self.slide.0.at.get());
        let draw = Draw { advance, number, has_focus };
        range
            .map(|row| {
                let cell = |side| self.cell(row, side, &draw, cx);
                let (ours, theirs) = (cell(Side::Ours), cell(Side::Theirs));
                div()
                    .w_full()
                    .h(ROW)
                    .pr(bar)
                    .flex()
                    .child(ours)
                    .child(div().flex_none().w(px(1.)).h_full().bg(tokens(cx).border))
                    .child(theirs)
                    .into_any_element()
            })
            .collect()
    }

    fn cell(&self, row: usize, side: Side, draw: &Draw, cx: &Context<Self>) -> AnyElement {
        let tokens = tokens(cx);
        let half = div().relative().flex_1().min_w_0().h_full().flex().items_center().overflow_hidden();
        let name = self.names.of(side);
        let line = self.sheet.line(row, side);
        let text = line.map(|line| self.text(line, side, draw));
        let conflict = self.sheet.conflict(row);
        // On a wash the faint one could not be read.
        let number_colour = if conflict.is_some() { tokens.fg_dim } else { tokens.fg_faint };
        let number = line.map(|line| {
            div()
                .flex_none()
                .w(px(draw.number))
                .pr(px(8.))
                .text_right()
                .text_color(number_colour)
                .child((line + 1).to_string())
        });
        let Some(conflict) = conflict else {
            return half
                .child(div().flex_none().w(px(TICKS)).h_full())
                .children(number)
                .children(text)
                .into_any_element();
        };
        let solving = self.solving.read(cx);
        let is_current = solving.current() == Some(conflict);
        let is_open = solving.merge().conflicts().get(conflict).is_some_and(|of| of.state == State::Open);
        let line_in = match self.sheet.rows.get(row) {
            Some(Row::Lines { line, .. }) => Some(*line),
            _ => None,
        };
        if line_in.is_some() && line.is_none() {
            // The other side is longer.
            return half.bg(tokens.wash_white).into_any_element();
        }
        let tick = tick_of(solving.merge(), conflict, side, line_in);
        let texts = texts(cx);
        let count = self.sheet.count(conflict as u32, side);
        let (label, head) = match line {
            Some(line) => {
                let text = self.sheet.texts.of(side).line(line).chars().take(300).collect::<String>();
                let label = t("merge.lineLabel").with("side", name).with("line", line + 1).with("text", text);
                (label.text(&texts), None)
            }
            None => {
                let lines = match count {
                    0 => t("merge.noLines").text(&texts),
                    n => t("merge.lines").with("n", n).text(&texts),
                };
                let label =
                    t("merge.blockLabel").with("side", name).with("n", conflict + 1).with("lines", &lines);
                (label.text(&texts), Some(lines))
            }
        };
        let is_active = self.hand == (row, side);
        // What is decided against is still there, and paler.
        let is_left = !is_open && line_in.is_some() && tick != Tick::On;
        let whose = Whose::from(side);
        let (colour, wash) = (whose.colour(&tokens), whose.wash(is_current, &tokens));
        let background = match line_in {
            None if !is_current => tokens.bg_alt,
            _ if is_left => gpui::transparent_black(),
            _ => wash,
        };
        let lit = tokens.bg.blend(background).blend(tokens.wash_white);
        let bar = div().absolute().left_0().top_0().h_full().w(BAR).bg(colour);
        let bar = bar.when(is_left, |bar| bar.opacity(0.35));
        let head = head.map(|lines| {
            let colour = if is_current { tokens.fg } else { tokens.fg_dim };
            let title = t("merge.conflict").with("n", conflict + 1).text(&texts);
            div()
                .flex()
                .min_w_0()
                .gap(px(8.))
                .font_family(tokens.font_ui.family.clone())
                .text_color(colour)
                .child(div().flex_none().font_weight(tokens.medium).child(title))
                .child(div().flex_none().text_color(tokens.fg_dim).child(lines))
                .children((side == Side::Theirs).then(|| self.note(conflict, cx)).flatten())
        });
        let id = if side == Side::Ours { ("ours", row) } else { ("theirs", row) };
        half.id(id)
            .test_support()
            .role(Role::CheckBox)
            .aria_label(label)
            .aria_toggled(match tick {
                Tick::On => Toggled::True,
                Tick::Some => Toggled::Mixed,
                Tick::Off => Toggled::False,
            })
            .when(is_active, |this| this.aria_active_descendant())
            .cursor_pointer()
            .bg(background)
            .hover(|style| style.bg(lit))
            .on_click(cx.listener(move |this, _, window, cx| this.toggle(row, side, window, cx)))
            .child(bar)
            .child(tick_box(tick, colour, cx))
            .children(number)
            .children(text.map(|text| text.when(is_left, |this| this.opacity(0.5))))
            .children(head)
            .when(is_active && draw.has_focus, |this| {
                this.child(div().absolute().inset_0().border_1().border_color(tokens.accent))
            })
            .into_any_element()
    }

    /// What there is to say about a conflict beside its lines.
    fn note(&self, conflict: usize, cx: &App) -> Option<gpui::Div> {
        let conflict = self.solving.read(cx).merge().conflicts().get(conflict)?;
        let text = match conflict.state {
            State::Typed => cx.t("merge.typed"),
            State::Suggested { is_confirmed: false } => cx.t("merge.ai.suggested"),
            _ if conflict.looks_the_same() => cx.t("merge.sameText"),
            _ => return None,
        };
        Some(div().min_w_0().truncate().text_color(tokens(cx).fg_soft).child(text))
    }

    /// The part of a line that is in view.
    fn text(&self, line: u32, side: Side, draw: &Draw) -> gpui::Div {
        let text = self.sheet.texts.of(side).line(line);
        let slide = self.slide.0.at.get();
        let from = (slide / draw.advance) as u32;
        let tab = self.sheet.tab;
        let (start, column) = byte_at(text, 0, from, 0, tab, FARTHEST);
        let (end, _) = byte_at(text, start, WINDOW, column, tab, FARTHEST);
        let drawn = Drawn::new(text, start..end, column, tab);
        let styles = styles(&drawn, start..end, self.colours.of(side).line(line));
        let left = px(column as f32 * draw.advance - slide);
        let shown = StyledText::new(drawn.text).with_highlights(styles);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(div().absolute().top_0().left(left).whitespace_nowrap().child(shown))
    }
}

struct Draw {
    /// The width of a character.
    advance: f32,
    /// The width of the numbers.
    number: f32,
    has_focus: bool,
}

/// The colours of a part of a line, which is drawn as `drawn`.
fn styles(drawn: &Drawn, part: Range<usize>, tokens: &[Token]) -> Vec<(Range<usize>, HighlightStyle)> {
    let place = |byte: usize| drawn.to_drawn(byte.clamp(part.start, part.end) - part.start);
    let ends = tokens.iter().skip(1).map(|token| token.start as usize).chain([part.end]);
    let pieces = tokens.iter().zip(ends).filter_map(|(token, end)| {
        let range = place(token.start as usize)..place(end.max(token.start as usize));
        let style = HighlightStyle {
            color: Some(legible(token.style)),
            font_weight: token.style.bold().then_some(FontWeight::BOLD),
            font_style: token.style.italic().then_some(FontStyle::Italic),
            ..HighlightStyle::default()
        };
        (!range.is_empty()).then_some((range, style))
    });
    pieces.collect()
}

fn tick_box(tick: Tick, colour: Hsla, cx: &App) -> impl IntoElement {
    let tokens = tokens(cx);
    let is_set = tick != Tick::Off;
    let icon = match tick {
        Tick::On => Some(IconName::Check),
        Tick::Some => Some(IconName::Minus),
        Tick::Off => None,
    };
    div().flex_none().w(px(TICKS)).h_full().flex().items_center().justify_center().child(
        div()
            .size(px(13.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(2.))
            .border_1()
            .border_color(colour)
            .bg(if is_set { colour } else { tokens.bg_input })
            .children(icon.map(|icon| Icon::new(icon).size(px(11.)).colour(tokens.on_accent))),
    )
}

impl Render for Sides {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let rows = cx.processor(|this: &mut Self, range, window, cx| this.rows(range, window, cx));
        let slide = self.slide.clone();
        let wheel = cx.listener(|this, event: &gpui::ScrollEvent, window, cx| {
            let by = event.delta.pixel_delta(window.line_height());
            // Windows sends the wheel with Shift as one that turns sideways.
            let by = if event.modifiers.shift && by.x == px(0.) { by.y } else { by.x };
            if by != px(0.) {
                let before = this.slide.0.at.get();
                this.slide.set(before - f32::from(by));
                if this.slide.0.at.get() != before {
                    cx.notify();
                }
            }
        });
        let below = self.slide.is_needed();
        let measured = self.slide.clone();
        mono(div(), cx)
            .id("merge-sides")
            .test_support()
            .role(Role::Group)
            .aria_label(cx.t("merge.sides"))
            .track_focus(&self.focus.clone().tab_stop(true))
            .on_key_down(cx.listener(Self::key_down))
            .on_scroll(wheel)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(tokens.bg)
            .text_color(tokens.fg)
            .text_size(px(12.))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        gpui::uniform_list("rows", self.sheet.rows.len(), rows)
                            .size_full()
                            .track_scroll(&self.scroll),
                    )
                    .child(Scrollbar::vertical(&self.scroll)),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .h(if below { SCROLLBAR } else { px(0.) })
                    .child(
                        gpui::canvas(
                            move |bounds, _, _| {
                                let width = measured.0.view.get().size.width;
                                let size = gpui::size(width, bounds.size.height);
                                measured.0.view.set(Bounds { origin: bounds.origin, size });
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .when(below, |this| this.child(Scrollbar::horizontal(&slide))),
            )
    }
}

#[cfg(test)]
mod tests {
    use gud_merge::MARKER;

    use super::*;

    fn sheet(marked: &str) -> (Merge, Sheet) {
        let merge = Merge::read(marked, MARKER).unwrap();
        let sheet = Sheet::new(&merge);
        (merge, sheet)
    }

    /// Every row as it is read: the head, or both texts.
    fn rows(sheet: &Sheet) -> Vec<String> {
        let text = |row, side| sheet.line(row, side).map_or("-", |line| sheet.texts.of(side).line(line));
        let rows = sheet.rows.iter().enumerate().map(|(row, what)| match what {
            Row::Head(conflict) => format!("# {conflict}"),
            _ => format!("{} | {}", text(row, Side::Ours), text(row, Side::Theirs)),
        });
        rows.collect()
    }

    #[test]
    fn the_same_lines_stand_beside_each_other() {
        let (_, of) =
            sheet("a\n<<<<<<< m\n1\n2\n=======\n3\n>>>>>>> o\nb\n<<<<<<< m\n=======\n4\n>>>>>>> o\nc\n");
        assert_eq!(rows(&of), ["a | a", "# 0", "1 | 3", "2 | -", "b | b", "# 1", "- | 4", "c | c"]);
        let (_, of) = sheet("<<<<<<< m\n1\n=======\n>>>>>>> o\n<<<<<<< m\n=======\n2\n>>>>>>> o\n");
        assert_eq!(rows(&of), ["# 0", "1 | -", "# 1", "- | 2"]);
    }

    #[test]
    fn a_line_of_git_is_a_line_here() {
        let (merge, of) = sheet("a\rb\n<<<<<<< m\n\u{feff}1\r\n=======\n2\n>>>>>>> o\nb\n");
        assert_eq!(rows(&of), ["a\u{240d}b | a\u{240d}b", "# 0", "\u{feff}1 | 2", "b | b"]);
        assert_eq!(merge.side(Side::Ours).len(), of.texts.ours.len() as usize);
        let (_, of) = sheet("\u{feff}<<<<<<< m\n1\n=======\n2\n>>>>>>> o\n");
        assert_eq!(rows(&of), ["# 0", "1 | 2"]);
    }

    #[test]
    fn the_keys_go_from_tick_to_tick() {
        let (_, of) =
            sheet("a\n<<<<<<< m\n1\n2\n=======\n3\n>>>>>>> o\nb\n<<<<<<< m\n=======\n4\n>>>>>>> o\nc\n");
        let walk = |side| {
            let mut row = 0;
            std::iter::from_fn(|| {
                row = of.beside(row, side, true)?;
                Some(row)
            })
            .collect::<Vec<_>>()
        };
        assert_eq!(walk(Side::Ours), [1, 2, 3, 5]);
        assert_eq!(walk(Side::Theirs), [1, 2, 5, 6]);
        assert_eq!(of.beside(5, Side::Theirs, false), Some(2));
    }
}
