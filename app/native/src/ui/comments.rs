//! Comments at a host or a tracker, and the field for another one.

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, App, ElementId, Entity, EventEmitter, FocusHandle, Focusable, SharedString,
    Subscription, Task, Window,
};
use gud_integrations::Comment;
use gud_markdown::Breaks;

use super::{one_line, time_ago, Button, FieldEvent, Markdown, TextArea};
use crate::app::{unsent, DraftKey, Unsent};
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
    pub fn new(
        key: DraftKey,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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

    /// See [`Unsent::send`]. The keyboard stays here: the button that was
    /// pressed is disabled meanwhile.
    pub fn send<T: 'static>(
        &self,
        send: impl FnOnce(String, &mut App) -> Task<Result<T, String>>,
        then: impl FnOnce(T, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.area.focus_handle(cx).focus(window, cx);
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

/// Something was sent, and is in the list already.
pub struct Commented;

/// The comments and the field for a new one.
pub struct Comments {
    id: &'static str,
    texts: CommentTexts,
    /// None until they are there.
    comments: Option<Vec<(Comment, Entity<Markdown>)>>,
    error: Option<SharedString>,
    is_plain: bool,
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
            cx.subscribe_in(&draft, window, |this, _, event, window, cx| {
                if *event == FieldEvent::Submit {
                    this.submit(window, cx);
                }
            }),
            cx.observe(&draft, |_, _, cx| cx.notify()),
        ];
        Self {
            id,
            texts,
            comments: None,
            error: None,
            is_plain: false,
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

    /// What the server has. A comment that is the same as before keeps what is
    /// selected in it.
    pub fn set(&mut self, comments: Vec<Comment>, cx: &mut Context<Self>) {
        self.error = None;
        let mut before = self.comments.take().unwrap_or_default().into_iter();
        let shown = comments.into_iter().map(|comment| {
            let text = before.next().filter(|(old, _)| old.id == comment.id && old.body == comment.body);
            let text = text.map(|(_, text)| text).unwrap_or_else(|| self.read(&comment, cx));
            (comment, text)
        });
        self.comments = Some(shown.collect());
        cx.notify();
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

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.read(cx).is_empty(cx) {
            return;
        }
        let (send, this) = (self.send.clone(), cx.weak_entity());
        let then = move |comment: Comment, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                // It may have been read together with all others by now.
                let mut comments = this.comments.take().unwrap_or_default();
                if comments.iter().all(|(known, _)| known.id != comment.id) {
                    let text = this.read(&comment, cx);
                    comments.push((comment, text));
                }
                this.comments = Some(comments);
                cx.emit(Commented);
                cx.notify();
            });
        };
        self.draft.update(cx, |draft, cx| draft.send(move |text, cx| send(text, cx), then, window, cx));
    }
}

impl Render for Comments {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let hint = |text: SharedString| div().text_color(tokens.fg_dim).child(text);
        let is_empty = self.comments.as_ref().is_some_and(Vec::is_empty);
        // The server may give several the same number.
        let comments = self.comments.iter().flatten().enumerate().map(|(at, (comment, text))| {
            let head = format!("{} · {}", one_line(&comment.author.login), time_ago(&comment.created_at, cx));
            div()
                .id(("comment", at))
                .px(px(10.))
                .py(px(6.))
                .border_1()
                .border_color(tokens.border)
                .rounded(tokens.radius_sm)
                .child(hint(head.into()).mb(px(4.)).text_size(px(12.)))
                .child(text.clone())
        });
        let is_sending = self.draft.read(cx).is_sending(cx);
        let send = Button::new("send", self.texts.send.clone())
            .disabled(is_sending)
            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)));
        div()
            .id(ElementId::from(self.id))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(self.error.clone().map(&hint))
            .when(is_empty, |this| this.child(hint(self.texts.empty.clone())))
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
