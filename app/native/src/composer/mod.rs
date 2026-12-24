//! The message of the next commit.
//!
//! The draft in [`crate::app::drafts`] is what counts, one for each
//! repository. The fields show it: what is typed goes there, and what comes
//! from elsewhere, such as the message of the commit to amend, comes back. The
//! box belongs to one repository for good, so a late answer cannot get into the
//! draft of another one.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gpui::{div, prelude::*, px, App, Context, Entity, Subscription, Window};
use gpui_base::input::InputEvent;
use gpui_base::TestSupportExt as _;
use gud_git::StatusReport;
use gud_ui_core::changes::{split, to_stage, Change};
use gud_ui_core::composer::{self, Files};
use gud_ui_core::drafts::CommitDraft;
use gud_ui_core::repo::{head, Operation, Scope};
use gud_ui_core::t;
use tokio::sync::OwnedMutexGuard;

use crate::app::{drafts, flow, settings, RepoState};
use crate::changes::{says, Compact};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{mono, tooltip, Checkbox, FieldEvent, IconName, TextArea, TextField};

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

/// The description grows with its text between these numbers of lines, and
/// scrolls from there on.
const ROWS: (usize, usize) = (3, 10);

pub struct Composer {
    repo: Entity<RepoState>,
    summary: Entity<TextField>,
    description: Entity<TextArea>,
    /// The last status this looked at, and how many files it has to commit.
    status: Option<Arc<StatusReport>>,
    files: Files,
    /// How many lines of the description there is room for.
    rows: usize,
    /// From the press of the button to the end of the commit.
    committing: bool,
    _changes: Vec<Subscription>,
}

impl Composer {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let summary = cx.new(|cx| {
            let name = cx.t("tabs.changes.commitPlaceholder");
            TextField::new(name.clone(), window, cx).in_panel().placeholder(name, window, cx)
        });
        let description = cx.new(|cx| {
            let name = cx.t("tabs.changes.descPlaceholder");
            TextArea::new(name.clone(), window, cx).in_panel().placeholder(name, window, cx)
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
            files: Files::default(),
            rows: ROWS.0,
            committing: false,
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
        // The commit that amending has just made is not another one.
        if self.is_committing(cx) {
            return;
        }
        let Some(status) = self.repo.read(cx).data().status.clone() else { return };
        if self.status.as_ref().is_some_and(|old| Arc::ptr_eq(old, &status)) {
            return;
        }
        self.files = Files::from(&split(&status));
        self.status = Some(status.clone());
        cx.notify();
        let path = self.repo.read(cx).path().to_owned();
        if drafts(cx).read(cx).get(&path).amend {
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

    fn is_committing(&self, cx: &App) -> bool {
        self.committing || self.repo.read(cx).operations().is_running(&Operation::Commit)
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

    // ---- committing ----

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.draft(cx).clone();
        if composer::ready(&draft, &self.files, self.is_committing(cx)).is_err() {
            return;
        }
        let Some(status) = self.status.clone() else { return };
        // No other file is staged than those the button speaks of, whatever
        // changes meanwhile.
        let said = to_stage_first(&draft, &status).unwrap_or_default();
        let questions = composer::questions(&draft, Some(&status), Some(&settings(cx).confirm));
        let known = self.repo.read(cx).known_failures();
        self.committing = true;
        cx.notify();
        let this = cx.weak_entity();
        flow::start(&self.repo, window, cx, async move |flow| {
            commit(flow, draft, said, known, questions).await;
            let _ = flow.with(|cx| {
                this.update(cx, |this, cx| {
                    this.committing = false;
                    cx.notify();
                    this.follow(cx); // the status that came with the commit
                })
            });
        });
    }
}

/// All that is not staged, when nothing is.
fn to_stage_first(draft: &CommitDraft, status: &StatusReport) -> Option<Vec<String>> {
    let wanted = composer::stage_first(draft, &Files::from(&split(status)));
    wanted.then(|| to_stage(status.entries.iter().filter_map(Change::of))).flatten()
}

/// What to do for a commit.
struct Plan {
    /// Held when the plan depends on it.
    turn: Option<OwnedMutexGuard<()>>,
    /// What to stage before.
    first: Option<Vec<String>>,
}

/// The button was pressed when the lists were as it said, but a file may be on
/// its way from one to the other: Space does not wait for Git. So this waits
/// for what runs, and takes what is staged then. `said` is all it may stage by
/// itself. None when there is nothing left to commit, no way to know, or when
/// something of what it waited for has failed: the user knew of `known`
/// failures.
async fn plan(flow: &mut flow::Flow, draft: &CommitDraft, said: Vec<String>, known: usize) -> Option<Plan> {
    let is_busy = flow.read(|repo| repo.operations().is_any());
    let turn = if is_busy { Some(flow.read(RepoState::index_turn).await) } else { None };
    if let Some(failure) = flow.read(|repo| repo.failed_since(known).cloned()) {
        drop(turn);
        // Only one message shows at a time, and the other one comes first.
        flow.refresh(Scope::Files).await;
        let text = flow.with(|cx| says(cx).not_committed(failure.reason()));
        flow.fail(&text);
        return None;
    }
    let status = if is_busy {
        // Not from the repository, which reads it only as long as its tab is open.
        let read = |core: gud_app::Core, path| async move { core.repo_status(path).await };
        Arc::new(flow.get(read).await?)
    } else {
        flow.read(|repo| repo.data().status.clone())?
    };
    let first = to_stage_first(draft, &status).map(|mut paths| {
        let said: HashSet<String> = said.into_iter().collect();
        paths.retain(|path| said.contains(path));
        paths
    });
    let is_ready = composer::ready(draft, &Files::from(&split(&status)), false).is_ok();
    if !is_ready || first.as_ref().is_some_and(Vec::is_empty) {
        // The lists and the button show it when it is said.
        flow.refresh(Scope::Files).await;
        let nothing = flow.with(|cx| says(cx).nothing_committed());
        flow.tell(nothing);
        return None;
    }
    Some(Plan { turn, first })
}

async fn commit(
    flow: &mut flow::Flow,
    draft: CommitDraft,
    said: Vec<String>,
    known: usize,
    questions: Vec<gud_ui_core::Question>,
) {
    // Before anything is staged: a no leaves everything as it was.
    for question in questions {
        if !flow.ask(question).await {
            return;
        }
    }
    let Some(Plan { mut turn, first }) = plan(flow, &draft, said, known).await else { return };
    if let Some(paths) = first {
        let work = |core: gud_app::Core, path| async move { core.stage_files(path, paths).await };
        let ended = flow.run_in(turn.take(), Operation::Stage, work).await;
        if !flow.say(ended, None) {
            return;
        }
    }
    // Known also when another profile is chosen meanwhile: the draft of what
    // was committed must not wait there for a second time.
    let made = Arc::new(AtomicBool::new(false));
    let (is_made, sent) = (made.clone(), draft.clone());
    let work = |core: gud_app::Core, path| async move {
        let CommitDraft { amend, sign_off, ref head, .. } = sent;
        let done = core.commit(path, sent.message(), Some(amend), Some(sign_off), None, head.clone()).await;
        is_made.store(done.is_ok(), Ordering::Release);
        done
    };
    let ended = flow.run_in(turn, Operation::Commit, work).await;
    if made.load(Ordering::Acquire) {
        let path = flow.read(|repo| repo.path().to_owned());
        flow.with(|cx| {
            drafts(cx).update(cx, |drafts, cx| {
                drafts.change(cx, |drafts| (drafts.committed(&path, &draft), ()));
            });
        });
    }
    flow.say(ended, t("toasts.committed"));
}

/// Pasted text can bring line ends of Windows along.
fn plain(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let draft = self.draft(cx).clone();
        let is_committing = self.is_committing(cx);
        let ready = composer::ready(&draft, &self.files, is_committing);
        let reason = ready.err().and_then(|blocked| blocked.reason());
        let has_commit = self.status.as_ref().is_some_and(|status| head(status).is_some());
        // With its padding and its frame.
        let height = px(17. * self.rows as f32 + 16.);
        let (texts, length) = (texts(cx), composer::length(&draft.summary));

        // The AI comes with a later step.
        let ai = Compact::new("set-up-ai", cx.t("tabs.changes.setUpAi"), (9., 3.))
            .ghost()
            .size(tokens.text_md)
            .icon(IconName::Sparkle)
            .tooltip(cx.t("tabs.changes.setUpAiTitle"))
            .disabled(true);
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
            .child(ai);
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
            .disabled(!has_commit)
            .on_change(cx.listener(|this, on: &bool, _, cx| this.amend(*on, cx)));
        let button = Compact::new("commit", composer::label(&draft, &self.files).text(&texts), (8., 8.))
            .success()
            .size(tokens.text_lg)
            .tooltip(reason.map_or_else(|| "Ctrl+Enter".to_owned(), |reason| reason.text(&texts)))
            .disabled(ready.is_err())
            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)));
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
            .child(div().mt(px(10.)).child(button))
    }
}
