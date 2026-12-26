//! Questions that Git itself asks: for a password, for the steps of a rebase,
//! for a message. A Git process waits for each, so they are above every dialog,
//! and passwords are above the other two.

use std::collections::{HashSet, VecDeque};

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, FocusHandle, Focusable as _, ListAlignment,
    ListState, Pixels, SharedString, Subscription, WeakEntity, Window,
};
use gpui_base::Scrollbar;
use gud_app::editor::MessageInfo;
use gud_app::prompts::PromptInfo;
use gud_app::rebase::TodoInfo;
use gud_app::{Core, Event};
use gud_git::ops::rebase::TodoLine;

use crate::app::{tell_error, AppModel};
use crate::clipboard;
use crate::overlay::{self, actions, title, Modal, ModalId};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    mono, tab_list, Button, Checkbox, FieldEvent, Press, Select, SelectEvent, SelectOption, TabRows,
    TextArea, TextField, SCROLLBAR,
};

/// The kinds, by what covers what.
const KINDS: usize = 3;
/// Below all of them: a message Git did not wait for.
const UNSENT: usize = 0;

/// The kind of a question for a name, which may be seen. All others are secret.
const USERNAME: &str = "u";

/// How an error of the core begins when nobody waits for the answer.
const NOBODY_WAITS: &str = "no pending ";

#[derive(Clone)]
enum Question {
    Todo(TodoInfo),
    Message(MessageInfo),
    Credential(PromptInfo),
}

impl Question {
    fn rank(&self) -> usize {
        match self {
            Self::Todo(_) => 0,
            Self::Message(_) => 1,
            Self::Credential(_) => 2,
        }
    }

    /// What a password belongs to. Without it there is nothing to find it
    /// again by, and so nothing to remember.
    fn target(&self) -> Option<&str> {
        match self {
            Self::Credential(info) => info.url_or_key.as_deref(),
            _ => None,
        }
    }

    fn session(&self) -> &str {
        match self {
            Self::Todo(info) => &info.session_id,
            Self::Message(info) => &info.session_id,
            Self::Credential(info) => &info.session_id,
        }
    }
}

enum Answer {
    Cancel,
    Todo { order: Vec<usize>, actions: Vec<String> },
    Message(String),
    Credential(String),
}

/// Questions of one kind, one at a time in the order they came.
#[derive(Default)]
struct Queue {
    waiting: VecDeque<(u64, Question)>,
    /// Which of them is on the screen.
    shown: Option<(u64, ModalId)>,
    /// Its answer is on the way. Another press must not answer the next one.
    is_settling: bool,
}

pub struct Prompts {
    queues: [Queue; KINDS],
    count: u64,
    /// Whether to keep the next password; as it was left the last time.
    remember: bool,
    /// Sessions whose last question nobody waits for any more.
    gone: HashSet<String>,
    /// The message on the screen, unless it was cancelled.
    message: Option<Entity<Message>>,
    _events: Subscription,
}

impl Prompts {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let events = cx.subscribe_in(&model, window, |this, _, event: &Event, window, cx| {
            let question = match event {
                Event::Prompt(info) => Question::Credential(info.clone()),
                Event::EditorMessage(info) => Question::Message(info.clone()),
                Event::RebaseTodo(info) => Question::Todo(info.clone()),
                Event::PromptGone { session_id } => return this.end(session_id, window, cx),
                _ => return,
            };
            this.receive(question, true, window, cx);
        });
        // What Git asked before anybody listened.
        let core = model.read(cx).bridge().core().clone();
        let pending = core.run(|core| async move {
            let mut all: Vec<Question> = Vec::new();
            all.extend(core.rebase_todo_pending().await?.into_iter().map(Question::Todo));
            all.extend(core.editor_pending().await?.into_iter().map(Question::Message));
            all.extend(core.prompt_pending().await?.into_iter().map(Question::Credential));
            Ok(all)
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(pending) = pending.await else { return }; // later ones still come
            let _ = this.update_in(cx, |this, window, cx| {
                for question in pending {
                    this.receive(question, false, window, cx);
                }
            });
        })
        .detach();
        Self {
            queues: Default::default(),
            count: 0,
            remember: true,
            gone: HashSet::new(),
            message: None,
            _events: events,
        }
    }

    fn queue(&mut self, rank: usize) -> &mut Queue {
        let [todo, message, credential] = &mut self.queues;
        match rank {
            0 => todo,
            1 => message,
            _ => credential,
        }
    }

    /// The same session again starts over with what it brings now: the old
    /// content must not be sent in its place.
    fn receive(&mut self, question: Question, is_news: bool, window: &mut Window, cx: &mut Context<Self>) {
        if is_news {
            self.gone.remove(question.session());
        } else if self.gone.contains(question.session()) {
            return;
        }
        self.count += 1;
        let (number, rank) = (self.count, question.rank());
        let queue = self.queue(rank);
        let same = queue.waiting.iter_mut().find(|(_, other)| other.session() == question.session());
        match same {
            Some(same) if is_news => *same = (number, question),
            Some(_) => return,
            None => queue.waiting.push_back((number, question)),
        }
        self.show(rank, window, cx);
    }

    /// Git or its helper hung up, or the time ran out.
    fn end(&mut self, session: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.gone.insert(session.to_owned());
        for rank in 0..KINDS {
            let queue = self.queue(rank);
            let is_it = |(_, question): &(u64, Question)| question.session() == session;
            let is_shown = queue.waiting.front().is_some_and(is_it);
            queue.waiting.retain(|waiting| !is_it(waiting));
            if is_shown {
                self.tell_gone(rank, window, cx);
                self.show(rank, window, cx);
            }
        }
    }

    /// What is on the screen cannot be answered. A message somebody wrote is
    /// kept, to be copied.
    fn tell_gone(&mut self, rank: usize, window: &mut Window, cx: &mut Context<Self>) {
        tell_error(cx.t("prompts.gone"), cx);
        let message = self.message.take().filter(|_| rank == 1);
        if let Some(text) = message.and_then(|message| message.read(cx).typed(cx)) {
            show_unsent(text, window, cx);
        }
    }

    fn show(&mut self, rank: usize, window: &mut Window, cx: &mut Context<Self>) {
        let remember = self.remember;
        let queue = self.queue(rank);
        let first = queue.waiting.front().cloned();
        if queue.shown.map(|(number, _)| number) == first.as_ref().map(|(number, _)| *number) {
            return;
        }
        let old = queue.shown.take().map(|(_, id)| id);
        if rank == 1 {
            self.message = None;
        }
        let new = first.map(|(number, question)| {
            let (modal, message) = dialog(cx.weak_entity(), question, remember, window, cx);
            self.message = message.or(self.message.take());
            (number, modal)
        });
        // The new one first, so that the keyboard never leaves this layer.
        if let Some((number, modal)) = new {
            let id = overlay::show_prompt(UNSENT + 1 + rank, modal, window, cx);
            self.queue(rank).shown = Some((number, id));
        }
        if let Some(old) = old {
            overlay::close_prompt(old, window, cx);
        }
    }

    fn settle(&mut self, rank: usize, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let remember = self.remember;
        let queue = self.queue(rank);
        let Some((number, question)) = queue.waiting.front().filter(|_| !queue.is_settling) else { return };
        let (number, session) = (*number, question.session().to_owned());
        let remember = remember && question.target().is_some();
        queue.is_settling = true;
        if matches!((&answer, rank), (Answer::Cancel, 1)) {
            self.message = None;
        }
        cx.notify();
        let core = AppModel::get(cx).read(cx).bridge().core().clone();
        let of = session.clone();
        let answered = core.run(move |core| send(core, rank, of, answer, remember));
        cx.spawn_in(window, async move |this, cx| {
            let answered = answered.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // It is off the list either way.
                match answered {
                    Err(_) if this.gone.contains(&session) => {} // which was told
                    Err(error) if error.starts_with(NOBODY_WAITS) => this.tell_gone(rank, window, cx),
                    Err(error) => tell_error(error, cx),
                    Ok(()) => {}
                }
                let queue = this.queue(rank);
                queue.is_settling = false;
                queue.waiting.retain(|(other, _)| *other != number);
                this.show(rank, window, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

async fn send(
    core: Core,
    rank: usize,
    session: String,
    answer: Answer,
    remember: bool,
) -> Result<(), String> {
    match (answer, rank) {
        (Answer::Todo { order, actions }, _) => core.rebase_todo_apply(session, order, actions).await,
        (Answer::Message(content), _) => core.editor_apply(session, content).await,
        (Answer::Credential(value), _) => core.prompt_answer(session, value, Some(remember)).await,
        (Answer::Cancel, 0) => core.rebase_todo_cancel(session).await,
        (Answer::Cancel, 1) => core.editor_cancel(session).await,
        (Answer::Cancel, _) => core.prompt_cancel(session).await,
    }
}

/// What the three dialogs have in common.
struct Asker {
    prompts: WeakEntity<Prompts>,
    rank: usize,
    _changes: Option<Subscription>,
}

impl Asker {
    fn new<V: 'static>(prompts: WeakEntity<Prompts>, rank: usize, cx: &mut Context<V>) -> Self {
        let changes = prompts.upgrade().map(|prompts| cx.observe(&prompts, |_, _, cx| cx.notify()));
        Self { prompts, rank, _changes: changes }
    }

    fn is_settling(&self, cx: &App) -> bool {
        let prompts = self.prompts.upgrade();
        prompts.is_some_and(|prompts| {
            prompts.read(cx).queues.get(self.rank).is_some_and(|queue| queue.is_settling)
        })
    }

    fn settle(&self, answer: Answer, window: &mut Window, cx: &mut App) {
        settle(&self.prompts, self.rank, answer, window, cx);
    }

    fn cancel(&self, cx: &App) -> Button {
        let (prompts, rank) = (self.prompts.clone(), self.rank);
        Button::new("cancel", cx.t("common.cancel"))
            .disabled(self.is_settling(cx))
            .on_click(move |_, window, cx| settle(&prompts, rank, Answer::Cancel, window, cx))
    }
}

/// From inside of an update of the dialog, which this may close.
fn settle(prompts: &WeakEntity<Prompts>, rank: usize, answer: Answer, window: &mut Window, cx: &mut App) {
    let prompts = prompts.clone();
    window.defer(cx, move |window, cx| {
        let _ = prompts.update(cx, |prompts, cx| prompts.settle(rank, answer, window, cx));
    });
}

/// What a dialog is about. A paragraph of the web page keeps this away.
fn hint(key: &'static str, cx: &App) -> gpui::Div {
    div().my(px(13.)).text_color(tokens(cx).fg_dim).child(cx.t(key))
}

/// With the view of a message, for what is written into it.
fn dialog(
    prompts: WeakEntity<Prompts>,
    question: Question,
    remember: bool,
    window: &mut Window,
    cx: &mut App,
) -> (Modal, Option<Entity<Message>>) {
    let rank = question.rank();
    let cancel = {
        let prompts = prompts.clone();
        move |window: &mut Window, cx: &mut App| settle(&prompts, rank, Answer::Cancel, window, cx)
    };
    let modal = match question {
        Question::Credential(info) => {
            let label = match info.kind.as_str() {
                USERNAME => cx.t("prompts.usernameRequired"),
                "pw" => cx.t("prompts.passwordRequired"),
                "p" => cx.t("prompts.passphraseRequired"),
                _ => cx.t("prompts.credentialRequired"),
            };
            let of = label.clone();
            let view = cx.new(|cx| Credential::new(prompts, info, of, remember, window, cx));
            let first = view.read(cx).value.focus_handle(cx);
            Modal::new(label, view, first).on_escape(cancel).flat()
        }
        Question::Message(info) => {
            let view = cx.new(|cx| Message::new(prompts, info, window, cx));
            let first = view.read(cx).content.focus_handle(cx);
            let modal = Modal::new(cx.t("editorModal.title"), view.clone(), first);
            return (modal.width(px(560.)).on_escape(cancel).flat(), Some(view));
        }
        // Without Escape: that would throw away the order made here.
        Question::Todo(info) => {
            let view = cx.new(|cx| Todo::new(prompts, info, cx));
            let first = view.read(cx).first(cx);
            Modal::new(cx.t("rebaseModal.title"), view, first).width(px(640.)).no_escape().flat()
        }
    };
    (modal, None)
}

// ---- a password ----

struct Credential {
    asker: Asker,
    title: SharedString,
    target: Option<String>,
    value: Entity<TextField>,
    remember: bool,
    _submit: Subscription,
}

impl Credential {
    fn new(
        prompts: WeakEntity<Prompts>,
        info: PromptInfo,
        title: SharedString,
        remember: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let is_secret = info.kind.as_str() != USERNAME;
        let label = title.clone();
        let value = cx.new(|cx| {
            let field = TextField::new(label, window, cx).of_git();
            if is_secret {
                field.masked(window, cx)
            } else {
                field
            }
        });
        let submit = cx.subscribe_in(&value, window, |this, _, event, window, cx| {
            if *event == FieldEvent::Submit {
                this.answer(window, cx);
            }
        });
        let asker = Asker::new(prompts, 2, cx);
        Self { asker, title, target: info.url_or_key, value, remember, _submit: submit }
    }

    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.value.read(cx).text(cx).to_string();
        self.asker.settle(Answer::Credential(value), window, cx);
    }
}

impl Render for Credential {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target = self.target.as_ref().map(|target| {
            let text = texts(cx).with("prompts.forTarget", &[("target", target)]);
            div().text_color(tokens(cx).fg_dim).child(text)
        });
        let (this, prompts) = (cx.weak_entity(), self.asker.prompts.clone());
        let remember = Checkbox::new("remember", cx.t("prompts.remember"), self.remember);
        let remember = remember.on_change(move |on, _, cx| {
            let on = *on;
            let _ = this.update(cx, |this, cx| {
                this.remember = on;
                cx.notify();
            });
            let _ = prompts.update(cx, |prompts, _| prompts.remember = on);
        });
        let remember = div().text_color(tokens(cx).fg_dim).child(remember);
        let answer = Button::new("answer", cx.t("prompts.answer"))
            .disabled(self.asker.is_settling(cx))
            .on_click(cx.listener(|this, _, window, cx| this.answer(window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title(self.title.clone(), cx))
            .children(target)
            .child(self.value.clone())
            .children(self.target.is_some().then_some(remember))
            .child(actions().child(self.asker.cancel(cx)).child(answer))
    }
}

// ---- a message ----

struct Message {
    asker: Asker,
    /// As Git had it.
    original: SharedString,
    content: Entity<TextArea>,
    _submit: Subscription,
}

impl Message {
    fn new(
        prompts: WeakEntity<Prompts>,
        info: MessageInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let label = cx.t("editorModal.title");
        let content = cx.new(|cx| {
            let area = TextArea::new(label, window, cx).of_git().rows(10);
            area.set_text(info.content, window, cx);
            area
        });
        let original = content.read(cx).text(cx);
        let submit = cx.subscribe_in(&content, window, |this, _, event, window, cx| {
            if *event == FieldEvent::Submit {
                this.apply(window, cx);
            }
        });
        Self { asker: Asker::new(prompts, 1, cx), original, content, _submit: submit }
    }

    /// What somebody wrote, if anything.
    fn typed(&self, cx: &App) -> Option<SharedString> {
        Some(self.content.read(cx).text(cx)).filter(|text| *text != self.original)
    }

    /// What is written goes to Git as it is.
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let content = self.content.read(cx).text(cx).to_string();
        self.asker.settle(Answer::Message(content), window, cx);
    }
}

impl Render for Message {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let apply = Button::new("apply", cx.t("common.apply"))
            .disabled(self.asker.is_settling(cx))
            .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title(cx.t("editorModal.title"), cx))
            .child(hint("editorModal.hint", cx))
            .child(mono(div(), cx).child(self.content.clone()))
            .child(actions().child(self.asker.cancel(cx)).child(apply))
    }
}

/// A message that was written for a Git that is gone.
struct Unsent {
    text: Entity<TextArea>,
    is_copied: bool,
    id: Option<ModalId>,
}

/// Only its button closes it: Escape was meant for the message before it.
fn show_unsent(text: SharedString, window: &mut Window, cx: &mut App) {
    let label = cx.t("editorModal.title");
    let of = label.clone();
    let view = cx.new(|cx| {
        let area = cx.new(|cx| {
            let area = TextArea::new(of, window, cx).of_git().rows(10);
            area.set_text(text, window, cx);
            area.state().clone().update(cx, |state, cx| state.set_readonly(true, cx));
            area
        });
        Unsent { text: area, is_copied: false, id: None }
    });
    let first = view.read(cx).text.focus_handle(cx);
    let modal = Modal::new(label, view.clone(), first).width(px(560.)).no_escape().flat();
    let id = overlay::show_prompt(UNSENT, modal, window, cx);
    view.update(cx, |view, _| view.id = Some(id));
}

impl Render for Unsent {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = cx.t(if self.is_copied { "toasts.copied" } else { "menu.copy" });
        let copy = Button::new("copy", copy).on_click(cx.listener(|this, _, _, cx| {
            let (text, this) = (this.text.read(cx).text(cx), cx.weak_entity());
            clipboard::copy(text, cx, move |cx| {
                let _ = this.update(cx, |this, cx| {
                    this.is_copied = true;
                    cx.notify();
                });
            });
        }));
        let close =
            Button::new("close", cx.t("common.close")).on_click(cx.listener(|this, _, window, cx| {
                if let Some(id) = this.id {
                    window.defer(cx, move |window, cx| overlay::close_prompt(id, window, cx));
                }
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title(cx.t("editorModal.title"), cx))
            .child(hint("editorModal.unsent", cx))
            .child(mono(div(), cx).child(self.text.clone()))
            .child(actions().child(copy).child(close))
    }
}

// ---- the steps of a rebase ----

const ACTIONS: [&str; 6] = ["pick", "reword", "edit", "squash", "fixup", "drop"];
/// Between two lines.
const APART: f32 = 4.;

/// One line of Git's file.
struct Line {
    line: TodoLine,
    /// Where it was.
    index: usize,
    /// Only where the user may change it.
    action: Option<Entity<Select>>,
    up: FocusHandle,
    down: FocusHandle,
}

impl Line {
    /// What only stands there is as high as its text.
    fn height(&self) -> Pixels {
        let height = match (&self.action, self.line.raw.is_empty()) {
            (Some(_), _) => 40.,
            (None, false) => 26.,
            (None, true) => 12.,
        };
        px(height)
    }
}

struct Todo {
    asker: Asker,
    lines: Vec<Line>,
    list: TabRows,
    cancel: FocusHandle,
    _chosen: Vec<Subscription>,
}

impl Todo {
    fn new(prompts: WeakEntity<Prompts>, info: TodoInfo, cx: &mut Context<Self>) -> Self {
        let mut chosen = Vec::new();
        let lines = info.lines.into_iter().enumerate().map(|(index, line)| {
            let action = line.editable.then(|| {
                let options = ACTIONS.map(|name| SelectOption::new(name, name)).to_vec();
                let now = format!("{:?}", line.action).to_lowercase();
                let select = cx.new(|cx| Select::new(line.subject.clone(), options, &now, cx));
                chosen.push(cx.subscribe(&select, |_, _, _: &SelectEvent, cx| cx.notify()));
                select
            });
            Line { line, index, action, up: cx.focus_handle(), down: cx.focus_handle() }
        });
        let lines: Vec<_> = lines.collect();
        Self {
            asker: Asker::new(prompts, 0, cx),
            list: TabRows::new(ListState::new(lines.len(), ListAlignment::Top, px(200.))),
            lines,
            cancel: cx.focus_handle(),
            _chosen: chosen,
        }
    }

    /// The first control that does something. Not the one that applies all of
    /// it, so that Enter does not do that unseen.
    fn first(&self, cx: &App) -> FocusHandle {
        let Some((at, line)) = self.lines.iter().enumerate().find(|(_, line)| line.action.is_some()) else {
            return self.cancel.clone();
        };
        match &line.action {
            _ if at > 0 => line.up.clone(),
            Some(action) if at + 1 == self.lines.len() => action.focus_handle(cx),
            _ => line.down.clone(),
        }
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.lines.iter().map(|line| line.index).collect();
        // Nothing keeps the word of a line that is not for the user.
        let action = |line: &Line| line.action.as_ref().map(|action| action.read(cx).value().to_string());
        let actions = self.lines.iter().map(|line| action(line).unwrap_or_default()).collect();
        self.asker.settle(Answer::Todo { order, actions }, window, cx);
    }

    fn row(&mut self, at: usize, is_long: bool, cx: &mut Context<Self>) -> AnyElement {
        let tokens = tokens(cx);
        let Some(line) = self.lines.get(at) else { return gpui::Empty.into_any_element() };
        let text = match (&line.action, &line.line.commit) {
            (Some(_), Some(commit)) => format!("{commit} {}", line.line.subject),
            (Some(_), None) => line.line.subject.clone(),
            (None, _) => line.line.raw.clone(),
        };
        let (up, down) = (cx.t("settings.tools.moveUp"), cx.t("settings.tools.moveDown"));
        let step = |id: &'static str, arrow: &'static str, label, focus: &FocusHandle, to: Option<usize>| {
            let mut press = Press::new(id, label);
            press.focus = Some(focus.clone());
            let disabled = to.is_none();
            press.disabled = disabled;
            press.on_click = Some(Box::new(cx.listener(move |this: &mut Self, _, _, cx| {
                if let Some(to) = to {
                    this.lines.swap(at, to);
                    this.list.list.remeasure_items(at.min(to)..at.max(to) + 1);
                    cx.notify();
                }
            })));
            press
                .element(1., tokens.radius_sm)
                .px(px(8.))
                .py(px(2.))
                .bg(tokens.btn_bg)
                .border_1()
                .border_color(tokens.border)
                .rounded(tokens.radius_sm)
                .child(arrow)
        };
        let below = Some(at + 1).filter(|below| *below < self.lines.len());
        let steps = line.action.is_some().then(|| {
            [step("up", "↑", up, &line.up, at.checked_sub(1)), step("down", "↓", down, &line.down, below)]
        });
        div()
            .id(line.index)
            .w_full()
            .when(at > 0, |this| this.pt(px(APART)))
            .when(is_long, |this| this.pr(SCROLLBAR))
            .child(
                div()
                    .h(line.height())
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .bg(tokens.bg_input)
                    .border_1()
                    .border_color(tokens.border)
                    .rounded(tokens.radius_sm)
                    .text_size(tokens.text_md)
                    .children(steps.into_iter().flatten())
                    .children(line.action.clone())
                    .child(
                        mono(div(), cx)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(line.action.is_none(), |this| this.text_color(tokens.fg_dim))
                            .child(text),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Todo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_settling = self.asker.is_settling(cx);
        let apply = Button::new("apply", cx.t("common.apply"))
            .disabled(is_settling)
            .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx)));
        // The whole dialog takes four fifths of the window at most.
        let room = (window.viewport_size().height * 0.8 - px(155.)).max(px(44.));
        let apart = px(APART * self.lines.len().saturating_sub(1) as f32);
        let all = self.lines.iter().map(Line::height).sum::<Pixels>() + apart;
        let (height, is_long) = (all.min(room), all > room);
        let of = cx.weak_entity();
        let key = move |at: usize, cx: &App| {
            let of = of.upgrade()?;
            let line = of.read(cx).lines.get(at).filter(|line| line.action.is_some())?;
            Some(SharedString::from(line.index.to_string()))
        };
        let rows = tab_list(&self.list, key, cx.processor(move |this, at, _, cx| this.row(at, is_long, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title(cx.t("rebaseModal.title"), cx))
            .child(hint("rebaseModal.hint", cx))
            .child(
                div()
                    .relative()
                    .h(height)
                    .overflow_hidden()
                    .child(rows)
                    .child(Scrollbar::vertical(&self.list.list)),
            )
            .child(actions().child(self.asker.cancel(cx).track_focus(&self.cancel)).child(apply))
    }
}
