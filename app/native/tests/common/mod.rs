//! A window without a screen, and what a user does to it.

#![allow(dead_code)] // each file of tests takes what it needs

pub mod host;
pub mod place;
pub mod whole;

use std::cell::RefCell;
use std::time::Duration;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use futures::StreamExt as _;
use gitgud_native::app::actions::Browser;
use gitgud_native::spelling::{self, Answers, Ask, Dictionary, Script};
use gitgud_native::{frame::Frame, overlay, texts, ui};
use gpui_kit::test::{ClickOptions, ElementSnapshot, TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{
    point, px, size, AnyWindowHandle, App, AppContext, Bounds, Context, ElementId, Entity, Focusable,
    MouseButton, Pixels, PlatformInput, Point, Render, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, Window,
};

/// Knows three words.
struct Few;

impl Dictionary for Few {
    fn script(&self) -> Script {
        Script::Latin
    }
    fn is_right(&self, word: &str) -> bool {
        ["the", "wrong", "word"].contains(&word.to_lowercase().as_str())
    }
    fn guesses(&self, _: &str) -> Vec<String> {
        vec!["wrong".into(), "word".into()]
    }
    fn learn(&self, _: &str) {}
}

/// From now on the spelling is checked, but nothing asks Windows.
pub fn has_dictionary(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let work = |mut asks: UnboundedReceiver<Ask>, answers: UnboundedSender<Answers>, cx: &mut App| {
            let work = async move {
                while let Some(ask) = asks.next().await {
                    let _ = answers.unbounded_send(spelling::answer(ask, &[Box::new(Few)]));
                }
            };
            cx.background_executor().spawn(work).detach();
        };
        spelling::init(work, cx);
    });
}

thread_local! {
    /// The pages that the test on this thread has opened. None gets further.
    static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub struct Ui<'a> {
    pub cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
}

impl<'a> Ui<'a> {
    /// A window of 1000 by 700 pixels with this content. A screen reader
    /// listens, so that every picture any test comes to also makes the tree for
    /// it: GPUI panics when something has a name twice, or two have the focus.
    pub fn open<V: Render + Focusable>(
        cx: &'a mut TestAppContext,
        content: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> (Self, Entity<V>) {
        let (mut ui, view) = Self::open_behind(cx, content);
        ui.with(|window, _| window.activate_window());
        (ui, view)
    }

    /// The same without the focus.
    pub fn open_behind<V: Render + Focusable>(
        cx: &'a mut TestAppContext,
        content: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> (Self, Entity<V>) {
        let mut view = None;
        cx.update(|cx| {
            ui::init(cx);
            texts::init(Some("en"), cx);
            cx.set_global(Browser(|url| {
                OPENED.with_borrow_mut(|opened| opened.push(url));
                Ok(())
            }));
        });
        OPENED.take();
        let window = cx.open_window(size(px(1000.), px(700.)), |window, cx| {
            let content = cx.new(|cx| content(window, cx));
            view = Some(content.clone());
            Frame::root(content, window, cx)
        });
        let mut ui = Self { cx, window: window.into() };
        ui.be_heard();
        (ui, view.unwrap())
    }

    /// Does something, and everything that follows from it.
    pub fn with<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let result = self.cx.update_window(self.window, |_, window, cx| act(window, cx)).unwrap();
        self.settle();
        result
    }

    /// The same with the next picture, and without what other threads do for it.
    pub fn at_once<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let result = self.cx.update_window(self.window, |_, window, cx| act(window, cx)).unwrap();
        self.cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
        result
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
        self.cx.run_until_parked();
    }

    /// Tells the window of something and draws only if that asks for it.
    pub fn send(&mut self, event: PlatformInput, then_wait: u64) {
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        self.cx.executor().advance_clock(Duration::from_millis(then_wait));
        self.cx.run_until_parked();
    }

    /// How long the window's own thread takes for something and for the picture
    /// after it. Nothing that waits is done before or after that.
    pub fn time(&mut self, act: impl FnOnce(&mut Window, &mut App)) -> Duration {
        let start = std::time::Instant::now();
        self.cx.update_window(self.window, |_, window, cx| act(window, cx)).unwrap();
        start.elapsed()
    }

    /// Brings the window to a screen where a pixel is this many.
    pub fn scale(&mut self, scale: f32) {
        self.cx.simulate_window_scale_factor_change(self.window, scale);
        self.settle();
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        VisualTestContext::from_window(self.window, self.cx).simulate_resize(size(px(width), px(height)));
        self.settle();
    }

    /// How long the picture after another width takes.
    pub fn time_width(&mut self, width: f32) -> Duration {
        let test = VisualTestContext::from_window(self.window, self.cx);
        let start = std::time::Instant::now();
        test.simulate_resize(size(px(width), px(700.)));
        start.elapsed()
    }

    /// Looks at the last picture that the window has drawn by itself.
    pub fn as_drawn<R>(&mut self, look: impl FnOnce(&mut Window) -> R) -> R {
        self.cx.update_window(self.window, |_, window, _| look(window)).unwrap()
    }

    /// Where something is after that, in the pictures that the window has drawn
    /// by itself.
    pub fn resize_and_find(&mut self, width: f32, height: f32, id: &'static str) -> Bounds<Pixels> {
        VisualTestContext::from_window(self.window, self.cx).simulate_resize(size(px(width), px(height)));
        self.cx.update_window(self.window, |_, window, _| window.find(id).bounds()).unwrap()
    }

    pub fn wait(&mut self, milliseconds: u64) {
        self.cx.executor().advance_clock(Duration::from_millis(milliseconds));
        self.settle();
    }

    pub fn press(&mut self, key: &str) {
        self.with(|window, cx| window.press(key, cx));
    }

    pub fn write(&mut self, text: &str) {
        self.with(|window, cx| window.input(text, cx));
    }

    /// Presses what has this name.
    pub fn click(&mut self, label: &str) {
        let at = self.find(label).bounds().center();
        self.click_at(at);
    }

    pub fn click_at(&mut self, at: Point<Pixels>) {
        self.with(|window, cx| window.pointer_move(at, None, cx));
        self.with(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
        self.with(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    }

    pub fn move_to(&mut self, at: Point<Pixels>) {
        self.with(|window, cx| window.pointer_move(at, None, cx));
    }

    /// Turns the wheel, by so many pixels upwards.
    pub fn wheel(&mut self, position: Point<Pixels>, by: f32) {
        let delta = ScrollDelta::Pixels(point(px(0.), px(by)));
        let event = PlatformInput::Scroll(ScrollEvent { position, delta, ..ScrollEvent::default() });
        self.with(|window, cx| window.dispatch_event(event, cx));
    }

    pub fn double_click(&mut self, id: &'static str) {
        self.with(|window, cx| window.click_with_options(id, ClickOptions::new().with_count(2), cx));
    }

    pub fn find(&mut self, label: &str) -> ElementSnapshot {
        self.with(|window, _| window.find_by_label(label))
    }

    pub fn has(&mut self, label: &str) -> bool {
        self.with(|window, _| !window.find_all_by_label(label).is_empty())
    }

    pub fn elements(&mut self) -> Vec<ElementSnapshot> {
        self.with(|window, _| window.elements())
    }

    /// What the tooltips say that can be seen.
    pub fn tooltips(&mut self) -> Vec<String> {
        let elements = self.elements();
        let ids = elements.iter().filter_map(|element| element.path().last());
        let tooltip = ElementId::from("tooltip");
        ids.filter_map(|id| match id {
            ElementId::NamedChild(of, text) if **of == tooltip => Some(text.to_string()),
            _ => None,
        })
        .collect()
    }

    /// From now on a screen reader listens.
    fn be_heard(&mut self) {
        let window = self.window;
        VisualTestContext::from_window(window, self.cx).simulate_accessibility_activation();
    }

    /// What it gets of the rows of the history, from the top. They are no
    /// elements.
    pub fn told_rows(&mut self) -> Vec<serde_json::Value> {
        let tree = self.with(|window, _| window.debug_a11y_tree_json()).unwrap();
        let mut tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
        let nodes = tree["nodes"].as_object_mut().unwrap().values_mut();
        let rows = nodes.filter(|node| node["synthetic"] == true).map(|node| node["aria"].take());
        let mut rows: Vec<_> = rows.filter(|node| node["role"] == "ListBoxOption").collect();
        rows.sort_by_key(|row| row["position_in_set"].as_u64());
        rows
    }

    /// What a screen reader gets beside the name of this.
    pub fn described(&mut self, name: &str) -> Option<String> {
        let tree = self.with(|window, _| window.debug_a11y_tree_json()).unwrap();
        let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
        let mut nodes = tree["nodes"].as_object().unwrap().values().map(|node| &node["aria"]);
        let node = nodes.find(|node| node["label"] == name && node["description"].is_string())?;
        node["description"].as_str().map(str::to_owned)
    }

    /// The names of what has the focus.
    pub fn focused(&mut self) -> Vec<String> {
        let elements = self.elements().into_iter();
        let focused = elements.filter(|element| element.try_focused() == Ok(Some(true)));
        focused.filter_map(|element| element.label().map(str::to_owned)).collect()
    }

    /// What has the focus. It has to be in view.
    pub fn on(&mut self) -> ElementSnapshot {
        let elements = self.elements().into_iter().filter(|element| element.label().is_some());
        let mut focused = elements.filter(|element| element.try_focused() == Ok(Some(true)));
        let on = focused.next().expect("something has the focus");
        assert!(on.visible(), "{on:?} has the keyboard and is not in view");
        on
    }

    /// Presses Tab until this has the focus.
    pub fn tab_to(&mut self, label: &str) {
        for _ in 0..30 {
            if self.focused() == [label] {
                return;
            }
            self.press("tab");
        }
        panic!("Tab does not reach {label}");
    }

    /// The pages that were opened in the browser since the last time.
    pub fn opened(&mut self) -> Vec<String> {
        OPENED.take()
    }

    pub fn is_open(&mut self) -> bool {
        self.with(|_, cx| overlay::is_open(cx))
    }
}
