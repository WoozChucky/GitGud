//! Solving the conflicts of a file. It takes the place of the graph, as a file
//! that is open does.
//!
//! `gud_merge` knows what the file is and Git has divided it. `solving` holds
//! that together with the field for the `result`, whose colours come from
//! `paint`; `sides` shows ours and theirs; `session` keeps what is not saved;
//! `suggest` asks the AI.
//! Here is what goes to Git and comes back.

mod bar;
mod colours;
mod paint;
pub mod result;
mod session;
mod sides;
pub mod solving;
mod suggest;

use std::sync::Arc;

use gpui::{
    actions, div, prelude::*, px, relative, App, Context, Entity, FocusHandle, Focusable, KeyBinding, Role,
    SharedString, Subscription, Task, Window,
};
use gpui_base::TestSupportExt as _;
use gud_git::ops::conflicts::ConflictFile;
use gud_git::ops::{MergeText, NotAsText};
use gud_merge::{Left, Merge, Side, Step};
use gud_ui_core::{t, Label, Question, Save as Remember};

pub use self::session::may_end;
pub(crate) use self::session::{follow_conflicts, forget_profile, is_unsaved, unsaved_in, unseen};
use self::session::{Key, Read, Session};
use self::sides::{Both, Sheet};
pub(crate) use self::suggest::is_unseen;
use crate::app::{flow, AppModel, RepoState};
use crate::changes;
use crate::memory;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{Button, ButtonKind, EmptyState, IconName, PaneSize, PaneSizeEvent, Spinner, Splitter};

actions!(merge, [Save, Next, Previous]);

const KEYS: &str = "Merge";
const SHARE: &str = "gg.split.merge";

/// Before the first window: the keys of this folder.
pub fn init(cx: &mut App) {
    result::init(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-s", Save, Some(KEYS)),
        KeyBinding::new("f7", Next, Some(KEYS)),
        KeyBinding::new("shift-f7", Previous, Some(KEYS)),
    ]);
}

/// The file whose conflicts are being solved. While there is one, the
/// repository shows a [`MergeView`].
pub fn file(repo: &RepoState) -> Option<&str> {
    repo.solving()
}

/// Shows the file in conflict in the middle, with what was done to it before.
pub fn open(repo: &Entity<RepoState>, file: &str, cx: &mut App) {
    repo.update(cx, |repo, cx| repo.solve(Some(file.to_owned()), cx));
}

enum Stage {
    Reading,
    Failed(SharedString),
    /// Only whole sides can be taken, and other tools.
    NotAsText(NotAsText),
    Open {
        session: Entity<Session>,
        _changes: [Subscription; 2],
    },
    /// Solved, and this one is still in conflict.
    Solved(String),
}

pub struct MergeView {
    repo: Entity<RepoState>,
    file: String,
    key: Key,
    stage: Stage,
    /// The conflicts that were looked at last.
    conflicts: Arc<Vec<ConflictFile>>,
    share: Entity<PaneSize>,
    focus: FocusHandle,
    /// Of the button that opens the next file.
    next: FocusHandle,
    /// It is new, and the keyboard goes into it.
    is_new: bool,
    /// While the AI works on it.
    asking: Option<suggest::Asking>,
    _reading: Task<()>,
    _changes: [Subscription; 3],
}

impl Focusable for MergeView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.stage {
            Stage::Open { session, .. } => session.read(cx).sides.focus_handle(cx),
            Stage::Solved(_) => self.next.clone(),
            _ => self.focus.clone(),
        }
    }
}

impl MergeView {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let file = repo.read(cx).solving().unwrap_or_default().to_owned();
        let key = Key::new(repo.read(cx), &file);
        let remembered = memory::get(SHARE, cx).and_then(|size| size.as_f64()).map(|size| size as f32);
        let share = cx.new(|_| PaneSize::new(crate::ui::Side::Top, remembered, 55., 15., 85.));
        let changes = [
            cx.observe_in(repo, window, |this, _, window, cx| this.follow(window, cx)),
            cx.subscribe(&share, |_, _, PaneSizeEvent(size), cx| {
                memory::set(Remember { key: SHARE.to_owned(), value: serde_json::json!(size) }, cx);
            }),
            cx.on_release(|this, cx| {
                // Nothing was done, so there is nothing to keep.
                let of = session::get(&this.key, cx);
                if of.is_some_and(|session| !session.read(cx).is_unsaved(cx) && !session.read(cx).is_saving) {
                    session::forget(&this.key, cx);
                }
            }),
        ];
        let mut this = Self {
            repo: repo.clone(),
            file,
            stage: Stage::Reading,
            conflicts: repo.read(cx).data().conflicts.clone(),
            share,
            focus: cx.focus_handle(),
            next: cx.focus_handle(),
            is_new: true,
            asking: None,
            key,
            _reading: Task::ready(()),
            _changes: changes,
        };
        match session::get(&this.key, cx) {
            Some(session) => {
                this.show(session, window, cx);
                this.conflicts = Arc::default();
                this.follow(window, cx);
            }
            None => this.read(false, window, cx),
        }
        this
    }

    // ---- reading ----

    /// With `again`, Git divides the versions anew, and what was done goes. That
    /// was agreed to, so nothing more can be done to it until they are there.
    fn read(&mut self, again: bool, window: &mut Window, cx: &mut Context<Self>) {
        if again {
            self.stage = Stage::Reading;
            self.is_new = true;
            self.stop_asking(cx);
            cx.notify();
        }
        let (path, file) = (self.repo.read(cx).path().to_owned(), self.file.clone());
        let answer = self.repo.read(cx).bridge().core().run(move |core| async move {
            Ok(match core.repo_to_merge(path, file, again).await? {
                MergeText::NotAsText(reason) => Err(reason),
                MergeText::Text(text) => {
                    let text = *text;
                    let merge = Merge::read(&text.marked, text.marker);
                    let merge = merge.map_err(|error| format!("{error:?}"))?;
                    let merge = merge.with_last(text.ours_last.as_deref(), text.theirs_last.as_deref());
                    let names = Both { ours: text.ours, theirs: text.theirs };
                    let sheet = Sheet::new(&merge);
                    Ok(Read {
                        merge,
                        sheet,
                        from: text.from,
                        names,
                        kind: text.kind,
                        stages: text.stages,
                        is_wanted: again,
                    })
                }
            })
        });
        self._reading = cx.spawn_in(window, async move |this, cx| {
            let answer: Result<Result<Read, NotAsText>, String> = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let is_wanted = again && !matches!(answer, Ok(Err(NotAsText::NoConflict)));
                if !is_wanted && this.keep_work(window, cx) {
                    return;
                }
                match answer {
                    Ok(Ok(read)) => {
                        let file = this.file.clone();
                        let session = cx.new(|cx| Session::new(&file, read, window, cx));
                        session::keep(this.key.clone(), session.clone(), cx);
                        this.show(session, window, cx);
                    }
                    // It was solved between the list and the click.
                    Ok(Err(NotAsText::NoConflict)) if !this.is_in_conflict() => this.leave(cx),
                    Ok(Err(reason)) => this.stage = Stage::NotAsText(reason),
                    Err(error) => this.stage = Stage::Failed(error.into()),
                }
                cx.notify();
            });
        });
    }

    /// Whether something was done meanwhile, or before, that is in no file. Then
    /// that stays, with what is to be known about the file.
    fn keep_work(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let session = session::get(&self.key, cx);
        let is_work =
            |session: &Entity<Session>| session.read(cx).is_unsaved(cx) || session.read(cx).is_saving;
        let Some(session) = session.filter(is_work) else { return false };
        if self.session() != Some(&session) {
            self.show(session, window, cx);
        }
        self.follow_file(window, cx);
        true
    }

    fn show(&mut self, session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) {
        let solving = session.read(cx).solving.clone();
        let changes = [
            cx.observe(&solving, |this, _, cx| {
                this.follow_asking(cx);
                cx.notify();
            }),
            cx.subscribe_in(&solving, window, |this, _, event, window, cx| match event {
                solving::SolvingEvent::Leave => {
                    let sides = this.focus_handle(cx);
                    sides.focus(window, cx);
                }
            }),
        ];
        self.stage = Stage::Open { session, _changes: changes };
        self.follow_asking(cx);
        cx.notify();
    }

    fn session(&self) -> Option<&Entity<Session>> {
        match &self.stage {
            Stage::Open { session, .. } => Some(session),
            _ => None,
        }
    }

    fn is_in_conflict(&self) -> bool {
        self.conflicts.iter().any(|file| file.path == self.file)
    }

    /// Something in the repository has changed, here or elsewhere.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conflicts = self.repo.read(cx).data().conflicts.clone();
        if Arc::ptr_eq(&conflicts, &self.conflicts) {
            return;
        }
        let of = |all: &[ConflictFile]| {
            all.iter().find(|file| file.path == self.file).map(|file| file.stages.clone())
        };
        let (before, now) = (of(&self.conflicts), of(&conflicts));
        self.conflicts = conflicts;
        cx.notify();
        match self.stage {
            // It is in conflict once more.
            Stage::Solved(_) if now.is_some() && now != before => self.read(false, window, cx),
            // The panel can have solved the one that is offered.
            Stage::Solved(_) => self.offer_next(cx),
            _ => self.follow_file(window, cx),
        }
        self.follow_asking(cx);
    }

    fn follow_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.conflicts.iter().find(|file| file.path == self.file).cloned();
        let Some(session) = self.session().cloned() else {
            match (&self.stage, now) {
                (Stage::Failed(_) | Stage::NotAsText(_), Some(_)) => self.read(false, window, cx),
                (Stage::Failed(_) | Stage::NotAsText(_), None) => self.leave(cx),
                _ => {}
            }
            return;
        };
        if session.read(cx).is_saving {
            return; // whoever saves it knows what comes of it
        }
        let is_unsaved = session.read(cx).is_unsaved(cx);
        match now {
            None if is_unsaved => session.update(cx, |session, _| session.is_gone = true),
            None => self.leave(cx),
            // Another conflict of the same file, as in the next commit of a rebase.
            Some(file) if file.stages != session.read(cx).stages => match is_unsaved {
                true => session.update(cx, |session, _| session.is_gone = true),
                false => self.read(false, window, cx),
            },
            // It cannot be read now. That says nothing about what is in it.
            Some(file) if file.error.is_some() => {}
            Some(file) => {
                let is_same = file.worktree == session.read(cx).seen;
                if !is_same && !is_unsaved {
                    return self.read(false, window, cx);
                }
                session.update(cx, |session, _| {
                    session.is_gone = false;
                    if !is_same {
                        session.is_changed = !session.known.contains(&file.worktree);
                        session.seen = file.worktree;
                    }
                });
            }
        }
    }

    // ---- what the buttons do ----

    fn solving(&self, cx: &App) -> Option<Entity<solving::Solving>> {
        self.session().map(|session| session.read(cx).solving.clone())
    }

    fn step(&mut self, step: Step, cx: &mut Context<Self>) {
        if let Some(solving) = self.solving(cx) {
            solving.update(cx, |solving, cx| solving.step(step, cx));
        }
    }

    fn take_all(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(solving) = self.solving(cx) {
            solving.update(cx, |solving, cx| {
                solving.change(false, window, cx, |merge| {
                    merge.take_all(side);
                });
            });
        }
    }

    /// About the conflict that is looked at.
    fn decide(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        decide: impl FnOnce(&mut Merge, usize) + 'static,
    ) {
        if let Some(solving) = self.solving(cx) {
            solving.update(cx, |solving, cx| {
                if let Some(current) = solving.current() {
                    solving.pick(current, window, cx, |merge| decide(merge, current));
                }
            });
        }
    }

    /// Writes the file. With `resolve` that ends the conflict, which is only
    /// possible when nothing is open any more.
    fn save(&mut self, resolve: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session().cloned() else { return };
        if session.read(cx).is_saving {
            return;
        }
        let solving = session.read(cx).solving.clone();
        let (content, left, changes, unseen) = solving.update(cx, |solving, cx| {
            let content = solving.file(window, cx);
            (content, solving.merge().left(), solving.changes(), solving.unseen())
        });
        if resolve && matches!(left, Left::Open(_)) {
            return;
        }
        session.update(cx, |session, _| session.is_saving = true);
        cx.notify();
        let (this, file, key) = (cx.weak_entity(), self.file.clone(), self.key.clone());
        let (known, stages) = (session.read(cx).known.clone(), session.read(cx).stages.clone());
        let handle = window.window_handle();
        flow::start(&self.repo, window, cx, async move |flow| {
            let ask = |yes| suggest::is_unseen(&file, unseen, yes);
            let mut is_wanted = !resolve || unseen == 0 || flow.ask(ask(t("merge.saveAndResolve"))).await;
            if let (Left::Markers { line }, true) = (left, is_wanted && resolve) {
                is_wanted = flow.ask(has_markers(&file, line)).await;
            }
            if !is_wanted {
                // The button cannot be pressed meanwhile, so the keyboard has left it.
                flow.with(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.focus_handle(cx).focus(window, cx));
                    });
                });
            }
            let strategy = if resolve { "manual" } else { "keep" };
            let saved = match is_wanted {
                true => {
                    changes::replace(flow, &file, Some(&stages), &known, strategy, Some(content.clone()))
                        .await
                }
                false => None,
            };
            let is_saved = saved == Some(true);
            let is_over = flow.with(|cx| {
                let is_over = session.update(cx, |session, cx| {
                    session.is_saving = false;
                    if saved.is_some() {
                        // It may be written although Git then failed.
                        session.known.push(Some(content.clone()));
                    }
                    if is_saved {
                        session.seen = Some(content);
                        session.has_saved(changes);
                    }
                    cx.notify();
                    is_saved && resolve && !session.is_unsaved(cx)
                });
                if is_saved && !resolve {
                    session::has_written(&key, &session, unseen, cx);
                }
                if is_over {
                    session::forget(&key, cx);
                }
                let _ = this.update(cx, |this, cx| {
                    this.conflicts = this.repo.read(cx).data().conflicts.clone();
                    if is_over {
                        this.has_solved(cx);
                    } else if is_saved && resolve {
                        // Something was typed while Git worked.
                        session.update(cx, |session, _| session.is_gone = true);
                    }
                    cx.notify();
                });
                is_over
            });
            match (is_saved, is_over) {
                (true, true) => flow.tell(t("merge.solved").with("path", &file)),
                (true, false) => flow.tell(t("merge.saved").with("path", &file)),
                _ => {}
            }
        });
    }

    /// The button that was pressed is gone, so the keyboard goes to the next one.
    fn has_solved(&mut self, cx: &mut Context<Self>) {
        self.offer_next(cx);
        self.is_new = matches!(self.stage, Stage::Solved(_));
    }

    fn offer_next(&mut self, cx: &mut Context<Self>) {
        let is_offered =
            |file: &&ConflictFile| matches!(&self.stage, Stage::Solved(next) if *next == file.path);
        let mut others = self.conflicts.iter().filter(|file| file.path != self.file);
        match others.clone().find(is_offered).or_else(|| others.next()) {
            Some(next) => self.stage = Stage::Solved(next.path.clone()),
            None => self.leave(cx),
        }
    }

    /// The history is there again.
    fn leave(&mut self, cx: &mut Context<Self>) {
        let (repo, file) = (self.repo.clone(), self.file.clone());
        cx.defer(move |cx| {
            repo.update(cx, |repo, cx| {
                if repo.solving() == Some(file.as_str()) {
                    repo.solve(None, cx);
                }
            });
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session().cloned().filter(|session| session.read(cx).is_unsaved(cx));
        let Some(session) = session else { return self.leave(cx) };
        // What was done and undone again is no work.
        let solving = session.read(cx).solving.clone();
        let content = solving.update(cx, |solving, cx| solving.file(window, cx));
        if session.read(cx).seen.as_ref() == Some(&content) {
            session::forget(&self.key, cx);
            return self.leave(cx);
        }
        let (this, key, file) = (cx.weak_entity(), self.key.clone(), self.file.clone());
        flow::start(&self.repo, window, cx, async move |flow| {
            let question = Question {
                title: t("merge.closeTitle"),
                message: t("merge.closeHint").with("path", file),
                yes: Some(t("merge.closeAll")),
                danger: true,
            };
            if flow.ask(question).await {
                flow.with(|cx| {
                    session::forget(&key, cx);
                    let _ = this.update(cx, |this, cx| this.leave(cx));
                });
            }
        });
    }

    fn start_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (this, file) = (cx.weak_entity(), self.file.clone());
        let handle = window.window_handle();
        flow::start(&self.repo, window, cx, async move |flow| {
            let question = Question {
                title: t("merge.againTitle"),
                message: t("merge.againHint").with("path", file),
                yes: Some(t("merge.again")),
                danger: true,
            };
            if flow.ask(question).await {
                flow.with(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.read(true, window, cx));
                    });
                });
            }
        });
    }

    /// Takes a whole side for the file, whatever is in it.
    fn take_side(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self.conflicts.iter().find(|file| file.path == self.file);
        let seen = seen.map(|file| file.worktree.clone());
        let strategy = if side == Side::Ours { "ours" } else { "theirs" };
        let (this, file) = (cx.weak_entity(), self.file.clone());
        flow::start(&self.repo, window, cx, async move |flow| {
            let known: Vec<_> = seen.into_iter().collect();
            let is_solved = changes::replace(flow, &file, None, &known, strategy, None).await == Some(true);
            flow.with(|cx| {
                let _ = this.update(cx, |this, cx| {
                    this.conflicts = this.repo.read(cx).data().conflicts.clone();
                    if is_solved {
                        // Left over when "Start again" found that it is no text.
                        session::forget(&this.key, cx);
                        this.has_solved(cx);
                    }
                    cx.notify();
                });
            });
        });
    }

    fn reason(reason: &NotAsText) -> Label {
        match reason {
            NotAsText::Binary => t("merge.reasons.binary"),
            NotAsText::Encoding => t("merge.reasons.encoding"),
            NotAsText::Filter(name) => t("merge.reasons.filter").with("name", name),
            NotAsText::TooLarge => t("merge.reasons.tooLarge"),
            NotAsText::NotBoth => t("merge.reasons.notBoth"),
            NotAsText::Link => t("merge.reasons.link"),
            NotAsText::Submodule => t("merge.reasons.submodule"),
            NotAsText::NoConflict => t("merge.reasons.noConflict"),
        }
    }

    fn not_as_text(&self, reason: &NotAsText, cx: &mut Context<Self>) -> impl IntoElement {
        let file = self.conflicts.iter().find(|file| file.path == self.file);
        let (has_ours, has_theirs) = file.map_or((false, false), |file| (file.has_ours, file.has_theirs));
        let (repo, path) = (self.repo.clone(), self.file.clone());
        let is_busy = self.repo.read(cx).operations().is_any();
        let take = |side| {
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                this.take_side(side, window, cx);
            })
        };
        let buttons = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(8.))
            .child(
                Button::new("ours", cx.t("merge.takeOurs"))
                    .tooltip(cx.t("tabs.changes.oursTitle"))
                    .disabled(!has_ours || is_busy)
                    .on_click(take(Side::Ours)),
            )
            .child(
                Button::new("theirs", cx.t("merge.takeTheirs"))
                    .tooltip(cx.t("tabs.changes.theirsTitle"))
                    .disabled(!has_theirs || is_busy)
                    .on_click(take(Side::Theirs)),
            )
            .child(
                Button::new("tool", cx.t("tabs.changes.openInTool"))
                    .tooltip(cx.t("tabs.changes.openInToolTitle"))
                    .on_click(move |_, window, cx| changes::open_tool(&repo, &path, window, cx)),
            );
        let title = cx.t("merge.notAsText");
        let hint = Self::reason(reason).text(&texts(cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(EmptyState::new(IconName::Diff, title).hint(hint))
            .child(buttons)
    }

    fn solved(&self, next: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let title = t("merge.solved").with("path", &self.file).text(&texts(cx));
        let left = t("tabs.changes.conflictsLeft").with("n", self.conflicts.len()).text(&texts(cx));
        let label = t("merge.nextFile").with("path", next).text(&texts(cx));
        let (repo, path) = (self.repo.clone(), next.to_owned());
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(EmptyState::new(IconName::Check, title).hint(left))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        Button::new("next-file", label)
                            .kind(ButtonKind::Primary)
                            .track_focus(&self.next)
                            .on_click(move |_, _, cx| open(&repo, &path, cx)),
                    )
                    .child(
                        Button::new("back", cx.t("common.close"))
                            .on_click(cx.listener(|this, _, _, cx| this.leave(cx))),
                    ),
            )
    }

    fn open_part(&self, session: &Entity<Session>, cx: &mut Context<Self>) -> impl IntoElement {
        let (sides, field) = {
            let session = session.read(cx);
            (session.sides.clone(), session.solving.read(cx).field().clone())
        };
        let said = self.said(&session.read(cx).solving.clone(), cx);
        let share = self.share.read(cx).size() / 100.;
        let border = tokens(cx).border;
        div().size_full().flex().flex_col().children(self.notice(session, cx)).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(PaneSize::measure_whole(&self.share))
                .child(
                    div()
                        .relative()
                        .flex_grow(0.)
                        .flex_shrink(1.)
                        .flex_basis(relative(share))
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(PaneSize::measure(&self.share))
                        .child(self.names(session, cx))
                        .child(div().flex_1().min_h_0().child(sides)),
                )
                .child(Splitter::new("share", cx.t("merge.resize"), &self.share))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .border_t_1()
                        .border_color(border)
                        .child(self.result_head(session, cx))
                        .children(said)
                        .child(div().flex_1().min_h_0().child(field)),
                ),
        )
    }
}

/// The text has a line that looks like one of Git's, and nothing is open.
fn has_markers(path: &str, line: u32) -> Question {
    Question {
        title: t("merge.markersTitle"),
        message: t("merge.markersHint").with("path", path).with("line", line),
        yes: Some(t("merge.saveAndResolve")),
        danger: true,
    }
}

impl Render for MergeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_new && !matches!(self.stage, Stage::Reading) {
            self.is_new = false;
            let is_in_front = AppModel::get(cx).read(cx).front() == Some(&self.repo);
            if is_in_front && !crate::overlay::is_open(cx) {
                let focus = self.focus_handle(cx);
                window.defer(cx, move |window, cx| focus.focus(window, cx));
            }
        }
        let content = match &self.stage {
            Stage::Reading => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(9.))
                .text_color(tokens(cx).fg_dim)
                .child(Spinner::new("reading"))
                .child(cx.t("common.loading"))
                .into_any_element(),
            Stage::Failed(error) => {
                let again = cx.listener(|this, _, window, cx| this.read(false, window, cx));
                EmptyState::new(IconName::Cross, cx.t("empty.loadFailed"))
                    .hint(error.clone())
                    .action("retry", cx.t("repoHeader.refresh"), again)
                    .into_any_element()
            }
            Stage::NotAsText(reason) => {
                let reason = reason.clone();
                self.not_as_text(&reason, cx).into_any_element()
            }
            Stage::Open { session, .. } => {
                let session = session.clone();
                self.open_part(&session, cx).into_any_element()
            }
            Stage::Solved(next) => {
                let next = next.clone();
                self.solved(&next, cx).into_any_element()
            }
        };
        let label = t("merge.title").with("path", &self.file).text(&texts(cx));
        div()
            .id("merge")
            .test_support()
            .role(Role::Group)
            .aria_label(label)
            .key_context(KEYS)
            .when(!matches!(self.stage, Stage::Open { .. }), |this| this.track_focus(&self.focus))
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(false, window, cx)))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.step(Step::Next, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.step(Step::Previous, cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens(cx).bg)
            .child(self.head(cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}
