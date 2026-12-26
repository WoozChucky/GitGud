//! A long list whose rows have controls of their own, which are walked with Tab.
//!
//! GPUI's list has only the rows in it that are in view. What is not drawn has
//! no focus: Tab goes past it, and a control that leaves the view takes the
//! keyboard with it. So this also draws, out of sight, the rows that Tab can go
//! to next: the one with the focus, those beside it, the first and the last.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use gpui::{
    div, list, point, prelude::*, px, size, AnyElement, App, AvailableSpace, Bounds, ContentMask, ElementId,
    FocusHandle, GlobalElementId, InspectorElementId, LayoutId, ListOffset, ListState, Pixels, SharedString,
    Window,
};

use super::is_by_keyboard;

/// What a list knows from the picture before. The view keeps it.
#[derive(Clone)]
pub struct TabRows {
    pub list: ListState,
    known: Rc<Known>,
}

type Rows = HashMap<SharedString, (usize, FocusHandle)>;

#[derive(Default)]
struct Known {
    /// Around everything in a row, for those that were drawn.
    rows: RefCell<Rows>,
    /// The same of the picture before, while the next one is made.
    before: RefCell<Rows>,
    /// Those of them that the list has drawn itself.
    in_view: RefCell<BTreeSet<usize>>,
    /// Where the keyboard is.
    at: RefCell<Option<At>>,
    /// Is being brought into view.
    wanted: Cell<Option<usize>>,
}

#[derive(Clone, PartialEq)]
struct At {
    key: SharedString,
    /// Of the row, or where it was when it is gone.
    index: usize,
    focus: FocusHandle,
}

impl TabRows {
    pub fn new(list: ListState) -> Self {
        Self { list, known: Rc::default() }
    }

    fn is_whole(&self, index: usize) -> bool {
        let view = self.list.viewport_bounds();
        let row = self.list.bounds_for_item(index);
        row.is_some_and(|row| row.top() >= view.top() - px(1.) && row.bottom() <= view.bottom() + px(1.))
    }
}

type Key = Box<dyn Fn(usize, &App) -> Option<SharedString>>;
type Draw = Rc<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;

pub struct TabList {
    rows: TabRows,
    key: Rc<Key>,
    draw: Draw,
}

/// It fills its place. `key` is what a row keeps when it moves, and None for
/// one without anything to press.
pub fn tab_list(
    rows: &TabRows,
    key: impl Fn(usize, &App) -> Option<SharedString> + 'static,
    row: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> TabList {
    let key: Rc<Key> = Rc::new(Box::new(key));
    let (of, known, row) = (key.clone(), rows.known.clone(), RefCell::new(row));
    let draw: Draw = Rc::new(move |index, window, cx| {
        let content = (row.borrow_mut())(index, window, cx);
        let Some(key) = of(index, cx) else { return content };
        let had = known.before.borrow_mut().remove(&key).map(|(_, focus)| focus);
        let focus = match known.rows.borrow_mut().entry(key.clone()) {
            Entry::Occupied(row) => row.get().1.clone(),
            Entry::Vacant(row) => row.insert((index, had.unwrap_or_else(|| cx.focus_handle()))).1.clone(),
        };
        let known = known.clone();
        // As on a web page, Tab begins at the row that was pressed.
        div()
            .on_children_prepainted(move |_, _, _| {
                known.in_view.borrow_mut().insert(index);
            })
            .id(ElementId::from((ElementId::from("tab-row"), key)))
            .w_full()
            .track_focus(&focus)
            .child(content)
            .into_any_element()
    });
    TabList { rows: rows.clone(), key, draw }
}

impl TabList {
    fn index_of(&self, key: &SharedString, near: usize, cx: &App) -> Option<usize> {
        let is_it = |index: &usize| (self.key)(*index, cx).as_ref() == Some(key);
        Some(near).filter(is_it).or_else(|| (0..self.rows.list.item_count()).find(is_it))
    }

    /// Finds out where the keyboard is, and brings that into view when the
    /// keyboard has moved it.
    fn follow(&self, window: &Window, cx: &App) -> Option<At> {
        let known = &self.rows.known;
        let focus = window.focused(cx);
        let row = focus.as_ref().and_then(|focus| {
            let rows = known.rows.borrow();
            let row = rows.iter().find(|(_, (_, row))| row.contains(focus, window));
            row.map(|(key, (index, _))| (key.clone(), *index))
        });
        let at = row.zip(focus).map(|((key, index), focus)| {
            let index = self.index_of(&key, index, cx).unwrap_or(index);
            At { key, index, focus }
        });
        let has_moved = *known.at.borrow() != at;
        if let Some(at) = at.as_ref().filter(|_| has_moved && is_by_keyboard(cx)) {
            if !self.rows.is_whole(at.index) {
                self.rows.list.scroll_to_reveal_item(at.index);
                known.wanted.set(Some(at.index));
            }
        }
        known.at.replace(at.clone());
        at
    }

    /// The rows that Tab can go to and that are not in view.
    fn out_of_view(&self, at: Option<&At>, cx: &App) -> (Vec<usize>, Vec<usize>) {
        let in_view = self.rows.known.in_view.borrow();
        let (Some(first), Some(last)) = (in_view.first(), in_view.last()) else { return Default::default() };
        let count = self.rows.list.item_count();
        let has_stop = |index: &usize| (self.key)(*index, cx).is_some();
        let mut wanted = BTreeSet::new();
        wanted.extend((0..count).find(has_stop));
        wanted.extend((0..count).rev().find(has_stop));
        if let Some(at) = at {
            let index = at.index.min(count);
            wanted.extend((0..index).rev().find(has_stop));
            wanted.extend((index..count).find(has_stop));
            wanted.extend((index + 1..count).find(has_stop));
        }
        let before = wanted.range(..first).copied().collect();
        (before, wanted.range(last + 1..).copied().collect())
    }
}

/// A control can go while it has the focus: the arrow of a row that has reached
/// the end, or all of the row. The keyboard stays there then.
fn stay(at: At, known: &Known, window: &mut Window, cx: &mut App) {
    if at.focus.is_rendered(window) {
        return;
    }
    let row = {
        let rows = known.rows.borrow();
        let same = rows.get(&at.key);
        let next = || rows.values().filter(|(index, _)| *index >= at.index).min_by_key(|(index, _)| *index);
        let last = || rows.values().max_by_key(|(index, _)| *index);
        same.or_else(next).or_else(last).map(|(_, focus)| focus.clone())
    };
    if let Some(row) = row {
        row.focus(window, cx);
    }
}

pub struct Drawn {
    before: Vec<AnyElement>,
    after: Vec<AnyElement>,
}

impl Element for TabList {
    type RequestLayoutState = AnyElement;
    type PrepaintState = Drawn;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let draw = self.draw.clone();
        let mut rows = list(self.rows.list.clone(), move |index, window, cx| draw(index, window, cx))
            .size_full()
            .into_any_element();
        (rows.request_layout(window, cx), rows)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        rows: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) -> Drawn {
        let known = self.rows.known.clone();
        let at = self.follow(window, cx);
        known.before.replace(known.rows.take());
        known.in_view.borrow_mut().clear();
        rows.prepaint(window, cx);
        if let Some(wanted) = known.wanted.take() {
            // GPUI takes rows that it has not measured for nothing.
            if !self.rows.is_whole(wanted) {
                self.rows.list.scroll_to(ListOffset { item_ix: wanted, offset_in_item: px(0.) });
                window.defer(cx, |window, _| window.refresh());
            }
        }
        let (above, below) = self.out_of_view(at.as_ref(), cx);
        let mut drawn: BTreeSet<usize> = known.in_view.borrow().clone();
        drawn.extend(above.iter().chain(&below));
        let room = size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::MinContent);
        let mask = Some(ContentMask { bounds });
        let place = |index: usize, top: Pixels, is_above: bool, window: &mut Window, cx: &mut App| {
            let mut row = (self.draw)(index, window, cx);
            let height = row.layout_as_root(room, window, cx).height;
            let top = if is_above { top - height } else { top };
            window.with_content_mask(mask, |window| {
                row.prepaint_at(point(bounds.left(), top), window, cx);
            });
            (row, if is_above { top } else { top + height })
        };
        let mut top = bounds.top() - px(1.);
        let mut rows_above = Vec::new();
        for index in above.into_iter().rev() {
            let (row, next) = place(index, top, true, window, cx);
            rows_above.insert(0, row);
            top = next;
        }
        let mut top = bounds.bottom() + px(1.);
        let mut rows_below = Vec::new();
        for index in below {
            let (row, next) = place(index, top, false, window, cx);
            rows_below.push(row);
            top = next;
        }
        known.before.borrow_mut().clear();
        // The list also makes rows that it only measures.
        known.rows.borrow_mut().retain(|_, (index, _)| drawn.contains(index));
        if let Some(at) = at {
            window.defer(cx, move |window, cx| stay(at, &known, window, cx));
        }
        Drawn { before: rows_above, after: rows_below }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        rows: &mut AnyElement,
        drawn: &mut Drawn,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Tab follows the order in which they are painted.
        let mask = Some(ContentMask { bounds });
        window.with_content_mask(mask, |window| {
            drawn.before.iter_mut().for_each(|row| row.paint(window, cx));
        });
        rows.paint(window, cx);
        window.with_content_mask(mask, |window| {
            drawn.after.iter_mut().for_each(|row| row.paint(window, cx));
        });
    }
}
