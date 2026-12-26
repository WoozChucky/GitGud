//! Markdown that others wrote: descriptions, comments, answers of the AI. It
//! can be of any length and say anything. Nothing in it is loaded or runs, and
//! a link opens only when somebody presses it.

mod lines;
mod sheet;

use std::rc::Rc;

use gpui::{
    actions, div, prelude::*, px, App, Entity, FocusHandle, Focusable, KeyBinding, Pixels, SharedString,
    Task, Window,
};
use gud_markdown::{parse, Breaks, Document};

use lines::{lines as to_lines, plain, Lines};
pub use lines::{one_line, visible};
use sheet::{Body, Look, Sheet};

use super::pace;
use super::press::{is_backwards, is_by_keyboard};
use crate::app::actions::open_web;
use crate::soon::{self, After};
use crate::texts::Translate as _;
use crate::theme::tokens;

actions!(markdown, [NextLink, PreviousLink, OpenLink]);

const CONTEXT: &str = "Markdown";

/// A longer text is read beside the interface, and is there a moment later. So
/// are short ones when there are very many.
const SHORT: usize = 4096;
/// Above the line that says that a text is shortened.
const SHORTENED: Pixels = px(10.);

pub(super) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NextLink, Some(CONTEXT)),
        KeyBinding::new("shift-tab", PreviousLink, Some(CONTEXT)),
        KeyBinding::new("enter", OpenLink, Some(CONTEXT)),
        KeyBinding::new("space", OpenLink, Some(CONTEXT)),
    ]);
}

/// As wide as its place, and as high as its text. It has to stand in something
/// that scrolls or cuts it off.
pub struct Markdown {
    text: SharedString,
    /// None when no sign in it means anything.
    breaks: Option<Breaks>,
    look: Look,
    sheet: Option<Rc<Sheet>>,
    reading: Option<Task<()>>,
    focus: FocusHandle,
    /// The link that has the keyboard, and the one under the mouse.
    at: Option<usize>,
    hovered: Option<usize>,
    is_still: bool,
}

impl Focusable for Markdown {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Markdown {
    /// In the size of a dialog: see [`Self::sized`].
    pub fn new(text: impl Into<SharedString>, breaks: Breaks, cx: &mut Context<Self>) -> Self {
        Self::of(text.into(), Some(breaks), cx)
    }

    /// For what is no Markdown, such as the comments of trackers.
    pub fn plain(text: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self::of(text.into(), None, cx)
    }

    fn of(text: SharedString, breaks: Option<Breaks>, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            text,
            breaks,
            look: Look { size: tokens(cx).text_lg, line: 1.6 },
            sheet: None,
            reading: None,
            focus: cx.focus_handle(),
            at: None,
            hovered: None,
            is_still: false,
        };
        this.read(cx);
        this
    }

    /// Another size of the text, and the height of its lines in relation to it.
    pub fn sized(mut self, size: Pixels, line: f32, cx: &mut Context<Self>) -> Self {
        self.look = Look { size, line };
        // What it says is the same, and one that is still being read asks then.
        if let Some(sheet) = self.sheet.take() {
            self.sheet = Some(Sheet::new(sheet.lines.clone(), self.look, cx.weak_entity(), cx));
        }
        self
    }

    /// As in a comment or in the description of a pull request.
    pub fn small(self, cx: &mut Context<Self>) -> Self {
        let size = tokens(cx).text_md;
        self.sized(size, 1.5, cx)
    }

    /// Only to look at, such as in a card that the mouse cannot reach.
    pub fn still(mut self) -> Self {
        self.is_still = true;
        self
    }

    /// One for as long as something with this id is drawn there, such as a card.
    pub fn kept(
        id: impl Into<gpui::ElementId>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
        make: impl FnOnce(SharedString, &mut Context<Self>) -> Self,
    ) -> Entity<Self> {
        let given: SharedString = text.to_owned().into();
        let view = window.use_keyed_state(id, cx, |_, cx| make(given, cx));
        if view.read(cx).text != text {
            let text = text.to_owned();
            view.update(cx, |view, cx| view.set(text, cx));
        }
        view
    }

    /// Another text. The old one stays until the new one is read.
    pub fn set(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        if text != self.text {
            self.text = text;
            self.read(cx);
        }
    }

    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// What it says without its signs, up to so many letters.
    pub fn said(&self, longest: usize) -> SharedString {
        self.sheet.as_ref().map(|sheet| sheet.said(longest)).unwrap_or_default()
    }

    /// How high it was in the last picture, whatever of it could be seen.
    pub fn height(&self) -> Pixels {
        self.sheet.as_ref().map_or(px(0.), |sheet| sheet.height())
    }

    /// How high it is in this width. Of a long text it is a guess until all of
    /// it was in view.
    pub(super) fn measured(
        this: &Entity<Self>,
        width: Pixels,
        ahead: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Pixels {
        let view = this.read(cx);
        let Some(sheet) = view.sheet.clone() else { return px(0.) };
        let below = if sheet.lines.shortened { SHORTENED + view.look.size * view.look.line } else { px(0.) };
        sheet.measure(width, ahead, window, cx) + below
    }

    /// Whether nothing more of it is measured until it is in view.
    pub(super) fn is_measured(&self) -> bool {
        self.sheet.as_ref().is_none_or(|sheet| sheet.is_measured())
    }

    /// To lay out all of it, in microseconds. A guess.
    pub(super) fn cost(&self) -> u32 {
        self.sheet.as_ref().map_or(0, |sheet| sheet.lines.cost)
    }

    pub(super) fn has_links(&self) -> bool {
        self.count() > 0
    }

    pub(super) fn has_keyboard(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub(super) fn has_selection(&self) -> bool {
        self.sheet.as_ref().is_some_and(|sheet| !sheet.selected().is_empty())
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let (text, breaks) = (self.text.clone(), self.breaks);
        let read = move |text: &str| -> Document {
            breaks.map_or_else(|| plain(text), |breaks| parse(text, breaks))
        };
        if text.len() <= SHORT && pace::reads(text.len(), cx) {
            self.reading = None;
            return self.has_read(to_lines(read(&text)), cx);
        }
        let read = cx.background_executor().spawn(async move { to_lines(read(&text)) });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let lines = read.await;
            let _ = this.update(cx, |this, cx| {
                this.has_read(lines, cx);
                soon::draw(After::News, cx);
            });
        }));
    }

    fn has_read(&mut self, lines: Lines, cx: &mut Context<Self>) {
        (self.at, self.hovered) = (None, None);
        self.sheet = Some(Sheet::new(Rc::new(lines), self.look, cx.weak_entity(), cx));
        cx.notify();
    }

    // ---- links ----

    fn count(&self) -> usize {
        self.sheet.as_ref().filter(|_| !self.is_still).map_or(0, |sheet| sheet.lines.links.len())
    }

    fn hover(&mut self, link: usize, over: bool, cx: &mut Context<Self>) {
        // One is left after the next one was reached.
        let now = if over { Some(link) } else { self.hovered.filter(|now| *now != link) };
        if now != self.hovered {
            self.hovered = now;
            cx.notify();
        }
    }

    fn open(&mut self, link: usize, cx: &mut Context<Self>) {
        let link = self.sheet.as_ref().and_then(|sheet| sheet.lines.links.get(link));
        if let Some(url) = link.map(|link| link.url.clone()) {
            cx.defer(move |cx| open_web(Some(url.as_str().to_owned()), cx));
        }
    }

    fn go_to(&mut self, link: Option<usize>, cx: &mut Context<Self>) {
        self.at = link.filter(|link| *link < self.count());
        if self.at.is_none() {
            // Behind the last or before the first one: on to what comes there.
            return cx.propagate();
        }
        if let Some(sheet) = &self.sheet {
            sheet.reveal.set(true);
        }
        cx.notify();
    }

    fn next(&mut self, _: &NextLink, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to(Some(self.at.map_or(0, |at| at + 1)), cx);
    }

    fn previous(&mut self, _: &PreviousLink, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to(self.at.and_then(|at| at.checked_sub(1)), cx);
    }

    fn press(&mut self, _: &OpenLink, _: &mut Window, cx: &mut Context<Self>) {
        match self.at {
            Some(link) => self.open(link, cx),
            None => cx.propagate(),
        }
    }
}

impl Render for Markdown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.count();
        if !self.focus.is_focused(window) {
            self.at = None;
        } else if self.at.is_none() && count > 0 && is_by_keyboard(cx) {
            // It has just come here.
            self.at = Some(if is_backwards(cx) { count - 1 } else { 0 });
            if let Some(sheet) = &self.sheet {
                sheet.reveal.set(true);
            }
        }
        let tokens = tokens(cx);
        let body = self.sheet.clone().map(|sheet| {
            (
                sheet.lines.shortened,
                Body {
                    sheet,
                    view: cx.weak_entity(),
                    hovered: self.hovered,
                    at: self.at,
                    focus: self.focus.clone(),
                    is_still: self.is_still,
                },
            )
        });
        let is_shortened = body.as_ref().is_some_and(|(shortened, _)| *shortened);
        div()
            .id("markdown")
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::press))
            // One stop for Tab, whichever of its links has the keyboard.
            .when(count > 0 && self.at.is_none(), |this| this.track_focus(&self.focus.clone().tab_stop(true)))
            .w_full()
            .min_w_0()
            .text_size(self.look.size)
            .line_height(gpui::relative(self.look.line))
            .text_color(tokens.fg_soft)
            .children(body.map(|(_, body)| body))
            .when(is_shortened, |this| {
                this.child(div().mt(SHORTENED).text_color(tokens.fg_faint).child(cx.t("common.shortened")))
            })
    }
}
