//! All of one pull request, below its row: what it says, what it is stacked
//! on, its reviews and its comments. Each part is asked for by itself, and one
//! that does not come leaves the others.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Role,
    SharedString, Subscription, Task, Window,
};
use gpui_base::TestSupportExt as _;
use gud_app::account::UNKNOWN_COMMITS;
use gud_app::hosting::Host;
use gud_integrations::{
    Comment, Discussion, MergeOutcome, PrStack, PrState, PullRequest, Review, ReviewState,
};
use gud_markdown::Breaks;
use gud_ui_core::hosting::Provider;

use crate::app::actions::open_web;
use crate::app::{tell, tell_error, ticket, unsent, DraftKey, Moment, RepoState, Sent, Unsent};
use crate::bridge::{Bridge, Epoch};
use crate::overlay::ConfirmDialog;
use crate::texts::{error_text, texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    draft_row, is_ringed, one_line, row_ring, time_ago, tooltip, visible, with_focus, Button, Chip, ChipKind,
    CommentTexts, Comments, DraftArea, Markdown, Select, SelectOption,
};

// ---- what is written to the host ----

/// All of it goes to the host the pull request was read from.
#[derive(Clone)]
struct Writes {
    bridge: Bridge,
    host: Host,
    number: u64,
    /// The newest commit that was shown when the button was pressed.
    head: Option<String>,
}

impl Writes {
    fn merge(&self, method: SharedString, cx: &App) -> Task<Result<MergeOutcome, String>> {
        let (host, number, head) = (self.host.clone(), self.number, self.head.clone());
        let sent = self
            .bridge
            .core()
            .run(|core| async move { core.repo_pr_merge(host, number, method.to_string(), head).await });
        cx.spawn(async move |_| sent.await)
    }

    fn review(&self, review: Judgement, body: String, cx: &App) -> Task<Result<Review, String>> {
        let (host, number, head) = (self.host.clone(), self.number, self.head.clone());
        let sent = self.bridge.core().run(|core| async move {
            core.repo_pr_review(host, number, review.name().to_owned(), body, head).await
        });
        cx.spawn(async move |_| sent.await)
    }

    /// How it is there now.
    fn now(&self, cx: &App) -> Task<Result<PullRequest, String>> {
        let (host, number) = (self.host.clone(), self.number);
        let asked = self.bridge.core().run(|core| async move { core.repo_pr(host, number).await });
        cx.spawn(async move |_| asked.await)
    }

    fn comment(&self, body: String, cx: &App) -> Task<Result<Comment, String>> {
        let (host, number) = (self.host.clone(), self.number);
        let sent =
            self.bridge.core().run(|core| async move { core.repo_pr_comment(host, number, body).await });
        cx.spawn(async move |_| sent.await)
    }
}

/// What somebody says with a review.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Judgement {
    Approve,
    RequestChanges,
    Comment,
}

impl Judgement {
    fn name(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::RequestChanges => "request_changes",
            Self::Comment => "comment",
        }
    }

    fn state(self) -> ReviewState {
        match self {
            Self::Approve => ReviewState::Approved,
            Self::RequestChanges => ReviewState::ChangesRequested,
            Self::Comment => ReviewState::Commented,
        }
    }
}

fn review_state(state: ReviewState) -> (ChipKind, &'static str) {
    match state {
        ReviewState::Commented => (ChipKind::Plain, "tabs.pulls.stateCommented"),
        ReviewState::Approved => (ChipKind::Approved, "tabs.pulls.stateApproved"),
        ReviewState::ChangesRequested => (ChipKind::ChangesWanted, "tabs.pulls.stateChangesRequested"),
        ReviewState::Dismissed => (ChipKind::Dismissed, "tabs.pulls.stateDismissed"),
        ReviewState::Pending => (ChipKind::Pending, "tabs.pulls.statePending"),
    }
}

/// What the host calls a way to merge, what the choice says, and what the
/// question does.
const METHODS: [(&str, &str, &str); 3] = [
    ("merge", "tabs.pulls.mergeCommit", "tabs.pulls.mergeLabelMerge"),
    ("squash", "tabs.pulls.squash", "tabs.pulls.mergeLabelSquash"),
    ("rebase", "tabs.pulls.rebase", "tabs.pulls.mergeLabelRebase"),
];

/// An error, in words that can be shown.
fn readable(error: &str, cx: &App) -> SharedString {
    visible(&error_text(error, cx)).into()
}

/// A part of it, as far as it is known.
struct Part<T> {
    value: Option<T>,
    error: Option<SharedString>,
    questions: Epoch,
}

impl<T> Default for Part<T> {
    fn default() -> Self {
        Self { value: None, error: None, questions: Epoch::default() }
    }
}

impl<T> Part<T> {
    /// What was there stays when nobody waits for the answer.
    fn answer(&mut self, answer: Result<T, String>, is_quiet: bool, cx: &App) {
        match answer {
            Ok(value) => (self.value, self.error) = (Some(value), None),
            Err(_) if is_quiet && self.value.is_some() => {}
            Err(error) => (self.value, self.error) = (None, Some(readable(&error, cx))),
        }
    }
}

/// Another one of its stack is wanted.
pub struct Wanted(pub PullRequest);

/// What a host said to a merge or a review.
pub enum Said {
    Merged,
    /// It said no, and somebody else may have changed it meanwhile. Or a merge
    /// waits there.
    Unsure,
    /// It was asked how it is now.
    Now(Box<PullRequest>),
}

/// Gets the number of what it is about, also when that is not shown any more.
type OnSaid = Rc<dyn Fn(u64, Said, &mut App)>;

pub struct PullDetail {
    repo: Entity<RepoState>,
    provider: &'static Provider,
    /// Also for the comments, which are sent without asking this view.
    host: Rc<RefCell<Host>>,
    pull: PullRequest,
    /// Its newest commit when it was opened.
    opened_at: Option<String>,
    method: Entity<Select>,
    /// None when nothing was written.
    body: Option<Entity<Markdown>>,
    stack: Part<PrStack>,
    reviews: Part<Vec<(Review, Option<Entity<Markdown>>)>>,
    review: Entity<DraftArea>,
    comments: Entity<Comments>,
    comment_questions: Epoch,
    /// While it is on its way it cannot be merged again, wherever it is shown.
    merge: DraftKey,
    /// It is asked first which commits are in it.
    is_looking: bool,
    unsent: Entity<Unsent>,
    on_said: OnSaid,
    _changes: Vec<Subscription>,
}

impl EventEmitter<Wanted> for PullDetail {}

impl Focusable for PullDetail {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.comments.focus_handle(cx)
    }
}

fn read(text: &str, cx: &mut App) -> Option<Entity<Markdown>> {
    let text = text.to_owned();
    (!text.trim().is_empty()).then(|| cx.new(|cx| Markdown::new(text, Breaks::Kept, cx).small(cx)))
}

impl PullDetail {
    pub fn new(
        repo: &Entity<RepoState>,
        provider: &'static Provider,
        host: Host,
        pull: PullRequest,
        on_said: impl Fn(u64, Said, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let methods = METHODS.iter().filter(|(name, ..)| *name != "rebase" || provider.can_rebase);
        let methods = methods.map(|(name, label, _)| SelectOption::new(*name, cx.t(label))).collect();
        let method = cx.new(|cx| Select::new(cx.t("tabs.pulls.mergeStrategy"), methods, "merge", cx));
        let key = |what: &str| DraftKey::at(&host, format!("{what} {}", pull.number));
        let (merge, review, comment) = (key("merge"), key("review"), key("pull"));
        let host = Rc::new(RefCell::new(host));
        let unsent = unsent(cx);
        let mut changes = vec![cx.observe(&unsent, |_, _, cx| cx.notify())];
        changes.push(cx.subscribe(&unsent, {
            // Also when it was sent before this was shown.
            let (review, comment) = (review.clone(), comment.clone());
            move |this, _, Sent(key), cx| {
                if *key == review {
                    this.load_reviews(true, cx);
                } else if *key == comment {
                    this.load_comments(true, cx);
                }
            }
        }));
        let review = cx.new(|cx| DraftArea::new(review, cx.t("tabs.pulls.reviewPlaceholder"), window, cx));
        changes.push(cx.observe(&review, |_, _, cx| cx.notify()));
        let comments = {
            let texts = CommentTexts {
                empty: cx.t("tabs.pulls.noComments"),
                placeholder: cx.t("tabs.pulls.commentPlaceholder"),
                send: cx.t("tabs.pulls.comment"),
            };
            let (bridge, host, number) = (repo.read(cx).bridge().clone(), host.clone(), pull.number);
            let send = move |text: String, cx: &mut App| {
                let host = host.borrow().clone();
                Writes { bridge: bridge.clone(), host, number, head: None }.comment(text, cx)
            };
            cx.new(|cx| Comments::new("pull-comments", comment, texts, send, window, cx))
        };
        let body = read(&pull.body, cx);
        let mut this = Self {
            repo: repo.clone(),
            provider,
            host,
            opened_at: pull.head_commit.clone(),
            pull,
            method,
            body,
            stack: Part::default(),
            reviews: Part::default(),
            review,
            comments,
            comment_questions: Epoch::default(),
            merge,
            is_looking: false,
            unsent,
            on_said: Rc::new(on_said),
            _changes: changes,
        };
        this.load(false, cx);
        this
    }

    pub fn host(&self) -> Host {
        self.host.borrow().clone()
    }

    /// Somebody else has logged in there. All that was chosen and written stays.
    pub fn seen_by(&mut self, host: Host, cx: &mut Context<Self>) {
        self.host.replace(host);
        self.load(false, cx);
    }

    /// How the list has it now.
    pub fn follow(&mut self, pull: PullRequest, cx: &mut Context<Self>) {
        if self.pull != pull {
            match &self.body {
                Some(body) if !pull.body.trim().is_empty() => {
                    body.update(cx, |body, cx| body.set(pull.body.clone(), cx));
                }
                _ => self.body = read(&pull.body, cx),
            }
            self.pull = pull;
            cx.notify();
        }
    }

    fn is_open(&self) -> bool {
        self.pull.state == PrState::Open
    }

    // ---- reading ----

    /// Asks for all parts. `is_quiet` when nobody waits for them.
    pub fn load(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        if self.is_open() && self.provider.has_stacks {
            self.load_stack(is_quiet, cx);
        }
        if self.is_open() && self.provider.has_reviews {
            self.load_reviews(is_quiet, cx);
        }
        self.load_comments(is_quiet, cx);
    }

    fn load_stack(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let (host, number, repo) = (self.host(), self.pull.number, self.repo.read(cx));
        let ticket = self.stack.questions.next().and_also(repo.ticket());
        let done = move |this: &mut Self, stack: Result<PrStack, String>, cx: &mut Context<Self>| {
            this.stack.answer(stack, is_quiet, cx);
            cx.notify();
        };
        repo.bridge().clone().call(
            ticket,
            |core| async move { core.repo_pr_stack(host, number).await },
            done,
            cx,
        );
    }

    fn load_reviews(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let (host, number, repo) = (self.host(), self.pull.number, self.repo.read(cx));
        let ticket = self.reviews.questions.next().and_also(repo.ticket());
        let done = move |this: &mut Self, reviews: Result<Vec<Review>, String>, cx: &mut Context<Self>| {
            let reviews = reviews.map(|reviews| {
                let mut before = this.reviews.value.take().unwrap_or_default();
                let shown = reviews.into_iter().map(|review| {
                    // The same text keeps what is selected in it.
                    let same =
                        before.iter().position(|(old, _)| old.id == review.id && old.body == review.body);
                    let text = match same {
                        Some(at) => before.swap_remove(at).1,
                        None => read(&review.body, cx),
                    };
                    (review, text)
                });
                shown.collect()
            });
            this.reviews.answer(reviews, is_quiet, cx);
            cx.notify();
        };
        repo.bridge().clone().call(
            ticket,
            |core| async move { core.repo_pr_reviews(host, number).await },
            done,
            cx,
        );
    }

    fn load_comments(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let (host, number, repo) = (self.host(), self.pull.number, self.repo.read(cx));
        let ticket = self.comment_questions.next().and_also(repo.ticket());
        let asked = Moment::now();
        let done = move |this: &mut Self, answer: Result<Discussion, String>, cx: &mut Context<Self>| {
            this.comments.update(cx, |comments, cx| match answer {
                Ok(answer) => comments.set(asked, answer, cx),
                Err(error) if !is_quiet => comments.fail(readable(&error, cx), cx),
                Err(_) => {}
            });
        };
        repo.bridge().clone().call(
            ticket,
            |core| async move { core.repo_pr_comments(host, number).await },
            done,
            cx,
        );
    }

    // ---- writing ----

    fn writes(&self, cx: &App) -> Writes {
        let bridge = self.repo.read(cx).bridge().clone();
        Writes { bridge, host: self.host(), number: self.pull.number, head: self.pull.head_commit.clone() }
    }

    /// The same answer. When it is no, that is told.
    fn heard<T: 'static>(
        &self,
        send: impl FnOnce(String, &mut App) -> Task<Result<T, String>> + 'static,
    ) -> impl FnOnce(String, &mut App) -> Task<Result<T, String>> + 'static {
        let (on_said, number) = (self.on_said.clone(), self.pull.number);
        move |text, cx| {
            let answer = send(text, cx);
            cx.spawn(async move |cx| {
                let answer = answer.await;
                if answer.is_err() {
                    cx.update(|cx| on_said(number, Said::Unsure, cx));
                }
                answer
            })
        }
    }

    fn is_merging(&self, cx: &App) -> bool {
        self.unsent.read(cx).is_sending(&self.merge)
    }

    /// What the question calls the way of merging, if one is chosen.
    fn label(&self, cx: &App) -> Option<&'static str> {
        let method = self.method.read(cx).value();
        METHODS.iter().find(|(name, ..)| method == *name).map(|(.., label)| *label)
    }

    /// Whether it is known which commits are in it.
    fn is_known(pull: &PullRequest) -> bool {
        pull.head_commit.as_ref().is_some_and(|head| !head.is_empty())
    }

    fn merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_merging(cx) || self.is_looking {
            return;
        }
        if Self::is_known(&self.pull) {
            return self.ask_and_merge(window, cx);
        }
        // A host may need a moment after it was made, and a list may leave it out.
        self.is_looking = true;
        cx.notify();
        let (now, number, profile) = (self.writes(cx).now(cx), self.pull.number, ticket(cx));
        let on_said = self.on_said.clone();
        cx.spawn_in(window, async move |this, cx| {
            let now = now.await;
            let is_shown = this.update(cx, |this, cx| {
                this.is_looking = false;
                cx.notify();
            });
            if is_shown.is_err() || !profile.holds() {
                return;
            }
            let _ = cx.update(|_, cx| match now {
                Ok(pull) => {
                    let has_no_head = pull.state == PrState::Open && !Self::is_known(&pull);
                    on_said(number, Said::Now(Box::new(pull)), cx);
                    if has_no_head {
                        tell_error(UNKNOWN_COMMITS, cx);
                    }
                }
                Err(error) => tell_error(error, cx),
            });
            let _ = this.update_in(cx, |this, window, cx| this.ask_and_merge(window, cx));
        })
        .detach();
    }

    /// Asks, and merges what the question was about.
    fn ask_and_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_open() || !Self::is_known(&self.pull) {
            return;
        }
        let method = self.method.read(cx).value();
        let Some(label) = self.label(cx) else { return };
        let number = self.pull.number;
        let values: [(&str, &dyn std::fmt::Display); 3] =
            [("number", &number), ("title", &title(&self.pull, cx)), ("label", &cx.t(label))];
        let question = ConfirmDialog::new(cx.t("modal.mergePullRequest"))
            .message(texts(cx).with(self.provider.confirm_merge, &values))
            .confirm_label(cx.t("tabs.pulls.merge"))
            .ask(window, cx);
        let (writes, key, unsent, profile) =
            (self.writes(cx), self.merge.clone(), self.unsent.clone(), ticket(cx));
        let on_said = self.on_said.clone();
        let send = self.heard(move |_, cx: &mut App| writes.merge(method, cx));
        cx.spawn(async move |_, cx| {
            if !question.await || !profile.holds() {
                return;
            }
            cx.update(|cx| {
                let then = move |outcome, cx: &mut App| {
                    if !profile.holds() {
                        return;
                    }
                    let (text, said) = match outcome {
                        MergeOutcome::Merged => ("toasts.prMerged", Said::Merged),
                        MergeOutcome::Queued => ("toasts.prQueued", Said::Unsure),
                    };
                    tell(texts(cx).with(text, &[("number", &number)]), cx);
                    on_said(number, said, cx);
                };
                unsent.update(cx, |unsent, cx| unsent.send(&key, send, then, cx));
            });
        })
        .detach();
    }

    fn submit(&mut self, review: Judgement, window: &mut Window, cx: &mut Context<Self>) {
        let (writes, profile) = (self.writes(cx), ticket(cx));
        let (on_said, after) = (self.on_said.clone(), writes.clone());
        let send = self.heard(move |text, cx: &mut App| writes.review(review, text, cx));
        let then = move |_: Review, cx: &mut App| {
            if !profile.holds() {
                return;
            }
            let state = cx.t(review_state(review.state()).1);
            tell(texts(cx).with("toasts.reviewSubmitted", &[("state", &state)]), cx);
            // The host takes one of commits that are not the newest any more.
            let now = after.now(cx);
            cx.spawn(async move |cx| {
                // Without an answer it stays as it was until the next list.
                let Ok(now) = now.await else { return };
                if !profile.holds() {
                    return;
                }
                cx.update(|cx| {
                    if now.is_ahead_of(after.head.as_deref()) {
                        tell(cx.t("toasts.reviewOutdated"), cx);
                    }
                    on_said(after.number, Said::Now(Box::new(now)), cx);
                });
            })
            .detach();
        };
        self.review.update(cx, |draft, cx| draft.send(send, then, window, cx));
    }

    // ---- drawing ----

    fn actions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let row = div().flex().flex_wrap().items_center().gap(px(8.));
        let row = if self.is_open() {
            let is_busy = self.is_merging(cx) || self.is_looking;
            let method = div()
                .id("method")
                .max_w_full()
                .tooltip(tooltip(cx.t("tabs.pulls.mergeStrategy")))
                .child(self.method.clone());
            let merge = Button::new("merge", cx.t("tabs.pulls.merge"))
                .tooltip(cx.t(self.provider.merge_title))
                // While it merges it only does nothing: it would lose the keyboard.
                .disabled(self.label(cx).is_none())
                .on_click(cx.listener(|this, _, window, cx| this.merge(window, cx)));
            row.child(method).child(if is_busy { merge.busy() } else { merge })
        } else {
            row
        };
        let url = self.pull.url.clone();
        let open = Button::new("open", cx.t(self.provider.open_on)).tooltip(cx.t("tabs.pulls.openTitle"));
        row.child(open.on_click(move |_, _, cx| open_web(Some(url.clone()), cx)))
    }

    fn stack_row(&self, group: &str, at: usize, pull: &PullRequest, cx: &mut Context<Self>) -> AnyElement {
        let tokens = tokens(cx);
        let id = SharedString::from(format!("{group}:{at}"));
        let title = title(pull, cx);
        let row = div()
            .id(id.clone())
            .test_support()
            .role(Role::Button)
            .aria_label(format!("#{} {title}", pull.number))
            .aria_description(described(pull, cx))
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(3.))
            .border_1()
            .border_color(tokens.border)
            .rounded(tokens.radius_sm)
            .cursor_pointer()
            .hover(|style| style.bg(tokens.wash_row))
            .on_click({
                let pull = pull.clone();
                cx.listener(move |_, _, _, cx| cx.emit(Wanted(pull.clone())))
            })
            .child(Chip::state(ChipKind::Plain, &format!("#{}", pull.number)))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .children(badge(pull, cx));
        with_focus(id, move |focus, window, cx| {
            let ringed = is_ringed(&focus, window, cx);
            row.when(ringed, |this| this.child(row_ring(cx))).track_focus(&focus.tab_stop(true))
        })
        .into_any_element()
    }

    fn stack(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut section = part(cx.t("tabs.pulls.stack"), cx);
        section = section.children(self.stack.error.clone().map(|error| hint(error, cx)));
        let Some(stack) = &self.stack.value else { return section };
        let groups = [
            ("tabs.pulls.stackBase", stack.parent.as_slice()),
            ("tabs.pulls.stackTop", stack.children.as_slice()),
        ];
        for (label, pulls) in groups.into_iter().filter(|(_, pulls)| !pulls.is_empty()) {
            let rows: Vec<_> =
                pulls.iter().enumerate().map(|(at, pull)| self.stack_row(label, at, pull, cx)).collect();
            let rows = div().flex().flex_col().gap(px(4.)).children(rows);
            section = section.child(hint(cx.t(label), cx)).child(rows);
        }
        let is_alone = stack.parent.is_none() && stack.children.is_empty();
        section.when(is_alone, |this| this.child(hint(cx.t("tabs.pulls.stackNone"), cx)))
    }

    fn reviews(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let mut section = part(cx.t("tabs.pulls.reviews"), cx);
        if let Some(error) = self.reviews.error.clone() {
            // Reviews that cannot be read (e.g. token scope) cannot be written either.
            return section.child(hint(error, cx));
        }
        if self.reviews.value.as_ref().is_some_and(Vec::is_empty) {
            section = section.child(hint(cx.t("tabs.pulls.noReviews"), cx));
        }
        let reviews = self.reviews.value.iter().flatten().enumerate().map(|(at, (review, text))| {
            let (kind, label) = review_state(review.state);
            let author = one_line(&review.author.login);
            // One that is not sent yet has no time.
            let said: SharedString = match review.submitted_at.as_str() {
                "" => author,
                time => format!("{author} · {}", time_ago(time, cx)).into(),
            };
            let head = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .child(Chip::state(kind, &cx.t(label)))
                .child(div().min_w_0().text_color(tokens.fg_dim).child(said.clone()));
            div()
                .id(("review", at))
                .test_support()
                .role(Role::Group)
                .aria_label(format!("{} · {said}", cx.t(label)))
                .px(px(10.))
                .py(px(6.))
                .border_1()
                .border_color(tokens.border)
                .rounded(tokens.radius_sm)
                .child(head)
                .children(text.clone().map(|text| div().mt(px(4.)).child(text)))
        });
        section = section.children(reviews.collect::<Vec<_>>());
        let draft = self.review.read(cx);
        let (is_sending, is_empty) = (draft.is_sending(cx), draft.is_empty(cx));
        let send = |id: &'static str, label, title, review, cx: &mut Context<Self>| {
            Button::new(id, cx.t(label))
                .tooltip(cx.t(title))
                .disabled(is_sending || (review == Judgement::RequestChanges && is_empty))
                .on_click(cx.listener(move |this, _, window, cx| this.submit(review, window, cx)))
        };
        let buttons = [
            send(
                "approve",
                "tabs.pulls.reviewApprove",
                "tabs.pulls.reviewApproveTitle",
                Judgement::Approve,
                cx,
            ),
            send(
                "request-changes",
                "tabs.pulls.reviewRequestChanges",
                "tabs.pulls.reviewChangesNeedBody",
                Judgement::RequestChanges,
                cx,
            ),
            send(
                "review-comment",
                "tabs.pulls.reviewComment",
                "tabs.pulls.reviewCommentTitle",
                Judgement::Comment,
                cx,
            ),
        ];
        section.child(draft_row(&self.review).children(buttons))
    }
}

/// What it is by now, for lists where most are open.
pub fn badge(pull: &PullRequest, cx: &App) -> Option<Chip> {
    let (kind, key) = match pull.state {
        PrState::Merged => (ChipKind::Merged, "tabs.pulls.badgeMerged"),
        PrState::Closed => (ChipKind::Closed, "tabs.pulls.badgeClosed"),
        PrState::Open => return None,
    };
    Some(Chip::state(kind, &cx.t(key)))
}

/// Its title as it is shown. A host takes one without anything to see.
pub fn title(pull: &PullRequest, cx: &App) -> SharedString {
    let title = one_line(&pull.title);
    if title.trim().is_empty() {
        cx.t("tabs.pulls.noTitle")
    } else {
        title
    }
}

/// What the look of a line says beside its name, for a screen reader.
pub fn described(pull: &PullRequest, cx: &App) -> String {
    let state = match pull.state {
        PrState::Open if pull.draft => Some("tabs.pulls.badgeDraft"),
        PrState::Open => None,
        PrState::Merged => Some("tabs.pulls.badgeMerged"),
        PrState::Closed => Some("tabs.pulls.badgeClosed"),
    };
    let author = Some(one_line(&pull.author.login)).filter(|author| !author.is_empty());
    let parts = [state.map(|key| cx.t(key)), author, Some(time_ago(&pull.updated_at, cx))];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn hint(text: SharedString, cx: &App) -> AnyElement {
    div()
        .id(text.clone())
        .test_support()
        .role(Role::Label)
        .aria_label(text.clone())
        .text_color(tokens(cx).fg_dim)
        .child(text)
        .into_any_element()
}

/// With an id, because two parts can say the same, such as why they did not come.
fn part(title: SharedString, cx: &App) -> gpui::Stateful<gpui::Div> {
    let tokens = tokens(cx);
    let id = title.clone();
    let title = div()
        .id("title")
        .test_support()
        .role(Role::Heading)
        .aria_label(title.clone())
        .text_size(px(13.))
        .font_weight(tokens.semibold)
        .child(title);
    div().id(id).flex().flex_col().gap(px(8.)).child(title)
}

impl Render for PullDetail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let pull = &self.pull;
        let author = texts(cx).with("tabs.pulls.by", &[("author", &one_line(&pull.author.login))]);
        let route =
            format!("{} → {} · {author}", one_line(&pull.source_branch), one_line(&pull.target_branch));
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(Chip::state(ChipKind::Plain, &format!("#{}", pull.number)))
            .child(div().min_w_0().max_w_full().font_weight(tokens.semibold).child(title(pull, cx)))
            .child(
                div()
                    .id("route")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(route.clone())
                    .min_w_0()
                    .max_w_full()
                    .text_color(tokens.fg_dim)
                    .child(route),
            );
        let is_open = self.is_open();
        let has_stack = is_open && self.provider.has_stacks;
        let has_reviews = is_open && self.provider.has_reviews;
        div()
            .id("pull-detail")
            .test_support()
            .role(Role::Region)
            .aria_label(cx.t("tabLabels.pulls"))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(14.))
            .py(px(10.))
            .border_b_1()
            .border_color(tokens.border)
            .child(head)
            .child(self.actions(cx))
            .when(is_open && pull.is_ahead_of(self.opened_at.as_deref()), |this| {
                this.child(hint(cx.t("tabs.pulls.newCommits"), cx))
            })
            .children(self.body.clone())
            .when(has_stack, |this| this.child(self.stack(cx)))
            .when(has_reviews, |this| this.child(self.reviews(cx)))
            .child(self.comments.clone())
    }
}
