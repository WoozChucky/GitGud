//! The field with the file as it will be. The kit writes in it; what the text
//! means is up to `gud_merge::Merge`, which also undoes: a line that was taken
//! and a word that was typed are taken back in their order. So the field tells
//! what somebody wrote, and then shows whatever the merge makes of it.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    actions, div, prelude::*, px, relative, App, Edges, Entity, EntityInputHandler as _, EventEmitter,
    FocusHandle, Focusable, Hsla, KeyBinding, Role, SharedString, Subscription, Window,
};
use gpui_base::input::{
    AddCursorAbove, AddCursorBelow, Editor, EditorState, Escape, GutterDecoration,
    GutterDecorationCollection, InputAccessibility, InputEditorStyle, InputEditsEvent, LineDecoration,
    LineDecorationProvider, Redo, Rope, RopeExt as _, TabSize, Undo,
};
use gud_highlight::LanguageId;

use super::paint::Paint;
use super::sides::BAR;
use crate::theme::tokens;
use crate::ui::{field_style, mono, prepare, IconName, OpenMenu};

actions!(merge_result, [Save]);

const RESULT: &str = "MergeResult";

pub(super) fn init(cx: &mut App) {
    let field = format!("{RESULT} > Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-s", Save, Some(RESULT)),
        KeyBinding::new("menu", OpenMenu, Some(&field)),
        KeyBinding::new("shift-f10", OpenMenu, Some(&field)),
    ]);
}

pub enum ResultEvent {
    /// Somebody wrote these in the place of these bytes, one after the other,
    /// and this is the text that came of it. The field can have more by now.
    Typed(Vec<(Range<usize>, String)>, Rope),
    Undo,
    Redo,
    /// Escape: Tab writes a tab here, so the keyboard needs another way out.
    Leave,
}

/// Lines that belong to a conflict.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub rows: Range<usize>,
    pub background: Hsla,
    /// Beside the first of them, so that colours are not all that tells what was
    /// decided.
    pub icon: (IconName, Hsla),
}

/// Whose lines these bytes are, as a bar at the edge. An empty range is drawn
/// between two lines.
pub type Bar = (Range<usize>, Hsla);

struct Marks(RefCell<Vec<Mark>>);

impl LineDecorationProvider for Marks {
    fn line_decorations(&self, rows: Range<usize>, _: &App) -> Vec<LineDecoration> {
        let marks = self.0.borrow();
        let first = marks.partition_point(|mark| mark.rows.end <= rows.start);
        let seen = marks.iter().skip(first).take_while(|mark| mark.rows.start < rows.end);
        seen.flat_map(|mark| {
            let rows = mark.rows.start.max(rows.start)..mark.rows.end.min(rows.end);
            rows.map(|row| {
                let line = LineDecoration::new(row).with_background(mark.background);
                let (icon, colour) = mark.icon;
                match row == mark.rows.start {
                    true => line.with_gutter_icon(icon.path(), colour),
                    false => line,
                }
            })
        })
        .collect()
    }

    fn has_gutter_icons(&self) -> bool {
        true
    }
}

pub struct ResultField {
    state: Entity<EditorState>,
    label: SharedString,
    marks: Rc<Marks>,
    bars: GutterDecorationCollection,
    paint: Option<Paint>,
    /// While it is not zero, what the kit tells of is known: `show` has written
    /// it, or `take_untold` has found it.
    deaf: usize,
    _typed: Subscription,
}

impl EventEmitter<ResultEvent> for ResultField {}

impl Focusable for ResultField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.read(cx).presentation().focus_handle().clone()
    }
}

/// Where a text differs from the one that is there, and what is there instead.
fn difference<'a>(now: &Rope, text: &'a str) -> Option<(Range<usize>, &'a str)> {
    if *now == *text {
        return None;
    }
    let old = now.to_string();
    let (from, end) = apart(&old, text);
    Some((from..old.len() - end, &text[from..text.len() - end]))
}

/// How many bytes two texts have in common at their start and at their end.
pub(super) fn apart(one: &str, other: &str) -> (usize, usize) {
    let same = |(one, other): &(u8, u8)| one == other;
    let mut start = one.bytes().zip(other.bytes()).take_while(same).count();
    while !one.is_char_boundary(start) || !other.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = one[start..].bytes().rev().zip(other[start..].bytes().rev()).take_while(same).count();
    while !one.is_char_boundary(one.len() - end) || !other.is_char_boundary(other.len() - end) {
        end -= 1;
    }
    (start, end)
}

/// What Tab writes, from how the first lines are moved in.
fn tab_of(text: &str) -> TabSize {
    let hard_tabs = text.lines().take(1000).any(|line| line.starts_with('\t'));
    let blanks = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let least = text.lines().take(1000).map(blanks).filter(|&blanks| blanks > 1).min();
    TabSize { tab_size: if hard_tabs { 4 } else { least.unwrap_or(4).min(8) }, hard_tabs }
}

impl ResultField {
    pub fn new(
        label: impl Into<SharedString>,
        language: Option<LanguageId>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let marks = Rc::new(Marks(RefCell::default()));
        let paint = language.map(Paint::new);
        let tab = tab_of(text);
        let state = cx.new(|cx| {
            let state = EditorState::new(window, cx).folding(false).auto_close(false).smart_indent(false);
            let mut state = state.soft_wrap(false).searchable(false).indent_guides(false).tab_size(tab);
            if let Some(paint) = paint.clone() {
                let paint = Rc::new(move |_: &str| Some(Box::new(paint.clone()) as _));
                state.set_highlighter_factory(paint, cx);
            }
            state.create_line_decorations_collection(marks.clone(), cx);
            state.set_value(text.to_owned(), window, cx);
            state
        });
        prepare(&state, cx);
        // The numbers of the lines have to be read on a wash, too.
        let colours = tokens(cx);
        let style = InputEditorStyle { muted_foreground: colours.fg_dim, ..field_style(&colours) };
        let bars = state.update(cx, |state, cx| {
            state.set_editor_style(style);
            state.set_gutter_decorations_width(BAR, cx);
            state.create_gutter_decorations_collection(Vec::new(), cx)
        });
        let typed = cx.subscribe(&state, |this, _, event: &InputEditsEvent, cx| {
            if this.deaf > 0 {
                return;
            }
            let Some((_, after)) = event.edits().last() else { return };
            let after = after.clone();
            let typed = event.edits().iter().map(|(edit, after)| {
                let with = after.slice(edit.start_byte..edit.new_end_byte).to_string();
                (edit.start_byte..edit.old_end_byte, with)
            });
            cx.emit(ResultEvent::Typed(typed.collect(), after));
        });
        Self { state, label: label.into(), marks, bars, paint, deaf: 0, _typed: typed }
    }

    /// The kit tells of a change a moment after it, but before anything else can
    /// happen. This is over behind that.
    fn know_all(&mut self, cx: &mut Context<Self>) {
        self.deaf += 1;
        let field = cx.weak_entity();
        let end = move |cx: &mut App| {
            let _ = field.update(cx, |this, _| this.deaf -= 1);
        };
        // What the kit does in a second step comes in between.
        cx.defer(|cx| cx.defer(|cx| cx.defer(end)));
    }

    pub fn state(&self) -> &Entity<EditorState> {
        &self.state
    }

    pub fn text(&self, cx: &App) -> String {
        self.state.read(cx).text().to_string()
    }

    /// Whether all lines have their colours.
    pub fn is_painted(&self) -> bool {
        self.paint.as_ref().is_none_or(Paint::is_done)
    }

    /// Whether something is typed that is not a text yet, as with Chinese.
    pub fn is_composing(&self, cx: &App) -> bool {
        self.state.read(cx).is_composing()
    }

    /// Where something else is than this text, which the field was made to show.
    /// It is what was typed and not told yet, such as what is being composed;
    /// nothing will tell of it any more.
    pub fn take_untold(
        &mut self,
        told: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Range<usize>, String)> {
        let now = self.state.read(cx).text().clone();
        let untold = difference(&now, told).map(|(there, _)| {
            let end = now.len() - there.end;
            (there.start..told.len() - end, now.slice(there).to_string())
        });
        if untold.is_some() {
            self.know_all(cx);
        }
        if self.is_composing(cx) {
            self.state.update(cx, |state, cx| state.unmark_text(window, cx));
        }
        untold
    }

    /// Makes this its text. The caret stays beside what it was beside, or goes
    /// `along` to what has changed.
    pub fn show(&mut self, text: &str, along: bool, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.clone();
        if *state.read(cx).text() == *text {
            return;
        }
        self.know_all(cx);
        state.update(cx, |state, cx| {
            let Some((range, with)) = difference(state.text(), text) else { return };
            let caret = state.cursor();
            let now = state.text();
            let there = now.offset_to_offset_utf16(range.start)..now.offset_to_offset_utf16(range.end);
            state.replace_text_in_range(Some(there), with, window, cx);
            let caret = match caret {
                _ if along => range.start + with.len(),
                caret if caret <= range.start => caret,
                caret if caret >= range.end => caret - range.end + range.start + with.len(),
                _ => range.start,
            };
            state.set_selected_range(caret..caret, cx);
        });
    }

    /// Which lines belong to conflicts, from the top, and whose they are.
    pub fn set_marks(&self, marks: Vec<Mark>, bars: Vec<Bar>, cx: &mut Context<Self>) {
        let bars = bars.into_iter().map(|(range, colour)| GutterDecoration::new(range).with_color(colour));
        self.bars.set(bars.collect(), cx);
        if *self.marks.0.borrow() != marks {
            self.marks.0.replace(marks);
            self.state.update(cx, |_, cx| cx.notify());
        }
    }

    /// Puts the caret at the start of a stretch, unless it is in there, and
    /// brings that line into view, with some of those above it.
    pub fn look_at(&self, stretch: Range<usize>, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            let caret = state.cursor();
            let is_in = stretch.contains(&caret) && !state.is_composing();
            if !is_in {
                state.set_selected_range(stretch.start..stretch.start, cx);
            }
            let row = state.text().offset_to_point(stretch.start).row;
            if state.visible_row_range().is_some_and(|rows| rows.contains(&row)) {
                return;
            }
            let Some(line) = state.line_height() else { return };
            let height = state.input_bounds().size.height;
            let y = f64::from(f32::from(line)) * row as f64 - f64::from(f32::from(height)) / 3.;
            state.set_scroll_y_f64(-y.max(0.), cx);
        });
    }
}

impl Render for ResultField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let accessibility =
            InputAccessibility::new(Some(Role::MultilineTextInput)).with_label(Some(self.label.clone()));
        self.state.update(cx, |state, _| {
            state.set_accessibility(accessibility);
            state.set_editor_paddings(Edges { top: px(4.), right: px(0.), bottom: px(4.), left: px(0.) });
        });
        let undo = |event: fn() -> ResultEvent| {
            cx.listener(move |this, _: &(), _, cx| {
                // Nothing is undone in the middle of a character.
                if !this.is_composing(cx) {
                    cx.emit(event());
                }
                cx.stop_propagation();
            })
        };
        let (undo, redo) = (undo(|| ResultEvent::Undo), undo(|| ResultEvent::Redo));
        mono(div(), cx)
            .key_context(RESULT)
            .capture_action(move |_: &Undo, window, cx| undo(&(), window, cx))
            .capture_action(move |_: &Redo, window, cx| redo(&(), window, cx))
            // Each place would be undone by itself.
            .capture_action(|_: &AddCursorAbove, _, cx| cx.stop_propagation())
            .capture_action(|_: &AddCursorBelow, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(ResultEvent::Leave)))
            .on_action(cx.listener(|this, _: &OpenMenu, window, cx| {
                crate::ui::open_edit_menu(&this.state, window, cx);
            }))
            .size_full()
            .min_w_0()
            .bg(tokens.bg)
            .text_color(tokens.fg)
            .text_size(px(12.))
            .line_height(relative(1.5))
            .child(Editor::new(&self.state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_found_between_characters() {
        let of = |old: &str, new: &str| {
            let (range, with) = difference(&Rope::from(old), new)?;
            Some((range, with.to_owned()))
        };
        assert_eq!(of("one\ntwo\n", "one\ntwo\n"), None);
        assert_eq!(of("one\n\ntwo\n", "one\nx\ntwo\n"), Some((4..4, "x".into())));
        assert_eq!(of("aaa", "aa"), Some((2..3, String::new())));
        // The same first and last bytes.
        assert_eq!(of("字", "孚"), Some((0..3, "孚".into())));
        assert_eq!(of("", "a"), Some((0..0, "a".into())));
        assert_eq!(of("é", "è"), Some((0..2, "è".into())));
    }

    #[test]
    fn tab_writes_what_the_file_has() {
        let of = |text: &str| (tab_of(text).tab_size, tab_of(text).hard_tabs);
        assert_eq!(of("a\n\tb\n"), (4, true));
        assert_eq!(of("a\n  b\n    c\n"), (2, false));
        assert_eq!(of(" * a\n"), (4, false));
    }
}
