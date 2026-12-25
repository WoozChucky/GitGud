//! Comments at a host or a tracker, and the field for another one.

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, Entity, EventEmitter, FocusHandle, Focusable, Role,
    SharedString, Subscription, Task, Window,
};
use gpui_base::TestSupportExt as _;
use gud_integrations::{Comment, Discussion};
use gud_markdown::Breaks;

use super::comment_rows::{CommentRows, Frames};
use super::{one_line, time_ago, Button, FieldEvent, Markdown, TextArea};
use crate::app::{is_same, unsent, DraftKey, Moment, Unsent};
use crate::texts::{texts, Translate as _, Words};
use crate::theme::tokens;

/// A field for a text that stays until it was sent. Its text cannot be changed
/// while it is on its way.
pub struct DraftArea {
    key: DraftKey,
    area: Entity<TextArea>,
    unsent: Entity<Unsent>,
    _changes: [Subscription; 2],
}

impl EventEmitter<FieldEvent> for DraftArea {}

impl Focusable for DraftArea {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.area.focus_handle(cx)
    }
}

impl DraftArea {
    /// `label` is what the empty field says.
    pub fn new(key: DraftKey, label: impl Into<Words>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let label = label.into();
        let unsent = unsent(cx);
        let text = unsent.read(cx).text(&key);
        let area = cx.new(|cx| {
            let area = TextArea::new(label.clone(), window, cx).rows(2).placeholder(label, window, cx);
            area.set_text(text, window, cx);
            area
        });
        let changes = [
            cx.subscribe(&area, |this, area, event, cx| {
                if *event == FieldEvent::Change {
                    let (key, text) = (this.key.clone(), area.read(cx).text(cx));
                    this.unsent.update(cx, |unsent, cx| unsent.write(&key, text, cx));
                }
                cx.emit(event.clone());
            }),
            cx.observe_in(&unsent, window, |this, _, window, cx| this.follow(window, cx)),
        ];
        let mut this = Self { key, area, unsent, _changes: changes };
        this.follow(window, cx);
        this
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, is_sending) = (self.unsent.read(cx).text(&self.key), self.is_sending(cx));
        self.area.update(cx, |area, cx| {
            if area.text(cx) != text {
                area.set_text(text, window, cx);
            }
            area.state().update(cx, |state, cx| state.set_readonly(is_sending, cx));
        });
        cx.notify();
    }

    pub fn text(&self, cx: &App) -> SharedString {
        self.unsent.read(cx).text(&self.key)
    }

    pub fn is_empty(&self, cx: &App) -> bool {
        self.text(cx).trim().is_empty()
    }

    pub fn is_sending(&self, cx: &App) -> bool {
        self.unsent.read(cx).is_sending(&self.key)
    }

    /// See [`Unsent::send`]. An empty text is sent too, for an approval needs none:
    /// whoever wants one asks [`is_empty`](Self::is_empty).
    pub fn send<T: 'static>(
        &self,
        send: impl FnOnce(String, &mut App) -> Task<Result<T, String>>,
        then: impl FnOnce(T, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        self.unsent.update(cx, |unsent, cx| unsent.send(&self.key, send, then, cx))
    }
}

impl Render for DraftArea {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.area.clone()
    }
}

/// What the comments of a host or a tracker are called.
#[derive(Clone)]
pub struct CommentTexts {
    /// There are none.
    pub empty: SharedString,
    pub placeholder: SharedString,
    pub send: SharedString,
}

type Send = Rc<dyn Fn(String, &mut App) -> Task<Result<Comment, String>>>;

/// Something was sent, and shows already. Time to ask for the list again.
pub struct Commented;

/// The comments and the field for a new one. What was sent shows until a list
/// has it, which may take a moment. When none does after a while it was deleted.
pub struct Comments {
    id: &'static str,
    texts: CommentTexts,
    /// Those of the server; None until they are there.
    comments: Option<Vec<(Comment, Entity<Markdown>)>>,
    /// It has older ones too, which it did not give.
    has_more: bool,
    /// When they were asked for.
    asked: Option<Moment>,
    /// Sent from here or from another view of the same thing.
    sent: Vec<(Moment, Comment, Entity<Markdown>)>,
    /// The last one of them, also when a list has it by now.
    last_sent: Option<Moment>,
    error: Option<SharedString>,
    is_plain: bool,
    frames: Frames,
    draft: Entity<DraftArea>,
    send: Send,
    _changes: [Subscription; 2],
}

impl EventEmitter<Commented> for Comments {}

impl Focusable for Comments {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.draft.focus_handle(cx)
    }
}

impl Comments {
    /// `send` gets a comment without blanks around it, and answers with what the
    /// server made of it.
    pub fn new(
        id: &'static str,
        key: DraftKey,
        texts: CommentTexts,
        send: impl Fn(String, &mut App) -> Task<Result<Comment, String>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = cx.new(|cx| DraftArea::new(key, texts.placeholder.clone(), window, cx));
        let changes = [
            cx.subscribe(&draft, |this, _, event, cx| {
                if *event == FieldEvent::Submit {
                    this.submit(cx);
                }
            }),
            cx.observe(&draft, |_, _, cx| cx.notify()),
        ];
        Self {
            id,
            texts,
            comments: None,
            has_more: false,
            asked: None,
            sent: Vec::new(),
            last_sent: None,
            error: None,
            is_plain: false,
            frames: Frames::default(),
            draft,
            send: Rc::new(send),
            _changes: changes,
        }
    }

    /// For a tracker that writes no Markdown.
    pub fn plain(mut self) -> Self {
        self.is_plain = true;
        self
    }

    /// What the server has, and the [moment](Moment::now) right before it was
    /// asked. An answer that comes after a later one is ignored. A comment that
    /// is the same as before keeps what is selected in it.
    pub fn set(&mut self, asked: Moment, comments: impl Into<Discussion>, cx: &mut Context<Self>) {
        if self.asked.is_some_and(|last| last > asked) {
            return;
        }
        self.follow(cx);
        let Discussion { comments, has_more } = comments.into();
        self.asked = Some(asked);
        self.has_more = has_more;
        self.error = None;
        // The first ones may be gone, such as when only the newest are given. The
        // server may give several the same id.
        let mut before: HashMap<String, VecDeque<_>> = HashMap::new();
        let sent = self.sent.iter().map(|(_, comment, text)| (comment.clone(), text.clone()));
        for (comment, text) in self.comments.take().unwrap_or_default().into_iter().chain(sent) {
            before.entry(comment.id).or_default().push_back((comment.body, text));
        }
        let draft = self.draft.read(cx);
        let (unsent, key) = (draft.unsent.clone(), draft.key.clone());
        unsent.update(cx, |unsent, _| {
            unsent.forget_arrived(&key, asked, &comments);
            self.sent.retain(|(at, sent, _)| !unsent.is_told_by(asked, &comments, *at, sent));
        });
        let shown = comments.into_iter().map(|comment| {
            let same = before.get_mut(&comment.id).and_then(VecDeque::pop_front);
            let text = same.filter(|(body, _)| *body == comment.body).map(|(_, text)| text);
            let text = text.unwrap_or_else(|| self.read(&comment, cx));
            (comment, text)
        });
        self.comments = Some(shown.collect());
        cx.notify();
    }

    /// Takes over what arrived since.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let draft = self.draft.read(cx);
        let arrived = draft.unsent.read(cx).arrived(&draft.key).iter();
        let new: Vec<_> = arrived.filter(|(at, _)| Some(*at) > self.last_sent).cloned().collect();
        for (at, comment) in new {
            let text = self.read(&comment, cx);
            self.sent.push((at, comment, text));
            self.last_sent = Some(at);
        }
    }

    /// Those of the server, and below them what was sent since.
    fn shown(&self) -> impl Iterator<Item = (&Comment, &Entity<Markdown>)> {
        let sent = self.sent.iter().filter(|(_, comment, _)| !self.has_come(comment));
        let all = self.comments.iter().flatten().map(|(comment, text)| (comment, text));
        all.chain(sent.map(|(_, comment, text)| (comment, text)))
    }

    fn has_come(&self, sent: &Comment) -> bool {
        self.comments.iter().flatten().any(|(comment, _)| is_same(comment, sent))
    }

    /// They could not be read. Those that are there stay.
    pub fn fail(&mut self, error: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(error.into());
        cx.notify();
    }

    pub fn draft(&self) -> &Entity<DraftArea> {
        &self.draft
    }

    fn read(&self, comment: &Comment, cx: &mut Context<Self>) -> Entity<Markdown> {
        let (body, is_plain) = (comment.body.clone(), self.is_plain);
        cx.new(|cx| {
            let text =
                if is_plain { Markdown::plain(body, cx) } else { Markdown::new(body, Breaks::Kept, cx) };
            text.small(cx)
        })
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.draft.read(cx).is_empty(cx) {
            return;
        }
        let (send, this) = (self.send.clone(), cx.weak_entity());
        let key = self.draft.read(cx).key.clone();
        let then = move |comment: Comment, cx: &mut App| {
            // Whoever shows this by then, which need not be this view any more.
            unsent(cx).update(cx, |unsent, cx| unsent.has_arrived(key, comment, cx));
            let _ = this.update(cx, |_, cx| cx.emit(Commented));
        };
        self.draft.update(cx, |draft, cx| draft.send(move |text, cx| send(text, cx), then, cx));
    }
}

fn hint(id: &'static str, text: SharedString, cx: &App) -> gpui::Div {
    let line = div().id(id).test_support().role(Role::Label).aria_label(text.clone());
    div().text_color(tokens(cx).fg_dim).child(line.child(text))
}

/// Known by its place, for the server may give several the same id. A screen
/// reader only knows of those that are drawn, so it is told which one this is.
fn row(at: usize, count: usize, (comment, text): (&Comment, &Entity<Markdown>), cx: &App) -> AnyElement {
    let tokens = tokens(cx);
    let head = format!("{} · {}", one_line(&comment.author.login), time_ago(&comment.created_at, cx));
    div()
        .id(("comment", at))
        .role(Role::ListItem)
        .aria_position_in_set(at + 1)
        .aria_size_of_set(count)
        .px(px(10.))
        .py(px(6.))
        .border_1()
        .border_color(tokens.border)
        .rounded(tokens.radius_sm)
        .child(hint("head", head.into(), cx).mb(px(4.)).text_size(px(12.)))
        .child(text.clone())
        .into_any_element()
}

impl Render for Comments {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow(cx);
        let is_empty = self.comments.as_ref().is_some_and(Vec::is_empty) && self.sent.is_empty();
        let bodies: Vec<_> = self.shown().map(|(_, text)| text.clone()).collect();
        let this = cx.weak_entity();
        let comments = (!bodies.is_empty()).then(|| {
            let count = bodies.len();
            let rows = CommentRows::new(bodies, self.frames.clone(), move |at, cx| {
                let this = this.upgrade();
                let row =
                    this.and_then(|this| this.read(cx).shown().nth(at).map(|one| row(at, count, one, cx)));
                row.unwrap_or_else(|| gpui::Empty.into_any_element())
            });
            div().id("list").role(Role::List).child(rows)
        });
        let count = self.comments.as_ref().filter(|_| self.has_more).map(Vec::len);
        let more = count.map(|count| {
            let text = match count {
                0 => cx.t("common.olderComments"),
                _ => texts(cx).with("common.moreComments", &[("n", &count)]).into(),
            };
            hint("more", text, cx)
        });
        let is_sending = self.draft.read(cx).is_sending(cx);
        let send = Button::new("send", self.texts.send.clone())
            .resting(is_sending)
            .on_click(cx.listener(|this, _, _, cx| this.submit(cx)));
        div()
            .id(ElementId::from(self.id))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(self.error.clone().map(|error| hint("error", error, cx)))
            .children(more)
            .when(is_empty && !self.has_more, |this| this.child(hint("empty", self.texts.empty.clone(), cx)))
            .children(comments)
            .child(draft_row(&self.draft).child(send))
    }
}

/// A field that shares its row with its buttons, or has one of its own when
/// there is not enough room.
pub fn draft_row(draft: &Entity<DraftArea>) -> gpui::Div {
    let field = div().flex_grow(1.).flex_shrink(1.).flex_basis(px(180.)).min_w_0().child(draft.clone());
    div().flex().flex_wrap().items_end().gap(px(8.)).child(field)
}
