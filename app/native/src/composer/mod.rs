//! The message of the next commit.
//!
//! The draft in [`crate::app::drafts`] is what counts, one for each
//! repository. The fields show it: what is typed goes there, and what comes
//! from elsewhere, such as the message of the commit to amend, comes back. The
//! box belongs to one repository for good, so a late answer cannot get into the
//! draft of another one.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{div, prelude::*, px, App, Context, Entity, Subscription, Window};
use gpui_base::input::InputEvent;
use gpui_base::TestSupportExt as _;
use gud_git::ops::How;
use gud_git::{StatusReport, Stopped, StoppedKind};
use gud_ui_core::changes::{split, to_stage, Change};
use gud_ui_core::composer::{self, Files};
use gud_ui_core::drafts::CommitDraft;
use gud_ui_core::repo::{head, Failure, Operation};
use gud_ui_core::stopped::{self, Main, Next};
use gud_ui_core::t;

use crate::app::flow::{self, Ended};
use crate::app::{actions, drafts, settings, tell_error, RepoState};
use crate::assist::write_button;
use crate::changes::{says, Compact};
use crate::texts::{texts, words, Translate as _};
use crate::theme::tokens;
use crate::ui::{mono, tooltip, Checkbox, FieldEvent, TextArea, TextField};

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

/// The description grows with its text between these numbers of lines, and
/// scrolls from there on.
const ROWS: (usize, usize) = (3, 10);

pub struct Composer {
    repo: Entity<RepoState>,
    summary: Entity<TextField>,
    description: Entity<TextArea>,
    /// The last status this looked at, what waited then, and how many files there
    /// were to commit.
    status: Option<Arc<StatusReport>>,
    stopped: Option<Arc<Option<Stopped>>>,
    files: Files,
    /// How many lines of the description there is room for.
    rows: usize,
    _changes: Vec<Subscription>,
}

impl Composer {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let summary = cx.new(|cx| {
            let name = words(|cx| cx.t("tabs.changes.commitPlaceholder"));
            TextField::new(name.clone(), window, cx).in_panel().placeholder(name, window, cx)
        });
        let description = cx.new(|cx| {
            let name = words(|cx| cx.t("tabs.changes.descPlaceholder"));
            TextArea::new(name.clone(), window, cx).in_panel().placeholder(name, window, cx).spelled(cx)
        });
        let (line, text) = (summary.read(cx).state().clone(), description.read(cx).state().clone());
        let changes = vec![
            cx.observe(repo, |this, _, cx| this.follow(cx)),
            cx.observe_in(&drafts(cx), window, |this, _, window, cx| this.show(window, cx)),
            cx.subscribe(&summary, |this, field, event, cx| {
                if *event == FieldEvent::Change {
                    let text = plain(&field.read(cx).text(cx));
                    this.edit(|draft| draft.summary = text, cx);
                }
            }),
            // Enter alone must not commit, and the field says the same for
            // both.
            cx.subscribe_in(&line, window, |this, state, event, window, cx| {
                let is_wanted = matches!(event, InputEvent::PressEnter { secondary: true, .. });
                if is_wanted && !state.read(cx).is_composing() {
                    this.submit(window, cx);
                }
            }),
            cx.subscribe_in(&description, window, |this, field, event, window, cx| match event {
                FieldEvent::Change => {
                    let text = plain(&field.read(cx).text(cx));
                    this.edit(|draft| draft.description = text, cx);
                }
                FieldEvent::Submit => this.submit(window, cx),
            }),
            cx.observe(&text, |this, text, cx| {
                let rows = text.read(cx).display_map().wrap_row_count().clamp(ROWS.0, ROWS.1);
                if this.rows != rows {
                    this.rows = rows;
                    cx.notify();
                }
            }),
        ];
        let mut this = Self {
            repo: repo.clone(),
            summary,
            description,
            status: None,
            stopped: None,
            files: Files::default(),
            rows: ROWS.0,
            _changes: changes,
        };
        this.show(window, cx);
        this.follow(cx);
        this
    }

    /// The first line of the message, for a test that types as Windows does.
    pub fn summary(&self) -> &Entity<TextField> {
        &self.summary
    }

    /// The same for the lines below it.
    pub fn description(&self) -> &Entity<TextArea> {
        &self.description
    }

    fn draft<'a>(&self, cx: &'a App) -> &'a CommitDraft {
        drafts(cx).read(cx).get(self.repo.read(cx).path())
    }

    fn edit(&self, change: impl FnOnce(&mut CommitDraft), cx: &mut Context<Self>) {
        let path = self.repo.read(cx).path().to_owned();
        drafts(cx).update(cx, |drafts, cx| drafts.edit(&path, change, cx));
    }

    /// The draft goes into the fields, unless they have it already: the caret
    /// and what can be undone stay as they are.
    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let CommitDraft { summary, description, .. } = self.draft(cx).clone();
        if plain(&self.summary.read(cx).text(cx)) != summary {
            self.summary.update(cx, |field, cx| field.set_text(summary, window, cx));
        }
        if plain(&self.description.read(cx).text(cx)) != plain(&description) {
            self.description.update(cx, |field, cx| field.set_text(description, window, cx));
        }
        cx.notify();
    }

    /// The repository has changed.
    fn follow(&mut self, cx: &mut Context<Self>) {
        // The commit that amending has just made is not another one, and the
        // button keeps what it said. A new box has said nothing yet.
        let is_committing = self.repo.read(cx).is_committing();
        if is_committing && self.status.is_some() {
            return;
        }
        let data = self.repo.read(cx).data();
        let (Some(status), stopped) = (data.status.clone(), data.stopped.clone()) else { return };
        let path = self.repo.read(cx).path().to_owned();
        // What could not be read has not ended.
        if let Some(waits) = stopped.as_deref().filter(|_| !is_committing) {
            let message = waits.as_ref().and_then(stopped::message);
            drafts(cx).update(cx, |drafts, cx| drafts.suggest(&path, message, cx));
        }
        let is_same = |old: &Arc<StatusReport>| Arc::ptr_eq(old, &status);
        if self.status.as_ref().is_some_and(is_same) && self.stopped == stopped {
            return;
        }
        self.files = Files::new(&split(&status), stopped.as_deref().and_then(Option::as_ref));
        self.status = Some(status.clone());
        self.stopped = stopped;
        cx.notify();
        if !is_committing && drafts(cx).read(cx).get(&path).amend {
            let moved = drafts(cx).update(cx, |drafts, cx| {
                drafts.change(cx, |drafts| match drafts.follow_head(&path, &status) {
                    Some(moved) => (moved.save, moved.message_of),
                    None => (None, None),
                })
            });
            if let Some(oid) = moved {
                self.read_message(oid, |drafts, path, _, message| drafts.forget_message(path, message), cx);
            }
        }
    }

    /// Reads the message of a commit and does something with it. It belongs
    /// to the profile that asked, and counts also when the box is gone by then.
    fn read_message(
        &self,
        oid: String,
        then: fn(&mut gud_ui_core::drafts::Drafts, &str, &str, &str) -> Option<gud_ui_core::Save>,
        cx: &mut Context<Self>,
    ) {
        let repo = self.repo.read(cx);
        let (path, bridge) = (repo.path().to_owned(), repo.bridge().clone());
        let ticket = crate::app::AppModel::get(cx).read(cx).ticket();
        let (of, id) = (path.clone(), oid.clone());
        drafts(cx).update(cx, |_, cx| {
            bridge.call(
                ticket,
                |core| async move { core.commit_message(of, id).await },
                move |store: &mut crate::app::DraftStore, message, cx| {
                    // Without it the box stays as it is.
                    let Ok(message) = message else { return };
                    store.change(cx, |drafts| (then(drafts, &path, &oid, &message), ()));
                },
                cx,
            );
        });
    }

    fn amend(&mut self, on: bool, cx: &mut Context<Self>) {
        let path = self.repo.read(cx).path().to_owned();
        let head = self.status.as_ref().and_then(|status| head(status)).map(str::to_owned);
        let reads = drafts(cx)
            .update(cx, |drafts, cx| drafts.change(cx, |drafts| drafts.amend(&path, on, head.as_deref())));
        if let Some(oid) = head.filter(|_| reads) {
            self.read_message(oid, |drafts, path, oid, message| drafts.head_message(path, oid, message), cx);
        }
    }

    /// What waits to be ended, and which button does that.
    fn waits(&self) -> (Option<&Stopped>, Main) {
        let stopped = self.stopped.as_deref().and_then(Option::as_ref);
        (stopped, stopped::main(stopped, &self.files))
    }

    // ---- committing ----

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Ctrl+Enter gets here also without a button for it.
        if self.waits().1 == Main::Skip {
            return;
        }
        let draft = self.draft(cx).clone();
        if composer::ready(&draft, &self.files, self.repo.read(cx).is_committing()).is_err() {
            return;
        }
        let Some(status) = self.status.clone() else { return };
        // No other file is staged than those the button speaks of, whatever
        // changes meanwhile.
        let stopped = self.stopped.as_deref().cloned().flatten();
        let said = to_stage_first(&draft, &status, stopped.as_ref()).unwrap_or_default();
        let questions = composer::questions(&draft, Some(&status), Some(&settings(cx).confirm));
        let pressed = Pressed {
            draft,
            head: Head::of(&status),
            stopped,
            said,
            known: self.repo.read(cx).known_failures(),
        };
        self.repo.update(cx, |repo, cx| repo.set_committing(true, cx));
        flow::start(&self.repo, window, cx, async move |flow| {
            commit(flow, pressed, questions).await;
            // The boxes follow what came with the commit.
            let repo = flow.repo().clone();
            flow.with(|cx| repo.update(cx, |repo, cx| repo.set_committing(false, cx)));
        });
    }
}

/// All that is not staged, when nothing is.
fn to_stage_first(
    draft: &CommitDraft,
    status: &StatusReport,
    stopped: Option<&Stopped>,
) -> Option<Vec<String>> {
    let wanted = composer::stage_first(draft, &Files::new(&split(status), stopped));
    wanted.then(|| to_stage(status.entries.iter().filter_map(Change::of))).flatten()
}

/// What the user has decided with the button.
struct Pressed {
    draft: CommitDraft,
    /// What was checked out.
    head: Head,
    /// What waited for it, such as a merge.
    stopped: Option<Stopped>,
    /// All that the button may stage by itself.
    said: Vec<String>,
    /// How many failures the user knew of.
    known: usize,
}

/// Where a commit goes: to a branch, whichever its last commit is, or on a
/// commit without one.
#[derive(PartialEq)]
enum Head {
    Branch(String),
    Commit(Option<String>),
}

impl Head {
    fn of(status: &StatusReport) -> Self {
        match &status.branch {
            Some(branch) => Self::Branch(branch.clone()),
            None => Self::Commit(status.head_oid.clone()),
        }
    }
}

async fn commit(flow: &mut flow::Flow, pressed: Pressed, questions: Vec<gud_ui_core::Question>) {
    // Before anything is staged: a no leaves everything as it was.
    let mut is_wanted = true;
    for question in questions {
        is_wanted = is_wanted && flow.ask(question).await;
    }
    // What Git has said, if it was asked for the commit.
    let mut made = None;
    if is_wanted {
        let steps = async |flow: &mut flow::Flow| match prepare(flow, &pressed).await {
            Err(why) => why.map(Err),
            Ok(()) => {
                let sent = pressed.draft.clone();
                let work = |core: gud_app::Core, path| {
                    let (message, CommitDraft { amend, sign_off, head, .. }) = (sent.message(), sent);
                    // Without knowing it another one could be there by now.
                    let head = amend.then(|| head.unwrap_or_default());
                    core.commit(path, message, Some(amend), Some(sign_off), None, head)
                };
                let done = flow.ask_core(work).await;
                made = Some(done.clone());
                Some(done)
            }
        };
        // One turn for all of it, so that nothing is staged in between.
        let ended = flow.run_steps(None, Operation::Commit, steps).await;
        // That it was dropped is told below, with the name of the repository.
        if !matches!(ended, Ended::Dropped) {
            flow.say(ended, None);
        }
    }
    let (path, name) = flow.read(|repo| (repo.path().to_owned(), repo.name().to_owned()));
    if let Some(Ok(())) = made {
        // Also when another profile was chosen meanwhile: the draft of what was
        // committed must not wait there for a second time.
        flow.with(|cx| {
            drafts(cx).update(cx, |drafts, cx| {
                drafts.change(cx, |drafts| (drafts.committed(&path, &pressed.draft), ()));
            });
        });
        if let Some(kind) = goes_on(flow, pressed.stopped.as_ref()).await {
            let work =
                |core: gud_app::Core, path| async move { core.repo_stopped_continue(path, kind).await };
            let ended = flow.run(Operation::Continue, work).await;
            flow.say(ended, t("toasts.committed"));
            return;
        }
        return flow.tell(t("toasts.committed"));
    }
    // The user looks at something else by now and would count on the commit.
    if !flow.holds() {
        flow.with(|cx| {
            let text = match made {
                Some(Err(error)) => says(cx).not_committed_in(&name, Failure::new(&error).reason()),
                _ => texts(cx).with("toasts.commitDropped", &[("name", &name)]),
            };
            tell_error(text, cx);
        });
    }
}

/// Whether other commits wait behind the one that was made, of several that are
/// picked or reverted together.
async fn goes_on(flow: &mut flow::Flow, was: Option<&Stopped>) -> Option<StoppedKind> {
    let is_one_of_many = |of: &Stopped| matches!(of.kind, StoppedKind::CherryPick | StoppedKind::Revert);
    let was = was.filter(|was| is_one_of_many(was) && was.oid.is_some())?;
    let now = flow.get(|core, path| async move { core.repo_stopped(path).await }).await.flatten()?;
    (now.kind == was.kind && now.oid.is_none()).then_some(was.kind)
}

/// The button was pressed when the lists were as it said, but a file may have
/// been on its way from one to the other: Space does not wait for Git. So this
/// takes what is staged by the time of its turn. The error is why there can be
/// no commit; None when another profile was chosen.
async fn prepare(flow: &mut flow::Flow, pressed: &Pressed) -> Result<(), Option<String>> {
    if let Some(failure) = flow.read(|repo| repo.failed_since(pressed.known).cloned()) {
        let reason = failure.reason();
        return Err(Some(flow.with(|cx| texts(cx).with("toasts.notCommitted", &[("reason", &reason)]))));
    }
    if pressed.draft.amend && pressed.draft.head.is_none() {
        return Err(Some(flow.with(|cx| cx.t("toasts.amendOutdated").into())));
    }
    let read = |core: gud_app::Core, path| async move { core.repo_status(path).await };
    let mut status = flow.ask_core(read).await?;
    let waits = flow.ask_core(|core, path| async move { core.repo_stopped(path).await }).await?;
    let place = |stopped: &Option<Stopped>| stopped.as_ref().map(|of| (of.kind, of.oid.clone()));
    if place(&waits) != place(&pressed.stopped) {
        // It would become another commit than the user has seen.
        return Err(Some(flow.with(|cx| cx.t("merge.stopped.changed").into())));
    }
    let first = to_stage_first(&pressed.draft, &status, waits.as_ref()).map(|mut paths| {
        let said: HashSet<&String> = pressed.said.iter().collect();
        paths.retain(|path| said.contains(path));
        paths
    });
    let is_ready =
        composer::ready(&pressed.draft, &Files::new(&split(&status), waits.as_ref()), false).is_ok();
    if !is_ready || first.as_ref().is_some_and(Vec::is_empty) {
        return Err(Some(flow.with(|cx| cx.t("toasts.stagedChanged").into())));
    }
    if let Some(paths) = first {
        if !flow.settled().await {
            return Err(None);
        }
        flow.ask_core(|core, path| async move { core.stage_files(path, paths).await }).await?;
        status = flow.ask_core(read).await?;
    }
    // Git holds no lock until here, and staging can take long.
    if Head::of(&status) != pressed.head {
        return Err(Some(flow.with(|cx| cx.t("toasts.otherCheckedOut").into())));
    }
    // Under the name of the profile that the user saw, or not at all.
    if flow.settled().await {
        Ok(())
    } else {
        Err(None)
    }
}

/// Pasted text can bring line ends of Windows along.
fn plain(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}

impl Composer {
    /// To commit, to go on and to take everything back, the main one first, and
    /// what has to be known before.
    fn buttons(&self, draft: &CommitDraft, cx: &mut Context<Self>) -> (Vec<gpui::Div>, Option<String>) {
        let (tokens, texts) = (tokens(cx), texts(cx));
        let repo = self.repo.read(cx);
        let (is_committing, is_busy) = (repo.is_committing(), repo.operations().is_any());
        let ready = composer::ready(draft, &self.files, is_committing);
        let reason = ready.err().and_then(|blocked| blocked.reason());
        let button = |id: &'static str, label| Compact::new(id, label, (8., 8.)).size(tokens.text_lg);
        let commit = button("commit", composer::label(draft, &self.files).text(&texts).into())
            .tooltip(reason.map_or_else(|| "Ctrl+Enter".to_owned(), |reason| reason.text(&texts)))
            .disabled(ready.is_err())
            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)));
        let wide =
            |button: Compact| div().flex_grow(1.).flex_shrink(1.).min_w(px(130.)).child(button.success());
        let (stopped, main) = self.waits();
        let Some(what) = stopped else { return (vec![wide(commit)], None) };

        let next = stopped::next(what, &self.files);
        let hint = stopped::hint(what, next).text(&texts);
        let can_go_on = !is_busy && !is_committing;
        let mut buttons = Vec::new();
        match main {
            Main::Commit => buttons.push(wide(commit)),
            Main::Continue => {
                let (of, what) = (self.repo.clone(), what.clone());
                let is_solved = !matches!(next, Next::Solve(_));
                let title = if is_solved { cx.t("common.continueTitle") } else { hint.clone().into() };
                let go_on = button("continue", cx.t("common.continue"))
                    .tooltip(title)
                    .disabled(!can_go_on || !is_solved)
                    .on_click(move |_, window, cx| actions::go_on(&of, what.clone(), window, cx));
                buttons.push(wide(go_on));
                // Also with an own message, but not before Git takes one.
                if is_solved {
                    buttons.push(div().flex_none().child(commit));
                }
            }
            Main::Skip => {
                let (of, kind) = (self.repo.clone(), what.kind);
                let skip = button("skip", cx.t("merge.stopped.skip"))
                    .tooltip(cx.t("merge.stopped.skipTitle"))
                    .disabled(!can_go_on)
                    .on_click(move |_, window, cx| actions::end(&of, kind, How::Skip, window, cx));
                buttons.push(wide(skip));
            }
        }
        let (of, kind) = (self.repo.clone(), what.kind);
        let abort = button("abort", stopped::abort(kind).text(&texts).into())
            .danger()
            .disabled(!can_go_on)
            .on_click(move |_, window, cx| actions::end(&of, kind, How::Abort, window, cx));
        buttons.push(div().flex_none().child(abort));
        let is_told = main == Main::Skip || (main == Main::Continue && what.oid.is_none());
        (buttons, Some(hint).filter(|_| is_told && what.kind != StoppedKind::Rebase))
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let draft = self.draft(cx).clone();
        let has_commit = self.status.as_ref().is_some_and(|status| head(status).is_some());
        // With its padding and its frame.
        let height = px(17. * self.rows as f32 + 16.);
        let length = composer::length(&draft.summary);

        let caption = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .mb(px(6.))
            .text_size(tokens.text_md)
            .text_color(tokens.fg_dim)
            // It breaks before the button goes to another line, as long as
            // there is room for its longest word.
            .child(div().flex_1().min_w(px(60.)).child(cx.t("tabs.changes.commitMessage")))
            .child(write_button(&self.repo, self.files, cx));
        let counter = mono(div(), cx)
            .id("counter")
            .test_support()
            .flex_none()
            .min_w(px(26.))
            .text_right()
            .text_size(tokens.text_xs)
            .text_color(if length.is_some_and(|(_, over)| over) { tokens.amber } else { tokens.fg_faint })
            .tooltip(tooltip(cx.t("tabs.changes.lengthHint")))
            .children(length.map(|(length, _)| length.to_string()));
        let sign_off = Checkbox::new("sign-off", cx.t("tabs.changes.signoff"), draft.sign_off).on_change(
            cx.listener(|this, on: &bool, _, cx| {
                let on = *on;
                this.edit(|draft| draft.sign_off = on, cx);
            }),
        );
        let amend = Checkbox::new("amend", cx.t("tabs.changes.amend"), draft.amend)
            .disabled(!has_commit || (self.files.ends.is_some() && !draft.amend))
            .on_change(cx.listener(|this, on: &bool, _, cx| this.amend(*on, cx)));
        let (buttons, hint) = self.buttons(&draft, cx);
        div()
            .id("composer")
            .role(gpui::Role::Group)
            .aria_label(cx.t("tabs.changes.commitMessage"))
            .px(px(14.))
            .py(px(10.))
            .bg(tokens.bg_alt)
            .border_t_1()
            .border_color(tokens.border)
            .child(caption)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(self.summary.clone()))
                    .child(counter),
            )
            .child(div().mt(px(8.)).h(height).child(self.description.clone()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(16.))
                    .gap_y(px(4.))
                    // With what a page leaves below a `textarea`.
                    .mt(px(12.))
                    .text_size(tokens.text_md)
                    .text_color(tokens.fg_dim)
                    .child(amend)
                    .child(sign_off),
            )
            .children(hint.map(|hint| {
                div().mt(px(10.)).text_size(tokens.text_md).text_color(tokens.fg_dim).child(hint)
            }))
            .child(div().mt(px(10.)).flex().flex_wrap().gap(px(8.)).children(buttons))
    }
}
