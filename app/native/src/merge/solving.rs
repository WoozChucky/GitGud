//! A file while its conflicts are being solved: the merge and the field with
//! its result, which always say the same. Everything that changes one of them
//! goes through here.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use gpui::{prelude::*, Entity, EventEmitter, Hsla, SharedString, Subscription, Window};
use gpui_base::input::{Rope, RopeExt as _};
use gud_app::ai::OpenConflict;
use gud_highlight::LanguageId;
use gud_merge::{Conflict, Line, Merge, State, Step};

use super::colours::Whose;
use super::result::{Bar, Mark, ResultEvent, ResultField};
use crate::theme::{tokens, Tokens};
use crate::ui::IconName;

pub struct Solving {
    merge: Merge,
    field: Entity<ResultField>,
    /// The conflict that is looked at.
    current: Option<usize>,
    /// Goes up with everything that is taken, typed or undone.
    changes: u64,
    /// What the AI has said about conflicts.
    said: HashMap<usize, Said>,
    /// Those with a suggestion that somebody has looked at.
    looked: HashSet<usize>,
    /// Where the caret was put, until somebody moves it.
    put: Option<usize>,
    _changes: [Subscription; 2],
}

/// What the AI has said about a conflict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// This text, for a reason.
    Lines(Vec<String>, Option<String>),
    /// That it cannot tell what is right.
    Undecided(Option<String>),
    /// Nothing that can be used.
    Unusable,
    /// It was not asked about this one.
    TooLong,
}

pub enum SolvingEvent {
    /// Escape in the field.
    Leave,
}

impl EventEmitter<SolvingEvent> for Solving {}

/// What a decision looks like, beside its first line.
fn icon(state: &State, tokens: &Tokens) -> (IconName, Hsla) {
    match state {
        State::Open => (IconName::Ring, tokens.fg),
        State::Suggested { is_confirmed: false } => (IconName::Sparkle, tokens.fg),
        State::Typed => (IconName::Pencil, tokens.fg_dim),
        _ => (IconName::Check, tokens.fg_dim),
    }
}

impl Solving {
    pub fn new(
        merge: Merge,
        label: impl Into<SharedString>,
        language: Option<LanguageId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let label = label.into();
        let field = cx.new(|cx| ResultField::new(label, language, merge.result(), window, cx));
        let state = field.read(cx).state().clone();
        let changes = [
            cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
                ResultEvent::Typed(typed, after) => this.has_typed(typed, after, window, cx),
                ResultEvent::Undo => this.undo(window, cx),
                ResultEvent::Redo => this.redo(window, cx),
                ResultEvent::Leave => cx.emit(SolvingEvent::Leave),
            }),
            cx.observe(&state, |this, _, cx| this.follow_caret(cx)),
        ];
        let current = merge.after(None, Step::Next);
        let (said, looked) = Default::default();
        let this = Self { merge, field, current, changes: 0, said, looked, put: None, _changes: changes };
        this.mark(cx);
        this
    }

    pub fn merge(&self) -> &Merge {
        &self.merge
    }

    pub fn field(&self) -> &Entity<ResultField> {
        &self.field
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// Tells whether something has changed since.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// What to write into the file, with everything that was typed.
    pub fn file(&mut self, window: &mut Window, cx: &mut Context<Self>) -> String {
        self.settle(window, cx);
        self.merge.file()
    }

    /// Decides something about a conflict.
    pub fn pick(
        &mut self,
        conflict: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
        pick: impl FnOnce(&mut Merge),
    ) {
        self.change(false, window, cx, pick);
        self.look_at(conflict, cx);
    }

    /// The same for something that is about all of them.
    pub fn change(
        &mut self,
        along: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Merge),
    ) {
        self.settle(window, cx);
        change(&mut self.merge);
        self.update(along, window, cx);
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(true, window, cx, |merge| {
            merge.undo();
        });
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(true, window, cx, |merge| {
            merge.redo();
        });
    }

    // ---- the AI ----

    /// What the AI can be asked about: those that are open now.
    pub fn open_conflicts(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<OpenConflict> {
        self.settle(window, cx);
        let conflicts = self.merge.conflicts().iter().enumerate();
        let open = conflicts.filter(|(_, conflict)| conflict.state == State::Open);
        let texts = |lines: &[Line]| lines.iter().map(|line| line.text.clone()).collect();
        let owned = |lines: Vec<&str>| lines.into_iter().map(str::to_owned).collect();
        open.map(|(at, conflict)| {
            let (before, after) = self.merge.around(at, gud_app::ai::AROUND);
            OpenConflict {
                number: at as u32 + 1,
                before: owned(before),
                ours: texts(&conflict.ours),
                ancestor: None, // which the core finds
                theirs: texts(&conflict.theirs),
                after: owned(after),
            }
        })
        .collect()
    }

    /// Puts what was suggested in the place of the conflicts that are still open.
    /// Tells how many these are. Whoever types stays where he is.
    pub fn suggest(
        &mut self,
        said: HashMap<usize, Said>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        self.settle(window, cx);
        let said: HashMap<_, _> = said.into_iter().filter(|(at, _)| self.is_open(*at)).collect();
        let texts: HashMap<usize, Vec<String>> = said
            .iter()
            .filter_map(|(at, said)| match said {
                Said::Lines(lines, _) => Some((*at, lines.clone())),
                _ => None,
            })
            .collect();
        self.said.extend(said);
        if texts.is_empty() {
            cx.notify();
            return 0;
        }
        for at in texts.keys() {
            self.looked.remove(at);
        }
        // What is selected and what is in view stay where they are.
        let state = self.field.read(cx).state().clone();
        let (selected, top, scroll) = {
            let state = state.read(cx);
            let row = state.visible_row_range().map_or(0, |rows| rows.start);
            (state.selected_range(), state.text().line_start_offset(row), state.scroll_y_f64())
        };
        let [start, end, top] = [selected.start, selected.end, top].map(|at| self.place(at));
        self.merge.suggest(&texts);
        self.update(false, window, cx);
        let (selected, top) = (self.at(start)..self.at(end), self.at(top));
        state.update(cx, |state, cx| {
            state.set_selected_range(selected, cx);
            if let Some(height) = state.line_height().map(|height| f64::from(f32::from(height))) {
                let row = state.text().offset_to_point(top).row;
                state.set_scroll_y_f64(scroll % height - row as f64 * height, cx);
            }
        });
        self.put = Some(state.read(cx).cursor());
        texts.len()
    }

    fn is_open(&self, conflict: usize) -> bool {
        self.merge.conflicts().get(conflict).is_some_and(|of| of.state == State::Open)
    }

    /// Where something is in the result, from the conflict it is in or behind.
    fn place(&self, at: usize) -> Place {
        let count = self.merge.conflicts().len();
        let conflict = (0..count).rev().find(|&conflict| self.merge.region(conflict).start <= at);
        let Some(conflict) = conflict else { return Place::Before(at) };
        let region = self.merge.region(conflict);
        match at.checked_sub(region.end) {
            Some(behind) => Place::Behind(conflict, behind),
            None => Place::In(conflict, at - region.start),
        }
    }

    /// The same after something has changed.
    fn at(&self, place: Place) -> usize {
        match place {
            Place::Before(at) => at,
            Place::In(conflict, inside) => {
                let region = self.merge.region(conflict);
                let at = (region.start + inside).min(region.end);
                self.merge.result().floor_char_boundary(at)
            }
            Place::Behind(conflict, behind) => self.merge.region(conflict).end + behind,
        }
    }

    /// What the AI has said about the conflict that is looked at, as long as that
    /// is what is there.
    pub fn said(&self) -> Option<&Said> {
        let current = self.current?;
        let state = &self.merge.conflicts().get(current)?.state;
        self.said.get(&current).filter(|said| match said {
            Said::Lines(..) => *state == State::Suggested { is_confirmed: false },
            _ => *state == State::Open,
        })
    }

    /// Agrees to the suggestion that is looked at.
    pub fn keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settle(window, cx);
        if let Some(current) = self.current {
            // The text stays as it is, so there is nothing new to save.
            self.merge.confirm(current);
            self.look_at(current, cx);
        }
    }

    /// How many suggestions are there that nobody has looked at.
    pub fn unseen(&self) -> usize {
        let is_unseen = |(at, conflict): &(usize, &Conflict)| {
            conflict.state == State::Suggested { is_confirmed: false } && !self.looked.contains(at)
        };
        self.merge.conflicts().iter().enumerate().filter(is_unseen).count()
    }

    /// To the next conflict that is open, or to any when none is.
    pub fn step(&mut self, step: Step, cx: &mut Context<Self>) {
        if let Some(next) = self.merge.after(self.current, step) {
            self.look_at(next, cx);
        }
    }

    pub fn look_at(&mut self, conflict: usize, cx: &mut Context<Self>) {
        if conflict >= self.merge.conflicts().len() {
            return;
        }
        self.current = Some(conflict);
        self.looked.insert(conflict);
        let region = self.merge.region(conflict);
        self.field.update(cx, |field, cx| field.look_at(region, cx));
        self.mark(cx);
        cx.notify();
    }

    /// Takes over what is in the field and was not told yet.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let merge = &self.merge;
        let untold = self.field.update(cx, |field, cx| field.take_untold(merge.result(), window, cx));
        if let Some((range, with)) = untold {
            // What is refused goes when the field shows the result again.
            let _ = self.merge.typed(range, &with);
            self.update(false, window, cx);
        }
    }

    fn has_typed(
        &mut self,
        typed: &[(Range<usize>, String)],
        after: &Rope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (range, with) in typed {
            let (range, with) = match self.merge.result().get(range.clone()) {
                // An input method tells of the whole text, whatever it has changed.
                Some(old) if old.len() == self.merge.result().len() => {
                    let (start, end) = super::result::apart(old, with);
                    (start..old.len() - end, &with[start..with.len() - end])
                }
                _ => (range.clone(), with.as_str()),
            };
            if self.merge.typed(range, with).is_err() {
                break; // the rest is about a text that is not there
            }
        }
        if *after == *self.merge.result() {
            // The field has it already, and maybe more that it will tell of.
            self.changes += 1;
            self.mark(cx);
            cx.notify();
        } else if *after == *self.field.read(cx).state().read(cx).text() {
            self.update(false, window, cx);
        } else {
            // More was typed on top of what the merge has not taken as it was.
            self.settle(window, cx);
            self.update(false, window, cx);
        }
    }

    fn update(&mut self, along: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.changes += 1;
        let merge = &self.merge;
        self.field.update(cx, |field, cx| field.show(merge.result(), along, window, cx));
        self.mark(cx);
        cx.notify();
    }

    fn mark(&self, cx: &mut Context<Self>) {
        let tokens = tokens(cx);
        let (marks, bars) = {
            let state = self.field.read(cx).state().read(cx);
            let text = state.text();
            let row = |byte| text.offset_to_point(byte).row;
            let (mut marks, mut bars) = (Vec::new(), Vec::new());
            for (at, conflict) in self.merge.conflicts().iter().enumerate() {
                let region = self.merge.region(at);
                let start = row(region.start);
                bars_of(&conflict.state, region.clone(), &mut bars, &tokens, |line| {
                    text.line_start_offset(start + line).min(region.end)
                });
                if region.is_empty() {
                    continue;
                }
                let end = row(region.end);
                // The last line of a file may have no end.
                let end = end + usize::from(text.line_start_offset(end) < region.end);
                let background = Whose::Result.wash(self.current == Some(at), &tokens);
                marks.push(Mark { rows: start..end, background, icon: icon(&conflict.state, &tokens) });
            }
            (marks, bars)
        };
        self.field.update(cx, |field, cx| field.set_marks(marks, bars, cx));
    }

    /// Whoever clicks into a conflict in the result looks at it.
    fn follow_caret(&mut self, cx: &mut Context<Self>) {
        let state = self.field.read(cx).state().read(cx);
        if state.is_composing() || state.text().len() != self.merge.result().len() {
            return;
        }
        let caret = state.cursor();
        if self.put == Some(caret) {
            return;
        }
        self.put = None;
        let is_in = |at: usize| {
            let region = self.merge.region(at);
            region.contains(&caret) || region.start == caret
        };
        if let Some(current) = self.current.filter(|&at| is_in(at)) {
            self.looked.insert(current);
            return;
        }
        let count = self.merge.conflicts().len();
        // They are in their order.
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            if self.merge.region(middle).start <= caret {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if let Some(at) = low.checked_sub(1).filter(|&at| is_in(at)) {
            self.current = Some(at);
            self.looked.insert(at);
            self.mark(cx);
            cx.notify();
        }
    }
}

/// See [`Solving::place`].
#[derive(Clone, Copy)]
enum Place {
    Before(usize),
    In(usize, usize),
    Behind(usize, usize),
}

/// The bars beside a conflict: one for each stretch of lines of the same side.
/// `line` tells where a line of it starts.
fn bars_of(
    state: &State,
    region: Range<usize>,
    bars: &mut Vec<Bar>,
    tokens: &Tokens,
    line: impl Fn(usize) -> usize,
) {
    let State::Taken { lines } = state else {
        bars.push((region, Whose::Result.colour(tokens)));
        return;
    };
    let mut from = 0;
    for stretch in lines.chunk_by(|(one, _), (next, _)| one == next) {
        let Some((side, _)) = stretch.first() else { continue };
        let to = from + stretch.len();
        // The last one of the file may have no end.
        let end = if to == lines.len() { region.end } else { line(to) };
        bars.push((line(from)..end, Whose::from(*side).colour(tokens)));
        from = to;
    }
}

/// Which language a file has its colours from.
pub fn language(path: &str, text: &str) -> Option<LanguageId> {
    gud_highlight::language_of(path, text.lines().next().unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use gud_merge::Side::{self, Ours, Theirs};

    use super::*;

    /// Which side each stretch of the result is from. Not known is neither.
    #[test]
    fn the_bars_say_whose_the_lines_are() {
        let tokens = Tokens::for_test();
        let of = |state: State, region: Range<usize>| {
            let mut bars = Vec::new();
            // Every line has ten bytes, but for a last one without an end.
            bars_of(&state, region.clone(), &mut bars, &tokens, |line| region.start + line * 10);
            let whose = [Whose::Ours, Whose::Theirs, Whose::Result];
            let named = |(range, colour): Bar| {
                (range, whose.into_iter().find(|whose| whose.colour(&tokens) == colour).unwrap())
            };
            bars.into_iter().map(named).collect::<Vec<_>>()
        };
        let taken = |lines: &[(Side, u32)]| State::Taken { lines: lines.to_vec() };
        let all = of(taken(&[(Ours, 0), (Ours, 3), (Theirs, 1), (Ours, 1)]), 100..137);
        assert_eq!(all, [(100..120, Whose::Ours), (120..130, Whose::Theirs), (130..137, Whose::Ours)]);
        assert_eq!(of(State::Typed, 100..137), [(100..137, Whose::Result)]);
        // Between two lines, where something is left out.
        assert_eq!(of(State::Neither, 100..100), [(100..100, Whose::Result)]);
    }
}
