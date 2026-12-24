//! Where the items of a menu with very many of them are, such as one for each
//! branch of a server. Only those in view are made then: ten thousand cost as
//! much as forty. Each is as high as in a short menu, and the menu as wide.

use std::cell::Cell;
use std::ops::Range;

use gpui::{point, px, App, Pixels, ScrollHandle, TextRun, Window};

use super::{Kind, MenuItem};
use crate::theme::{tokens, LINE};

/// A menu with more items is a long one.
const MANY: usize = 100;

const ITEM: Pixels = px(28.);
/// What the edge of a menu takes from its height.
const EDGE: Pixels = px(10.);

/// How many of the items that seem to be the widest are measured.
const MEASURED: usize = 16;
/// Letters from here on are taken to be as wide as they are high: those of East
/// Asia, and emojis.
const WIDE: usize = 0x2e80;

#[derive(Default)]
pub(super) struct Long {
    /// Where each item begins, with the line above it, and where the last ends.
    tops: Vec<f32>,
    item: f32,
    width: Pixels,
    /// How many pixels of the screen were one when that was found out.
    scale: f32,
    /// What has to be in view in the next picture.
    goal: Cell<Option<usize>>,
}

impl Long {
    /// None for a menu that is short enough to be made as a whole.
    pub fn new(items: &[MenuItem]) -> Option<Self> {
        (items.len() > MANY).then(Self::default)
    }

    /// Before anything else is asked.
    pub fn measure(&mut self, items: &[MenuItem], window: &Window, cx: &App) {
        if self.scale == window.scale_factor() {
            return;
        }
        self.scale = window.scale_factor();
        self.width = widest(items, window, cx);
        // GPUI rounds each length by itself.
        let sum =
            |lengths: &[f32]| lengths.iter().map(|length| window.pixel_snap(px(*length)).as_f32()).sum();
        let note = tokens(cx).text_sm.as_f32() * LINE;
        self.place(items, sum(&[ITEM.as_f32()]), sum(&[3., 1., 3.]), sum(&[4., note, 6.]));
    }

    fn place(&mut self, items: &[MenuItem], item: f32, separator: f32, note: f32) {
        let mut top = 0.;
        self.item = item;
        self.tops.clear();
        for (at, one) in items.iter().enumerate() {
            self.tops.push(top);
            top += match one.kind {
                Kind::Hint => note,
                _ if one.separated && at > 0 => separator + item,
                _ => item,
            };
        }
        self.tops.push(top);
    }

    /// As wide as the widest item wants to be.
    pub fn width(&self) -> Pixels {
        self.width
    }

    pub fn top(&self, item: usize) -> f32 {
        self.tops.get(item).or(self.tops.last()).copied().unwrap_or_default()
    }

    pub fn end(&self) -> f32 {
        self.top(self.tops.len())
    }

    pub fn reveal(&self, item: usize) {
        self.goal.set(Some(item));
    }

    /// The items to make for the next picture of a menu that is `height` high.
    pub fn in_view(&self, scroll: &ScrollHandle, height: Pixels) -> Range<usize> {
        let mut scrolled = -scroll.offset().y.as_f32();
        if let Some(item) = self.goal.take() {
            // Before the first picture nobody has seen how much fits in.
            let view = Some(scroll.bounds().size.height).filter(|view| *view > px(0.));
            let view = view.unwrap_or(height.floor() - EDGE);
            scrolled = self.scrolled_to(item, scrolled, view.as_f32());
            scroll.set_offset(point(px(0.), px(-scrolled)));
        }
        self.between(scrolled, height.as_f32())
    }

    fn between(&self, scrolled: f32, view: f32) -> Range<usize> {
        // The wheel can turn further than there is something.
        let scrolled = scrolled.min(self.end() - view).max(0.);
        let first = self.tops.partition_point(|top| *top <= scrolled).saturating_sub(1);
        let behind = self.tops.partition_point(|top| *top < scrolled + view);
        first..behind.min(self.tops.len().saturating_sub(1))
    }

    /// Moves as little as possible.
    fn scrolled_to(&self, item: usize, scrolled: f32, view: f32) -> f32 {
        let bottom = self.top(item + 1);
        scrolled.max(bottom - view).min(bottom - self.item).min(self.end() - view).max(0.)
    }
}

/// To lay out ten thousand texts takes far longer than a picture may. So their
/// letters are added up, and only those that seem to be the widest are laid out.
fn widest(items: &[MenuItem], window: &Window, cx: &App) -> Pixels {
    let (tokens, system) = (tokens(cx), window.text_system());
    let (font, size) = (system.resolve_font(&tokens.font_ui), tokens.text_md);
    let mut letters = vec![None; WIDE];
    let mut about = |text: &str| {
        let width = |letter: char| match letters.get_mut(letter as usize) {
            Some(width) => *width.get_or_insert_with(|| system.layout_width(font, size, letter)),
            None => size,
        };
        text.chars().map(width).fold(px(0.), |sum, width| sum + width)
    };
    let mut widths: Vec<_> = items.iter().map(|item| (about(&item.label), item)).collect();
    if widths.len() > MEASURED {
        let wider = |one: &(Pixels, _), other: &(Pixels, _)| other.0.as_f32().total_cmp(&one.0.as_f32());
        widths.select_nth_unstable_by(MEASURED, wider);
    }
    let (scale, snap) = (window.scale_factor(), |length: f32| window.pixel_snap(px(length)));
    let wanted = widths.iter().take(MEASURED).map(|(_, item)| {
        let run = TextRun {
            len: item.label.len(),
            font: tokens.font_ui.clone(),
            color: tokens.fg,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let size = if matches!(item.kind, Kind::Hint) { tokens.text_sm } else { size };
        let arrow = if item.items().is_some() { snap(8.) + snap(5.) } else { px(0.) };
        // As GPUI rounds the size of a text.
        let text = system.layout_line(item.label.clone(), size, &[run], None).width.ceil();
        (text * scale).ceil() / scale + snap(10.) * 2. + arrow
    });
    wanted.fold(px(0.), Pixels::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long() -> Long {
        let item = |at: usize| {
            let item = MenuItem::new(format!("{at}"), |_, _| ());
            if at == 0 || at == 2 {
                item.separated()
            } else {
                item
            }
        };
        let items: Vec<_> = (0..200).map(item).collect();
        let mut long = Long::new(&items).unwrap();
        long.place(&items, 28., 7., 25.);
        long
    }

    #[test]
    fn a_line_between_items_takes_room_too() {
        let long = long();
        assert_eq!([0, 1, 2, 3].map(|at| long.top(at)), [0., 28., 56., 91.]);
        assert_eq!(long.end(), 200. * 28. + 7.);
        assert!(Long::new(&vec![MenuItem::hint("a"); MANY]).is_none());
    }

    #[test]
    fn only_what_is_in_view_is_made() {
        let long = long();
        assert_eq!(long.between(0., 100.), 0..4);
        assert_eq!(long.between(27., 100.), 0..5);
        assert_eq!(long.between(28., 91.), 1..4);
        assert_eq!(long.between(91., 28.), 3..4);
        assert_eq!(long.between(9_999., 56.), 198..200, "not further than the end");
        assert_eq!(long.between(-50., 28.), 0..1);
        assert_eq!(long.between(0., 9_999.), 0..200);
    }

    #[test]
    fn an_item_comes_into_view_on_the_shortest_way() {
        let long = long();
        assert_eq!(long.scrolled_to(1, 0., 100.), 0., "already there");
        assert_eq!(long.scrolled_to(3, 0., 100.), 19.);
        assert_eq!(long.scrolled_to(2, 500., 100.), 63., "without the line above it");
        assert_eq!(long.scrolled_to(0, 500., 100.), 0.);
        assert_eq!(long.scrolled_to(199, 0., 100.), 5_507.);
    }
}
