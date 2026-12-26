//! Ctrl+F: finds commits by their message, author, labels or the beginning of
//! their id, in all that is read of the history.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    div, prelude::*, px, Context, Entity, Focusable as _, KeyDownEvent, Role, Subscription, Task, Window,
};
use gpui_base::input::InputEvent;
use gpui_base::TestSupportExt as _;
use gud_graph::geometry::ROW_HEIGHT;
use gud_graph::GraphModel;

use super::{GraphView, Row};
use crate::texts::{words, Translate as _};
use crate::theme::tokens;
use crate::ui::{FieldEvent, IconButton, IconName, Live, TextField};

/// Once typing pauses for this long the list goes to the nearest one.
const PAUSE: Duration = Duration::from_millis(150);

// ---- what is found ----

/// What somebody looks for.
struct Wanted {
    text: String,
    is_ascii: bool,
}

impl Wanted {
    fn new(typed: &str) -> Option<Self> {
        let text = typed.trim().to_lowercase();
        (!text.is_empty()).then(|| Self { is_ascii: text.is_ascii(), text })
    }

    /// Whether it is somewhere in there, in whatever case.
    fn is_in(&self, text: &str) -> bool {
        if !text.is_ascii() {
            return text.to_lowercase().contains(&self.text);
        }
        // Nearly every text. Nothing has to be copied for it.
        let wanted = self.text.as_bytes();
        let Some((&first, rest)) = wanted.split_first().filter(|_| self.is_ascii) else { return false };
        let text = text.as_bytes();
        let starts = text.len().saturating_sub(rest.len());
        text.iter().take(starts).enumerate().any(|(at, letter)| {
            letter.to_ascii_lowercase() == first
                && text.get(at + 1..at + 1 + rest.len()).is_some_and(|after| after.eq_ignore_ascii_case(rest))
        })
    }

    fn is_start_of(&self, oid: &[u8]) -> bool {
        let digits = self.text.as_bytes();
        let digit = |at: usize| {
            let byte = oid.get(at / 2)?;
            char::from_digit(u32::from(if at.is_multiple_of(2) { byte >> 4 } else { byte & 15 }), 16)
        };
        digits.iter().enumerate().all(|(at, wanted)| digit(at) == Some(char::from(*wanted)))
    }
}

/// The rows of all commits that fit, from the top. None when `stop` says that
/// nobody wants to know any more.
fn matches(model: &GraphModel, typed: &str, stop: &AtomicBool) -> Option<Vec<u32>> {
    let Some(wanted) = Wanted::new(typed) else { return Some(Vec::new()) };
    // There are far fewer people than commits.
    let mut authors: Vec<Option<bool>> = Vec::new();
    let mut found = Vec::new();
    for row in 0..model.len() {
        if row % 1024 == 0 && stop.load(Ordering::Relaxed) {
            return None;
        }
        let Some(commit) = model.commit(row) else { continue };
        let author = commit.author_id as usize;
        if authors.len() <= author {
            authors.resize(author + 1, None);
        }
        let mut is_by = || match authors.get_mut(author) {
            Some(known) => *known.get_or_insert_with(|| wanted.is_in(&commit.author.name)),
            None => false,
        };
        let is_label = || {
            let mut refs = model.refs(row).into_iter().flat_map(|refs| refs.all());
            refs.any(|r| wanted.is_in(&r.name))
        };
        if wanted.is_in(commit.subject) || is_by() || wanted.is_start_of(commit.oid.as_bytes()) || is_label()
        {
            found.push(row);
        }
    }
    Some(found)
}

/// Whether the rows of a history are the same commits in a later one, of which
/// more may have been read.
fn is_continued(before: &GraphModel, now: &GraphModel) -> bool {
    let is_same = |row: u32| before.oid(row) == now.oid(row);
    before.len() <= now.len() && is_same(0) && is_same(before.len().saturating_sub(1))
}

/// Where to go from the selected commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    /// To the next one, or nowhere when it is one already.
    Here,
    Down,
    Up,
}

/// The one to go to; after the last comes the first.
fn next(found: &[u32], selected: Option<u32>, go: Go) -> Option<u32> {
    let from = |row: Option<u32>| row.map_or(0, |row| found.partition_point(|&other| other < row));
    match go {
        Go::Here => found.get(from(selected)).or(found.first()),
        Go::Down => found.get(from(selected.map(|row| row + 1))).or(found.first()),
        Go::Up => from(selected).checked_sub(1).and_then(|at| found.get(at)).or(found.last()),
    }
    .copied()
}

// ---- the box ----

/// Ends a search when nobody waits for it any more.
struct Search {
    stop: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct Find {
    pub field: Entity<TextField>,
    typed: String,
    found: Vec<u32>,
    /// The number of the model where they were found. None before that.
    found_in: Option<u64>,
    /// They are still the same commits in the model that is shown.
    is_right: bool,
    search: Option<Search>,
    /// What to do as soon as it is known where they are.
    go: Option<Go>,
    pause: Option<Task<()>>,
    _changes: [Subscription; 2],
}

impl Find {
    /// What the box says about what was found.
    fn hint(&self, selected: Option<Row>, cx: &Context<GraphView>) -> String {
        if self.typed.is_empty() || self.found_in.is_none() {
            return String::new();
        }
        if self.found.is_empty() {
            return cx.t("tabs.commits.findNone").to_string();
        }
        let at = match selected {
            Some(Row::Commit(row)) => self.found.binary_search(&row).ok(),
            _ => None,
        };
        let at = at.map_or_else(|| "–".to_owned(), |at| (at + 1).to_string());
        format!("{at}/{}", self.found.len())
    }
}

impl GraphView {
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let label = words(|cx| cx.t("tabs.commits.findPlaceholder"));
            let field = cx.new(|cx| TextField::new(label.clone(), window, cx).placeholder(label, window, cx));
            // The field itself does not tell Enter from Shift+Enter.
            let state = field.read(cx).state().clone();
            let changes = [
                cx.subscribe(&field, |this, field, event, cx| {
                    if matches!(event, FieldEvent::Change) {
                        let typed = field.read(cx).text(cx).trim().to_owned();
                        this.look_for(typed, cx);
                    }
                }),
                cx.subscribe(&state, |this, state, event, cx| match event {
                    // While something is composed it ends only that.
                    InputEvent::PressEnter { shift, .. } if !state.read(cx).is_composing() => {
                        this.go_to(if *shift { Go::Up } else { Go::Down }, cx);
                    }
                    _ => {}
                }),
            ];
            self.find = Some(Find {
                field,
                typed: String::new(),
                found: Vec::new(),
                found_in: None,
                is_right: false,
                search: None,
                go: None,
                pause: None,
                _changes: changes,
            });
            cx.notify();
        }
        if let Some(find) = &self.find {
            let field = find.field.clone();
            field.focus_handle(cx).focus(window, cx);
            field.update(cx, |field, cx| field.select_all(window, cx));
        }
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn look_for(&mut self, typed: String, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut().filter(|find| find.typed != typed) else { return };
        (find.found_in, find.search, find.go) = (None, None, None);
        find.found.clear();
        find.pause = (!typed.is_empty()).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let _ = this.update(cx, |this, cx| this.go_to(Go::Here, cx));
            })
        });
        find.typed = typed;
        self.search(cx);
        cx.notify();
    }

    /// There is another history: looks through it again.
    pub(super) fn search_again(&mut self, before: &GraphModel, cx: &mut Context<Self>) {
        if let Some(find) = &mut self.find {
            find.is_right &= is_continued(before, &self.shown.model);
            self.search(cx);
        }
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let model = self.shown.model.clone();
        let Some(find) = &mut self.find else { return };
        // One that runs is not stopped: while a long history is read there is
        // another one all the time, and nothing would ever be found.
        if find.typed.is_empty() || find.search.is_some() || find.found_in == Some(model.revision) {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (typed, stopped, searched) = (find.typed.clone(), stop.clone(), model.clone());
        let found = cx.background_executor().spawn(async move { matches(&searched, &typed, &stopped) });
        let task = cx.spawn(async move |this, cx| {
            let Some(found) = found.await else { return };
            let _ = this.update(cx, |this, cx| this.was_found(found, &model, cx));
        });
        find.search = Some(Search { stop, _task: task });
    }

    fn was_found(&mut self, found: Vec<u32>, searched: &GraphModel, cx: &mut Context<Self>) {
        // Rows of another history could be other commits.
        let is_right = is_continued(searched, &self.shown.model);
        let Some(find) = &mut self.find else { return };
        find.search = None;
        if is_right {
            (find.found, find.found_in, find.is_right) = (found, Some(searched.revision), true);
            cx.notify();
        }
        self.search(cx);
        if let Some(go) = self.find.as_mut().filter(|_| is_right).and_then(|find| find.go.take()) {
            self.go_to(go, cx);
        }
    }

    pub(super) fn go_to(&mut self, go: Go, cx: &mut Context<Self>) {
        let selected = match self.selected {
            Some(Row::Commit(row)) => Some(row),
            _ => None,
        };
        let Some(find) = &mut self.find else { return };
        if go != Go::Here {
            find.pause = None;
        }
        if find.found_in.is_none() || !find.is_right {
            find.go = (!find.typed.is_empty()).then_some(go);
            return;
        }
        let Some(row) = next(&find.found, selected, go) else { return };
        if selected != Some(row) {
            self.select(Row::Commit(row), cx);
        }
        let extent = self.frame.extent;
        let top = f64::from(self.shown.index(Row::Commit(row))) * ROW_HEIGHT;
        self.scroll.jump(top - extent.height / 2., extent);
        cx.notify();
    }

    fn find_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let is_composing = self.find.as_ref().is_some_and(|find| find.field.read(cx).is_composing(cx));
        if event.keystroke.key == "escape" && !is_composing {
            self.close_find(window, cx);
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    pub(super) fn find_box(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let find = self.find.as_ref()?;
        let tokens = tokens(cx);
        let hint = find.hint(self.selected, cx);
        let button = |id: &'static str, icon, label, go| {
            IconButton::new(id, icon, label)
                .on_click(cx.listener(move |this: &mut Self, _, _, cx| this.go_to(go, cx)))
        };
        let up = button("find-previous", IconName::Up, cx.t("tabs.commits.findPrevious"), Go::Up);
        let down = button("find-next", IconName::Down, cx.t("tabs.commits.findNext"), Go::Down);
        let close = IconButton::new("find-close", IconName::Cross, cx.t("common.close"))
            .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx)));
        let told = div().id("find-hint").test_support().role(Role::Status).aria_label(hint.clone());
        let found = told
            .min_w(px(48.))
            .flex()
            .justify_end()
            .whitespace_nowrap()
            .text_size(tokens.text_sm)
            .text_color(tokens.fg_dim)
            .child(hint);
        let content = div()
            .id("graph-find")
            .role(Role::Search)
            .aria_label(cx.t("shortcuts.find"))
            .capture_key_down(cx.listener(Self::find_key))
            .occlude()
            .cursor_default()
            .absolute()
            .top(px(34.))
            .right(px(18.))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(6.))
            .bg(tokens.bg_alt)
            .border_1()
            .border_color(tokens.border)
            .rounded(tokens.radius_md)
            .shadow(tokens.shadow_menu.boxes())
            .child(div().w(px(230.)).child(find.field.clone()))
            .child(Live::polite(found))
            .child(up)
            .child(down)
            .child(close);
        Some(content)
    }
}

#[cfg(test)]
mod tests {
    use gud_graph::model::RefKind;

    use super::super::made_up::history;
    use super::*;

    fn found(model: &GraphModel, typed: &str) -> Vec<u32> {
        matches(model, typed, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn message_author_label_and_id_are_searched_in_any_case() {
        let model = history(&[
            ("Fix the Wheel", "Ada", &[]),
            ("Größe ÄNDERN", "Bo", &[(RefKind::Branch, "topic/Wheel-2")]),
            ("Last", "Wheeler", &[(RefKind::Tag, "v1")]),
        ]);
        assert_eq!(found(&model, " wheel "), [0, 1, 2]);
        assert_eq!(found(&model, "WHEEL-"), [1]);
        assert_eq!(found(&model, "ändern"), [1]);
        assert_eq!(found(&model, "größe"), [1]);
        assert_eq!(found(&model, "00000003"), [2], "the beginning of an id");
        assert_eq!(found(&model, "3"), [0u32; 0], "but not its middle");
        assert_eq!(found(&model, "l"), [0, 1, 2]);
        assert_eq!(found(&model, "a longer text than there is anywhere"), [0u32; 0]);
        assert_eq!(found(&model, "  "), [0u32; 0]);
        assert_eq!(matches(&model, "wheel", &AtomicBool::new(true)), None);
    }

    #[test]
    fn it_goes_round() {
        let found = [2, 5, 9];
        for (selected, here, down, up) in [
            (None, 2, 2, 9),
            (Some(0), 2, 2, 9),
            (Some(2), 2, 5, 9),
            (Some(3), 5, 5, 2),
            (Some(9), 9, 2, 5),
            (Some(20), 2, 2, 9),
        ] {
            let go = |go| next(&found, selected, go);
            assert_eq!((go(Go::Here), go(Go::Down), go(Go::Up)), (Some(here), Some(down), Some(up)));
        }
        assert_eq!(next(&[], Some(3), Go::Down), None);
    }
}
