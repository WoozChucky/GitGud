//! The comments of a discussion below each other. There can be hundreds, so
//! only those in view are drawn. They stand in something that scrolls, which
//! has other things too, so this is no list of its own.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    point, px, relative, size, AnyElement, App, AvailableSpace, Bounds, Element, ElementId, Entity, EntityId,
    GlobalElementId, InspectorElementId, LayoutId, Pixels, Style, Window,
};

use super::Markdown;

const GAP: Pixels = px(8.);
/// Of the space and the line on both sides of a text.
const BESIDE: Pixels = px(22.);

type Draw = Box<dyn Fn(usize, &mut App) -> AnyElement>;

/// How high what stands around the text of a comment usually is.
const AROUND: Pixels = px(38.);

/// The same for the comments that were drawn: a long name takes more lines.
#[derive(Clone, Default)]
pub(super) struct Frames(Rc<RefCell<HashMap<EntityId, Pixels>>>);

impl Frames {
    fn around(&self, text: &Entity<Markdown>) -> Pixels {
        self.0.borrow().get(&text.entity_id()).copied().unwrap_or(AROUND)
    }

    /// Whether this is something new.
    fn learn(&self, text: &Entity<Markdown>, around: Pixels) -> bool {
        let is_new = (self.around(text) - around).abs() > px(0.5);
        if is_new {
            self.0.borrow_mut().insert(text.entity_id(), around);
        }
        is_new
    }

    fn forget_all_but(&self, texts: &[Entity<Markdown>]) {
        let mut known = self.0.borrow_mut();
        if known.len() > texts.len() {
            known.retain(|id, _| texts.iter().any(|text| text.entity_id() == *id));
        }
    }
}

pub(super) struct CommentRows {
    texts: Rc<Vec<Entity<Markdown>>>,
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
        Self { texts: Rc::new(texts), frames, draw: Box::new(draw) }
    }

    /// Those that have to be there although nobody sees them. The window would
    /// take the keyboard and a selection for gone, and Tab goes to the next one
    /// with a link, however far away that is.
    fn besides(&self, seen: &Range<usize>, window: &Window, cx: &App) -> BTreeSet<usize> {
        let has_links = |at: &usize| self.texts.get(*at).is_some_and(|text| text.read(cx).has_links());
        let around = |from: usize, to: usize| {
            let above = (0..from).rev().find(has_links);
            above.into_iter().chain((to..self.texts.len()).find(has_links))
        };
        let mut besides = BTreeSet::from_iter(around(seen.start, seen.end));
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
}

impl Element for CommentRows {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some("comments".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let (texts, frames) = (self.texts.clone(), self.frames.clone());
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                AvailableSpace::MinContent => px(0.),
                AvailableSpace::MaxContent => px(720.),
            });
            let mut height = px(0.);
            for text in &*texts {
                height += Markdown::measured(text, width - BESIDE, window, cx) + frames.around(text) + GAP;
            }
            size(width, (height - GAP).max(px(0.)))
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let view = window.content_mask().bounds;
        let width = bounds.size.width;
        let mut rows = Vec::with_capacity(self.texts.len());
        let mut top = bounds.top();
        for text in &*self.texts {
            let height = Markdown::measured(text, width - BESIDE, window, cx) + self.frames.around(text);
            rows.push((top, height));
            top += height + GAP;
        }
        let begin = rows.partition_point(|(top, height)| *top + *height < view.top());
        let end = rows.partition_point(|(top, _)| *top <= view.bottom()).max(begin);
        let mut wanted = self.besides(&(begin..end), window, cx);
        wanted.extend(begin..end);
        let room = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
        let mut drawn = Vec::with_capacity(wanted.len());
        let mut is_new = false;
        for at in wanted {
            let (Some((top, _)), Some(text)) = (rows.get(at), self.texts.get(at)) else { continue };
            let mut element = (self.draw)(at, cx);
            let real = element.layout_as_root(room, window, cx).height;
            element.prepaint_at(point(bounds.left(), *top), window, cx);
            is_new |= self.frames.learn(text, real - Markdown::measured(text, width - BESIDE, window, cx));
            drawn.push(element);
        }
        if is_new {
            window.defer(cx, |window, _| window.refresh());
        }
        drawn
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        drawn: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for element in drawn {
            element.paint(window, cx);
        }
    }
}
