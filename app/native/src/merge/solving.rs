//! A file while its conflicts are being solved: the merge and the field with
//! its result, which always say the same. Everything that changes one of them
//! goes through here.

use std::ops::Range;

use gpui::{prelude::*, Entity, EventEmitter, Hsla, SharedString, Subscription, Window};
use gpui_base::input::{Rope, RopeExt as _};
use gud_highlight::LanguageId;
use gud_merge::{Merge, State, Step};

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
    _changes: [Subscription; 2],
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
        State::Typed => (IconName::Pencil, tokens.fg_dim),
        State::Taken { .. } | State::Neither => (IconName::Check, tokens.fg_dim),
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
        let this = Self { merge, field, current, changes: 0, _changes: changes };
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
        let is_in = |at: usize| {
            let region = self.merge.region(at);
            region.contains(&caret) || region.start == caret
        };
        if self.current.is_some_and(is_in) {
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
            self.mark(cx);
            cx.notify();
        }
    }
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
        let to = from + stretch.len();
        // The last one of the file may have no end.
        let end = if to == lines.len() { region.end } else { line(to) };
        bars.push((line(from)..end, Whose::from(stretch[0].0).colour(tokens)));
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
