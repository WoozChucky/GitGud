//! Searching in the code, going to a line, and the menu of the text.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gpui::{
    actions, div, point, prelude::*, px, App, Context, Entity, FocusHandle, KeyBinding, Pixels, Point, Role,
    SharedString, Subscription, Task, Window,
};
use gpui_base::TestSupportExt as _;
use gud_diff::{Position, Query, Side, Span};

use super::bars::Glyph;
use super::folds::Fold;
use super::motion;
use super::pane::{Pane, Selection};
use super::sheet::{Place, Sheet, NONE};
use super::words::{fill, say, Word};
use crate::overlay::{open_menu, Menu, MenuItem};
use crate::texts::{words, Translate as _};
use crate::theme::tokens;
use crate::ui::{mono, FieldEvent, IconButton, IconName, Press, TextField};

actions!(code_find, [Next, Previous, Close, Case, WholeWord, Regex, Within]);

const CONTEXT: &str = "CodeFind";
/// How high the box is. The text moves down by it, so that nothing is covered.
pub const HEIGHT: f64 = 34.;
/// Beside it is the scrollbar.
const RIGHT: f32 = 18.;
const GAP: f32 = 3.;
/// How wide the field is, and what stands beside it: the buttons with the
/// count, which is one of them, or only the button that closes the box.
const LONGEST: f32 = 200.;
const SHORTEST: f32 = 60.;
const BESIDE_FIELD: f32 = 271.;
const BESIDE_LINE: f32 = 48.;
const COUNT: f32 = 66.;

pub fn init(cx: &mut App) {
    let field = format!("{CONTEXT} > Input");
    let own = Some(field.as_str());
    cx.bind_keys([
        KeyBinding::new("enter", Next, own),
        KeyBinding::new("shift-enter", Previous, own),
        KeyBinding::new("escape", Close, own),
        KeyBinding::new("escape", Close, Some(CONTEXT)),
        KeyBinding::new("f3", Next, Some(CONTEXT)),
        KeyBinding::new("shift-f3", Previous, Some(CONTEXT)),
        KeyBinding::new("alt-c", Case, Some(CONTEXT)),
        KeyBinding::new("alt-w", WholeWord, Some(CONTEXT)),
        KeyBinding::new("alt-r", Regex, Some(CONTEXT)),
        KeyBinding::new("alt-l", Within, Some(CONTEXT)),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    Text,
    Line,
}

struct Bar {
    asks: Asks,
    field: Entity<TextField>,
    /// Of the whole box.
    focus: FocusHandle,
    _changes: Subscription,
}

/// Where to go in what is found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// To the first match from the start of the selection on.
    Here,
    Next,
    Previous,
}

/// A search that goes on.
struct Work {
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
    /// What to do once it is known what there is.
    steps: Vec<Step>,
}

/// What is searched and what was found.
#[derive(Default)]
pub struct Search {
    bar: Option<Bar>,
    query: Query,
    /// Only in what was selected when this was asked for.
    within: Option<Selection>,
    /// The side that was searched last, perhaps still without an end.
    asked: Option<Side>,
    /// The side that the matches are of.
    side: Option<Side>,
    matches: Arc<Vec<Range<Place>>>,
    /// Another number whenever `matches` are others.
    id: u64,
    /// The pattern cannot be read.
    is_bad: bool,
    work: Option<Work>,
}

impl Search {
    /// The matches are of another text now.
    pub fn end(&mut self) {
        self.stop();
        (self.matches, self.within) = (Arc::default(), None);
        self.id += 1;
    }

    fn stop(&mut self) {
        if let Some(work) = self.work.take() {
            work.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// What was asked for while it was still searched.
    pub fn steps(&self) -> Vec<Step> {
        self.work.as_ref().map(|work| work.steps.clone()).unwrap_or_default()
    }

    /// Whether what is found is marked, but in another layout than this one.
    pub fn is_of_other_layout(&self, is_split: bool) -> bool {
        self.is_marking() && self.asked.is_some() != is_split
    }

    pub fn is_marking(&self) -> bool {
        self.bar.as_ref().is_some_and(|bar| bar.asks == Asks::Text)
    }

    /// Whether the keys are for the box.
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.bar.as_ref().is_some_and(|bar| bar.focus.contains_focused(window, cx))
    }

    #[cfg(test)]
    pub fn set_text(&mut self, text: &str) {
        self.query.text = text.to_owned();
    }

    #[cfg(test)]
    pub fn of(matches: Vec<Range<Place>>, side: Option<Side>) -> Self {
        Self { matches: Arc::new(matches), side, ..Self::default() }
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.matches.len()
    }

    /// What is marked is what there is to find.
    #[cfg(test)]
    pub fn is_right(&self, sheet: &Sheet, is_split: bool, after: &[(u32, u32)]) {
        assert!(self.work.is_none());
        if self.is_marking() {
            assert_eq!((self.side.is_some(), self.asked), (is_split, self.side), "{after:?}");
            let found = find(sheet, &self.query, self.within, self.side, &AtomicBool::new(false));
            assert_eq!(*self.matches, found.unwrap_or_default(), "{after:?}");
        }
    }

    pub fn is_open(&self) -> bool {
        self.bar.is_some()
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// All that was found, and the side it is on.
    pub fn marked(&self) -> (Option<Side>, &[Range<Place>]) {
        (self.side, &self.matches)
    }

    /// Which of the matches is selected, if it is one.
    pub fn chosen(&self, selected: Option<Selection>) -> Option<usize> {
        let selected = selected.filter(|selected| selected.side == self.side)?.range();
        let at = self.matches.binary_search_by_key(&selected.start, |range| range.start).ok()?;
        (self.matches.get(at) == Some(&selected)).then_some(at)
    }

    /// The matches that a line has a part of.
    pub fn matches_in(&self, flat: u32, side: Option<Side>) -> impl Iterator<Item = Range<Place>> + '_ {
        let is_shown = self.is_marking() && self.side == side;
        let first = self.matches.partition_point(|range| range.end.flat < flat);
        let rest = self.matches.get(first..).unwrap_or(&[]).iter();
        rest.take_while(move |range| is_shown && range.start.flat <= flat).cloned()
    }
}

/// All matches in what is shown, in the order of the lines. Without sides the
/// removed lines are searched too.
fn find(
    sheet: &Sheet,
    query: &Query,
    within: Option<Selection>,
    side: Option<Side>,
    cancel: &AtomicBool,
) -> Option<Vec<Range<Place>>> {
    let sides: &[Side] = match side {
        Some(Side::Old) => &[Side::Old],
        None if sheet.is_diff() && !sheet.diff.is_new => &[Side::New, Side::Old],
        _ => &[Side::New],
    };
    let mut found = Vec::new();
    for &of in sides {
        let text = sheet.text(of);
        let query = Query { within: within.and_then(|within| span(sheet, within, of)), ..query.clone() };
        if within.is_some() && query.within.is_none() {
            continue; // nothing of this side is selected
        }
        let place = |at: Position| {
            let flat = sheet.flat_of(of, at.line)?;
            Some(Place { flat, byte: text.byte(at) as u32 })
        };
        let spans = gud_diff::find(text, &query, cancel).ok()?;
        found.extend(spans.into_iter().filter_map(|span| {
            let range = place(span.start)?..place(span.end)?;
            // What both texts have is found in the new one.
            let is_twice = side.is_none() && of == Side::Old && sheet.flat(range.start.flat).new != NONE;
            (!is_twice).then_some(range)
        }));
    }
    found.sort_unstable_by_key(|range| range.start);
    Some(found)
}

/// What a selection covers of one of the texts.
fn span(sheet: &Sheet, selection: Selection, side: Side) -> Option<Span> {
    let range = selection.range();
    let column =
        |line: &str, byte: u32| line.get(..byte as usize).map_or(0, |text| text.encode_utf16().count());
    let mut lines = (range.start.flat..=range.end.flat).filter_map(|flat| {
        let (_, line) = sheet.line(flat, Some(side))?;
        Some((flat, line))
    });
    let first = lines.next()?;
    let last = lines.next_back().unwrap_or(first);
    let text = sheet.text(side);
    let start = if first.0 == range.start.flat { column(text.line(first.1), range.start.byte) } else { 0 };
    let end = if last.0 == range.end.flat { range.end.byte } else { text.line(last.1).len() as u32 };
    let end = column(text.line(last.1), end);
    Some(Span {
        start: Position { line: first.1, column: start as u32 },
        end: Position { line: last.1, column: end as u32 },
    })
}

impl Pane {
    /// Opens the box, with what is selected in it.
    pub fn open_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet().is_none() {
            return;
        }
        if let Some(text) = self.wanted_text() {
            self.finder.query.text = text;
        }
        self.open_bar(Asks::Text, self.finder.query.text.clone(), window, cx);
        self.search(Vec::new(), cx);
    }

    pub fn open_go_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_bar(Asks::Line, String::new(), window, cx);
    }

    fn open_bar(&mut self, asks: Asks, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let field = match &self.finder.bar {
            Some(bar) if bar.asks == asks => bar.field.clone(),
            _ => {
                let field = cx.new(|cx| {
                    let name = if asks == Asks::Text { Word::Find } else { Word::GoToLine };
                    let field = TextField::new(words(move |cx| say(name, cx)), window, cx);
                    let of = self.side().unwrap_or(Side::New);
                    let total = self.sheet().map_or(0, |sheet| sheet.text(of).len());
                    let hint = match asks {
                        Asks::Text => words(|cx| say(Word::Find, cx)),
                        Asks::Line => {
                            words(move |cx| fill(Word::LineNumber, &[("total", total.to_string())], cx))
                        }
                    };
                    field.placeholder(hint, window, cx)
                });
                let changes = cx.subscribe_in(&field, window, |this, field, event, _, cx| {
                    if matches!(event, FieldEvent::Change)
                        && this.finder.bar.as_ref().is_some_and(|bar| bar.asks == Asks::Text)
                    {
                        let text = field.read(cx).text(cx).to_string();
                        if text != this.finder.query.text {
                            this.finder.query.text = text;
                            this.search(vec![Step::Here], cx);
                        }
                    }
                });
                self.finder.bar =
                    Some(Bar { asks, field: field.clone(), focus: cx.focus_handle(), _changes: changes });
                field
            }
        };
        field.update(cx, |field, cx| {
            field.set_text(text, window, cx);
            field.select_all(window, cx);
        });
        window.focus(&gpui::Focusable::focus_handle(field.read(cx), cx), cx);
        cx.notify();
    }

    /// A line number belongs to one file. What is searched stays for the next one.
    pub fn end_go_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finder.bar.as_ref().is_some_and(|bar| bar.asks == Asks::Line) {
            let is_focused = self.finder.is_focused(window, cx);
            self.finder.bar = None;
            if is_focused {
                window.focus(&gpui::Focusable::focus_handle(self, cx), cx);
            }
        }
    }

    pub fn close_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finder.bar = None;
        if self.finder.within.is_some() {
            // F3 goes on in all of it.
            self.finder.end();
        }
        window.focus(&gpui::Focusable::focus_handle(self, cx), cx);
        cx.notify();
    }

    /// What someone who searches now most likely looks for.
    fn wanted_text(&self) -> Option<String> {
        let (selection, sheet) = (self.selection()?, self.sheet()?);
        let range = selection.range();
        let line = sheet.at(range.start.flat, selection.side);
        let text = if selection.is_empty() {
            line.get(motion::word_at(line, range.start.byte as usize)).filter(|word| motion::is_word(word))
        } else if range.start.flat == range.end.flat {
            line.get(range.start.byte as usize..range.end.byte as usize)
        } else {
            None
        };
        text.filter(|text| !text.is_empty() && text.len() < 1000).map(str::to_owned)
    }

    /// The text or the layout is another one, but the box is still open.
    pub fn search_again(&mut self, steps: Vec<Step>, cx: &mut Context<Self>) {
        if self.finder.is_open() {
            self.search(steps, cx);
        }
    }

    /// Searches everything again, and then goes where `steps` lead.
    pub(super) fn search(&mut self, steps: Vec<Step>, cx: &mut Context<Self>) {
        self.finder.stop();
        let side = self.side();
        let Some(sheet) = self.sheet().cloned() else { return };
        self.finder.asked = side;
        let (query, within) = (self.finder.query.clone(), self.finder.within);
        let cancel = Arc::new(AtomicBool::new(false));
        let of = cancel.clone();
        let work = cx.background_spawn(async move { find(&sheet, &query, within, side, &of) });
        let task = cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                let steps = this.finder.steps();
                this.finder.is_bad = found.is_none();
                this.finder.matches = Arc::new(found.unwrap_or_default());
                this.finder.side = side;
                this.finder.id += 1;
                steps.into_iter().for_each(|step| this.step(step, cx));
                // Last, because it is this task.
                this.finder.work = None;
                cx.notify();
            });
        });
        self.finder.work = Some(Work { cancel, _task: task, steps });
    }

    fn step(&mut self, step: Step, cx: &mut Context<Self>) {
        let start = self.selection().map(|selection| selection.range().start).unwrap_or_default();
        let from = match step {
            // The next one can begin where this one ends.
            Step::Next if self.finder.chosen(self.selection()).is_some() => {
                Place { byte: start.byte + 1, ..start }
            }
            _ => start,
        };
        self.choose(from, step != Step::Previous, cx);
    }

    /// Selects the first match from a place on, or the last one before it.
    fn choose(&mut self, from: Place, down: bool, cx: &mut Context<Self>) {
        let matches = self.finder.matches.clone();
        let next = if down {
            matches.iter().find(|range| range.start >= from).or(matches.first())
        } else {
            matches.iter().rev().find(|range| range.start < from).or(matches.last())
        };
        if let Some(range) = next {
            self.go_to(range.clone(), self.finder.side, cx);
        }
    }

    pub fn next_match(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let step = if down { Step::Next } else { Step::Previous };
        match self.finder.bar.as_ref().map(|bar| (bar.asks, bar.field.clone())) {
            Some((Asks::Line, field)) => {
                if let Ok(number) = field.read(cx).text(cx).trim().parse() {
                    self.close_bar(window, cx);
                    self.go_to_line(number, cx);
                }
                return;
            }
            Some(_) => {}
            None => {
                // Without the box it looks for what is selected, or was looked for before.
                let wanted = self.wanted_text().filter(|_| self.finder.query.text.is_empty());
                if let Some(text) = wanted {
                    self.finder.query.text = text;
                }
                if self.finder.query.text.is_empty() {
                    return;
                }
                if self.finder.matches.is_empty() && self.finder.work.is_none() {
                    self.search(vec![step], cx);
                    return;
                }
            }
        }
        if self.finder.asked != self.side() {
            // The other side was pressed, or there is another number of them.
            let steps = self.finder.steps().into_iter().chain([step]).collect();
            self.search(steps, cx);
        } else if let Some(work) = &mut self.finder.work {
            // What is there now was found for something else.
            work.steps.push(step);
        } else {
            self.step(step, cx);
        }
    }

    pub(super) fn set_option(&mut self, word: Word, cx: &mut Context<Self>) {
        let query = &mut self.finder.query;
        match word {
            Word::Case => query.case = !query.case,
            Word::Whole => query.word = !query.word,
            Word::Regex => query.regex = !query.regex,
            _ => {
                let selection = self.selection().filter(|selection| !selection.is_empty());
                self.finder.within = if self.finder.within.is_some() { None } else { selection };
            }
        }
        self.search(vec![Step::Here], cx);
        cx.notify();
    }

    /// The box at the top right.
    pub fn render_finder(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let bar = self.finder.bar.as_ref()?;
        let (tokens, asks, field, focus) = (tokens(cx), bar.asks, bar.field.clone(), bar.focus.clone());
        let query = &self.finder.query;
        let options = [
            (Word::Case, query.case, "Aa", "Alt+C"),
            (Word::Whole, query.word, "ab", "Alt+W"),
            (Word::Regex, query.regex, ".*", "Alt+R"),
        ];
        let is_within = self.finder.within.is_some();
        let total = self.finder.matches.len();
        let count: SharedString = if query.text.is_empty() {
            SharedString::default()
        } else if total == 0 {
            say(Word::NoResults, cx)
        } else {
            let at = self.finder.chosen(self.selection());
            let at = at.map_or("?".to_owned(), |at| (at + 1).to_string());
            let more = if total >= gud_diff::MOST_MATCHES { "+" } else { "" };
            fill(Word::Of, &[("n", at), ("total", format!("{total}{more}"))], cx)
        };
        let is_wrong =
            self.finder.is_bad || (total == 0 && !query.text.is_empty() && self.finder.work.is_none());

        let option = |word: Word, on: bool, key: &str, look: gpui::AnyElement, cx: &mut Context<Self>| {
            let name = say(word, cx);
            let mut press = Press::new(("option", word as usize), name.clone());
            press.tooltip = Some(format!("{name} ({key})").into());
            press.pressed = Some(on);
            press.on_click = Some(Box::new(cx.listener(move |this, _, _, cx| this.set_option(word, cx))));
            let press = press.element(1., tokens.radius_xs).size(px(20.)).justify_center();
            press
                .border_1()
                .border_color(if on { tokens.accent } else { gpui::transparent_black() })
                .rounded(tokens.radius_xs)
                .text_color(if on { tokens.fg } else { tokens.fg_dim })
                .when(on, |this| this.bg(tokens.wash_active))
                .hover(|style| style.bg(tokens.wash_white_strong))
                .child(look)
                .into_any_element()
        };
        // As Monaco does in little room: the field gives way, then the count.
        let width = f32::from(self.scroll.view().size.width);
        let room = if width > 0. { width - RIGHT } else { f32::MAX };
        let has_count = room >= BESIDE_FIELD + SHORTEST;
        let beside = match asks {
            Asks::Line => BESIDE_LINE,
            Asks::Text if has_count => BESIDE_FIELD,
            Asks::Text => BESIDE_FIELD - COUNT - GAP,
        };
        let mut parts = Vec::new();
        if asks == Asks::Text {
            for (word, on, look, key) in options {
                let text =
                    mono(div(), cx).text_size(px(11.)).when(word == Word::Whole, |this| this.underline());
                parts.push(option(word, on, key, text.child(look).into_any_element(), cx));
            }
            parts.extend(has_count.then(|| {
                div()
                    .id("count")
                    .role(Role::Status)
                    .aria_label(count.clone())
                    .test_support()
                    .min_w(px(COUNT))
                    .text_size(tokens.text_md)
                    .text_color(if is_wrong { tokens.red } else { tokens.fg_dim })
                    .whitespace_nowrap()
                    .child(count)
                    .into_any_element()
            }));
            let step = |id: &'static str, icon, word, down, cx: &mut Context<Self>| {
                let press =
                    cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window: &mut Window, cx| {
                        this.next_match(down, window, cx)
                    });
                IconButton::new(id, icon, say(word, cx))
                    .disabled(total == 0)
                    .on_click(press)
                    .into_any_element()
            };
            parts.push(step("previous", IconName::Up, Word::Previous, false, cx));
            parts.push(step("next", IconName::Down, Word::Next, true, cx));
            let look = Glyph::Within
                .element(14., if is_within { tokens.fg } else { tokens.fg_dim })
                .into_any_element();
            parts.push(option(Word::Within, is_within, "Alt+L", look, cx));
        }
        let close = cx.listener(|this, _: &gpui::ClickEvent, window, cx| this.close_bar(window, cx));
        parts.push(
            IconButton::new("close-find", IconName::Cross, say(Word::CloseFind, cx))
                .on_click(close)
                .into_any_element(),
        );

        let act = |down: bool| {
            cx.listener(move |this: &mut Self, _: &(), window: &mut Window, cx| {
                this.next_match(down, window, cx)
            })
        };
        let (next, previous) = (act(true), act(false));
        Some(
            crate::ui::text(cx)
                .id("finder")
                .test_support()
                .role(Role::Search)
                .aria_label(say(if asks == Asks::Text { Word::Find } else { Word::GoToLine }, cx))
                .key_context(CONTEXT)
                .on_action(move |_: &Next, window, cx| next(&(), window, cx))
                .on_action(move |_: &Previous, window, cx| previous(&(), window, cx))
                .on_action(cx.listener(|this, _: &Close, window, cx| this.close_bar(window, cx)))
                .on_action(cx.listener(|this, _: &Case, _, cx| this.set_option(Word::Case, cx)))
                .on_action(cx.listener(|this, _: &WholeWord, _, cx| this.set_option(Word::Whole, cx)))
                .on_action(cx.listener(|this, _: &Regex, _, cx| this.set_option(Word::Regex, cx)))
                .on_action(cx.listener(|this, _: &Within, _, cx| this.set_option(Word::Within, cx)))
                .track_focus(&focus)
                .occlude()
                .absolute()
                .top_0()
                .right(px(RIGHT))
                .h(px(HEIGHT as f32))
                .flex()
                .items_center()
                .gap(px(GAP))
                .px(px(6.))
                .bg(tokens.bg_alt)
                .border_1()
                .border_color(tokens.border)
                .rounded_b(tokens.radius_sm)
                .child(div().w(px((room - beside).clamp(SHORTEST, LONGEST))).mr(px(GAP)).child(field))
                .children(parts),
        )
    }

    // ---- the menu ----

    pub fn open_menu(&mut self, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet().cloned() else { return };
        if let Some(at) = at {
            self.put_caret_for_menu(at, window, cx);
        }
        window.focus(&gpui::Focusable::focus_handle(self, cx), cx);
        let view = self.scroll.view();
        let at = at.unwrap_or(view.origin + point(px(80.), px(24.)));
        let selection = self.selection();
        let has_text = self.can_copy();
        let mixes = selection.is_some_and(|selection| {
            selection.side.is_none() && !selection.is_empty() && sheet.mixes_removed(selection.range())
        });
        let this = cx.entity();
        let item = |label: SharedString, act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let this = this.clone();
            MenuItem::new(label, move |window, cx| this.update(cx, |this, cx| act(this, window, cx)))
        };
        let mut items = vec![item(cx.t("edit.copy"), |this, _, cx| this.copy(false, cx)).disabled(!has_text)];
        if sheet.is_diff() && !self.is_split() {
            items.push(item(say(Word::CopyRemoved, cx), |this, _, cx| this.copy(true, cx)).disabled(!mixes));
        }
        items.push(item(cx.t("edit.selectAll"), |this, _, cx| this.select_all(cx)));
        if let Some(link) = self.link() {
            let this = this.clone();
            items.push(MenuItem::new(say(Word::OpenLink, cx), move |_, cx| {
                this.update(cx, |_, cx| cx.emit(super::pane::PaneEvent::Link(link.clone())));
            }));
        }
        items.push(item(say(Word::Find, cx), |this, window, cx| this.open_finder(window, cx)).separated());
        if self.has_caret() {
            items.push(item(say(Word::GoToLine, cx), |this, window, cx| this.open_go_to(window, cx)));
        }
        if self.can_fold() {
            items.push(item(say(Word::Fold, cx), |this, _, cx| this.fold(Fold::Close, cx)).separated());
            items.push(item(say(Word::Unfold, cx), |this, _, cx| this.fold(Fold::Open, cx)));
            items.push(item(say(Word::FoldAll, cx), |this, _, cx| this.fold(Fold::CloseAll, cx)));
            items.push(item(say(Word::UnfoldAll, cx), |this, _, cx| this.fold(Fold::OpenAll, cx)));
        }
        // It takes the focus, which cannot happen while this is being changed.
        window.defer(cx, move |window, cx| {
            open_menu(Menu::new(at, items), window, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use gud_diff::Text;

    use super::*;

    fn compare(old: &str, new: &str) -> Sheet {
        let (old, new) = (Text::new(old), Text::new(new));
        let diff = gud_diff::diff(&old, &new, &Default::default(), &AtomicBool::new(false)).unwrap();
        Sheet::diff("a.ts", old, new, diff)
    }

    fn search(
        sheet: &Sheet,
        text: &str,
        within: Option<Selection>,
        side: Option<Side>,
    ) -> Vec<(u32, u32, u32)> {
        let query = Query { text: text.into(), ..Default::default() };
        let found = find(sheet, &query, within, side, &AtomicBool::new(false)).unwrap();
        found.into_iter().map(|range| (range.start.flat, range.start.byte, range.end.byte)).collect()
    }

    #[test]
    fn removed_lines_are_found_in_their_place() {
        // a é one | old one | new one | one
        let sheet = compare("é one\nold one\none\n", "é one\nnew one\none\n");
        assert_eq!(search(&sheet, "one", None, None), [(0, 3, 6), (1, 4, 7), (2, 4, 7), (3, 0, 3)]);
        assert_eq!(search(&sheet, "one", None, Some(Side::Old)), [(0, 3, 6), (1, 4, 7), (3, 0, 3)]);
        assert_eq!(search(&sheet, "one", None, Some(Side::New)), [(0, 3, 6), (2, 4, 7), (3, 0, 3)]);
        let place = |flat, byte| Place { flat, byte };
        let within = Selection { anchor: place(1, 0), head: place(2, 7), side: None };
        assert_eq!(search(&sheet, "one", Some(within), None), [(1, 4, 7), (2, 4, 7)]);
        let within = Selection { anchor: place(1, 0), head: place(1, 7), side: None };
        assert_eq!(search(&sheet, "one", Some(within), None), [(1, 4, 7)]);
    }

    #[test]
    fn a_pattern_that_cannot_be_read_finds_nothing() {
        let query = Query { text: "(".into(), regex: true, ..Default::default() };
        assert!(find(&compare("a", "b"), &query, None, None, &AtomicBool::new(false)).is_none());
    }
}
