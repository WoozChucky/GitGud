//! The comments of a discussion: see [`rows`](super::rows). How high one is
//! comes from its text, which is measured ahead.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;

use gpui::{px, AnyElement, App, Entity, EntityId, IntoElement, Pixels, Window};

use super::rows::{InView, Listed, Reading};
use super::Markdown;

/// Of the space and the line on both sides of a text.
const BESIDE: Pixels = px(22.);

type Draw = Box<dyn Fn(usize, &mut App) -> AnyElement>;

/// How high what stands around the text of a comment usually is.
const AROUND: Pixels = px(38.);
/// So much of a discussion is measured before it is in view, in microseconds.
const MEASURED_AHEAD: u32 = 40_000;

/// What is known from the last pictures.
#[derive(Clone, Default)]
pub(super) struct Frames {
    /// How high what stands around the texts is that were drawn: a long name
    /// takes more lines.
    around: Rc<RefCell<HashMap<EntityId, Pixels>>>,
    reading: Rc<Reading>,
}

impl Frames {
    fn around(&self, text: &Entity<Markdown>) -> Pixels {
        self.around.borrow().get(&text.entity_id()).copied().unwrap_or(AROUND)
    }

    fn learn(&self, text: &Entity<Markdown>, around: Pixels) {
        if (self.around(text) - around).abs() > px(0.5) {
            self.around.borrow_mut().insert(text.entity_id(), around);
        }
    }

    fn forget_all_but(&self, texts: &[Entity<Markdown>]) {
        let mut known = self.around.borrow_mut();
        if known.len() > texts.len() {
            known.retain(|id, _| texts.iter().any(|text| text.entity_id() == *id));
        }
    }
}

pub(super) struct CommentRows {
    texts: Vec<Entity<Markdown>>,
    frames: Frames,
    draw: Draw,
}

impl CommentRows {
    /// `draw` gets the place of a comment among the `texts`.
    pub fn new(
        texts: Vec<Entity<Markdown>>,
        frames: Frames,
        draw: impl Fn(usize, &mut App) -> AnyElement + 'static,
    ) -> Self {
        frames.forget_all_but(&texts);
        Self { texts, frames, draw: Box::new(draw) }
    }
}

impl IntoElement for CommentRows {
    type Element = InView<Self>;

    fn into_element(self) -> InView<Self> {
        InView { id: "comments", reading: self.frames.reading.clone(), listed: Rc::new(self) }
    }
}

impl Listed for CommentRows {
    const GAP: Pixels = px(8.);

    fn count(&self) -> usize {
        self.texts.len()
    }

    fn key(&self, at: usize) -> u64 {
        self.texts.get(at).map_or(0, |text| text.entity_id().as_u64())
    }

    fn height(&self, at: usize, width: Pixels, window: &mut Window, cx: &mut App) -> Pixels {
        let Some(text) = self.texts.get(at) else { return px(0.) };
        Markdown::measured(text, width - BESIDE, false, window, cx) + self.frames.around(text)
    }

    fn learn(&self, at: usize, width: Pixels, height: Pixels, window: &mut Window, cx: &mut App) {
        if let Some(text) = self.texts.get(at) {
            self.frames.learn(text, height - Markdown::measured(text, width - BESIDE, false, window, cx));
        }
    }

    fn measure(&self, width: Pixels, window: &mut Window, cx: &mut App) -> bool {
        let (mut spent, mut goes_on) = (0u32, false);
        for text in &self.texts {
            if width <= BESIDE || spent >= MEASURED_AHEAD {
                break;
            }
            Markdown::measured(text, width - BESIDE, true, window, cx);
            spent = spent.saturating_add(text.read(cx).cost());
            goes_on |= !text.read(cx).is_measured();
        }
        goes_on
    }

    /// The window would take the keyboard and a selection for gone, and Tab goes
    /// to the next one with a link, however far away that is.
    fn besides(&self, seen: &Range<usize>, window: &Window, cx: &App) -> BTreeSet<usize> {
        let has_links = |at: &usize| self.texts.get(*at).is_some_and(|text| text.read(cx).has_links());
        let around = |from: usize, to: usize| {
            let above = (0..from).rev().find(has_links);
            above.into_iter().chain((to..self.texts.len()).find(has_links))
        };
        let mut besides = BTreeSet::from_iter(around(seen.start, seen.end));
        // Who comes from outside begins at one end.
        besides.extend((0..self.texts.len()).find(has_links));
        besides.extend((0..self.texts.len()).rev().find(has_links));
        let mut selected: Option<Range<usize>> = None;
        for (at, text) in self.texts.iter().enumerate() {
            let text = text.read(cx);
            if text.has_keyboard(window) {
                besides.extend(around(at, at + 1));
                besides.insert(at);
            }
            if text.has_selection() {
                selected = Some(selected.map_or(at, |range| range.start)..at + 1);
            }
        }
        // Whoever scrolls far at once has selected what is between as well.
        besides.extend(selected.into_iter().flatten());
        besides
    }

    fn draw(&self, at: usize, _: &mut Window, cx: &mut App) -> AnyElement {
        (self.draw)(at, cx)
    }
}
