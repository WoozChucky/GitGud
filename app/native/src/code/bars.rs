//! What lies on top of the lines and can be pressed: the bars in place of
//! hidden lines, the buttons of hunks, and the commits beside a file.

use gud_diff::Side;

use super::line::Odd;
use super::names;
use super::pane::{Pane, PaneEvent, MIN_RATIO};
use super::sheet::{Arranged, Content, Kind, Sheet, BLAME_ROW, ROW};
use super::surface::{Lane, Link, Seen, BAR, GUTTER};
use super::words::{about, fill, hidden_with, say, Word};
use crate::dates::when;
use crate::theme::tokens;
use crate::ui::{focus_in_view, is_ringed, mono, tooltip, Button, Press, SCROLLBAR};
use gpui::{
    canvas, div, point, prelude::*, px, rgb, size, AnyElement, App, Bounds, ClickEvent, CursorStyle,
    ElementId, Entity, FocusHandle, Hsla, KeyDownEvent, MouseButton, Orientation, Pixels, Role, SharedString,
    TextRun, TransformationMatrix, Window,
};
use gpui_base::TestSupportExt as _;

type Placed = (Bounds<Pixels>, AnyElement);

/// An edge of a bar under the mouse, as in Monaco.
const EDGE_LIT: u32 = 0x007fd4;
const EDGE: f32 = 6.;
/// A bar stands this much above its place.
const LIFTED: f32 = 3.;
const BAR_TEXT: u32 = 0xcccccc;
const FOLDED_TEXT: u32 = 0x9d9d9d;
/// Something was found in lines that are hidden.
const FOUND: u32 = 0xf38518;

/// A small picture that only the code has.
#[derive(Clone, Copy)]
pub enum Glyph {
    Unfold,
    Fold,
    Within,
    /// A block that is folded, and one that is not.
    Folded,
    Open,
}

impl Glyph {
    fn parts(self) -> (&'static str, &'static [u8]) {
        macro_rules! picture {
            ($path:literal) => {
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="black" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"><path d=""#,
                    $path,
                    r#""/></svg>"#
                )
                .as_bytes()
            };
        }
        match self {
            Self::Unfold => ("code/unfold", picture!("M4 6l4-4 4 4M4 10l4 4 4-4")),
            Self::Fold => ("code/fold", picture!("M4 2l4 4 4-4M4 14l4-4 4 4")),
            Self::Folded => ("code/folded", picture!("M6 4l4 4-4 4")),
            Self::Open => ("code/open", picture!("M4 6l4 4 4-4")),
            Self::Within => ("code/within", picture!("M3 4h10M5 8h8M3 12h10M2 8h.5")),
        }
    }

    pub fn paint(self, bounds: Bounds<Pixels>, colour: impl Into<Hsla>, window: &mut Window, cx: &App) {
        let (name, data) = self.parts();
        // Without a picture the name is still there.
        let _ = window.paint_svg(
            bounds,
            name.into(),
            Some(data),
            TransformationMatrix::unit(),
            colour.into(),
            cx,
        );
    }

    pub fn element(self, side: f32, colour: impl Into<Hsla>) -> impl IntoElement {
        let colour = colour.into();
        canvas(|_, _, _| (), move |bounds, (), window, cx| self.paint(bounds, colour, window, cx))
            .size(px(side))
            .flex_none()
    }
}

/// Builds the elements for what is seen, and for the next ones above and below,
/// so that Tab gets there.
struct Builder<'a> {
    pane: &'a Entity<Pane>,
    view: Bounds<Pixels>,
    all: Vec<Placed>,
    /// The row that the keyboard is on.
    focused: Option<usize>,
}

pub fn all(
    pane: &Entity<Pane>,
    view: Bounds<Pixels>,
    seen: Seen,
    window: &mut Window,
    cx: &mut App,
) -> Vec<Placed> {
    let mut builder = Builder { pane, view, all: Vec::new(), focused: None };
    builder.odd(seen.odd, cx);
    builder.links(seen.links, window, cx);
    enum Is {
        Hunks,
        Blame,
        Diff,
        File,
    }
    let kind = pane.read(cx).sheet().map(|sheet| match sheet.kind {
        Kind::Hunks(_) => Is::Hunks,
        Kind::Blame(_) => Is::Blame,
        Kind::Diff => Is::Diff,
        Kind::File | Kind::Message => Is::File,
    });
    match kind {
        Some(Is::Hunks) => builder.hunks(window, cx),
        Some(Is::Blame) => builder.blame(window, cx),
        Some(Is::Diff) => builder.bars(window, cx),
        Some(Is::File) => builder.folds(window, cx),
        None => {}
    }
    let Builder { all, focused, .. } = builder;
    if pane.read(cx).focused_row() != focused {
        let pane = pane.downgrade();
        // It is only told now, because the picture is being made.
        cx.defer(move |cx| {
            let _ = pane.update(cx, |pane, cx| pane.set_focused_row(focused, cx));
        });
    }
    all
}

impl Builder<'_> {
    fn focus(&mut self, id: &ElementId, row: usize, window: &mut Window, cx: &mut App) -> FocusHandle {
        let focus = focus_in_view(id, window, cx);
        if is_ringed(&focus, window, cx) {
            self.focused = Some(row);
        }
        focus
    }

    fn at(&self, x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(self.view.origin + point(px(x), px(y)), size(px(width), px(height)))
    }

    // ---- links ----

    /// They lie on the text without covering it: only with Ctrl a click opens one.
    fn links(&mut self, links: Vec<Link>, window: &Window, cx: &App) {
        let is_ready = window.modifiers().control;
        for Link { id, bounds, url } in links {
            let (of, again) = (self.pane.downgrade(), self.pane.downgrade());
            let (pressed, spoken) = (url.clone(), url.clone());
            let link = div()
                .id(ElementId::NamedInteger("link".into(), id))
                .test_support()
                .role(Role::Link)
                .aria_label(url)
                .size_full()
                .when(is_ready, |this| this.cursor_pointer())
                .tooltip(tooltip(say(Word::FollowLink, cx)))
                .on_click(move |event, _, cx| {
                    if event.modifiers().control {
                        let _ = of.update(cx, |_, cx| cx.emit(PaneEvent::Link(pressed.clone())));
                    }
                })
                .on_a11y_action(gpui::accesskit::Action::Click, move |_, _, cx| {
                    let _ = again.update(cx, |_, cx| cx.emit(PaneEvent::Link(spoken.clone())));
                });
            self.all.push((bounds, link.into_any_element()));
        }
    }

    // ---- hunks ----

    fn hunks(&mut self, window: &mut Window, cx: &mut App) {
        let pane = self.pane.read(cx);
        let Some(rows) = pane.shown.as_ref().map(|shown| &shown.rows) else { return };
        let Kind::Hunks(hunks) = &rows.sheet.kind else { return };
        let Some(action) = pane.action.clone() else { return };
        let seen = pane.visible();
        let advance = pane.lanes().advance;
        let first = hunks.heads.partition_point(|&head| (head as usize) < seen.start).saturating_sub(1);
        let last = hunks.heads.partition_point(|&head| (head as usize) < seen.end) + 1;
        let heads: Vec<_> = (first..last.min(hunks.heads.len()))
            .filter_map(|n| {
                let row = *hunks.heads.get(n)? as usize;
                let (before, height) = rows.lines_of(row);
                let bounds = (pane.offset(row) + before, height);
                let end = 8. + rows.sheet.columns(Side::New, row as u32) as f32 * advance;
                Some((n, row, bounds, end, pane.is_staging(n)))
            })
            .collect();
        // Where the keyboard goes on after a hunk is gone.
        let next = pane.next_hunk().and_then(|n| {
            let n = n.min(hunks.heads.len().checked_sub(1)?);
            Some((n, *hunks.heads.get(n)? as usize))
        });
        let width = f32::from(self.view.size.width);
        let scrolls = rows.height() > f64::from(self.view.size.height);
        let width = if scrolls { width - f32::from(SCROLLBAR) } else { width };
        let tokens = tokens(cx);
        let run = TextRun {
            len: action.len(),
            font: tokens.font_ui.clone(),
            color: tokens.fg,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let button = window.text_system().shape_line(action.clone(), tokens.text_md, &[run], None);
        // With its border and the room around it.
        let left = width - f32::from(button.width()) - 38.;
        // The last character that fits next to three dots.
        let cut = 8. + ((left - 8.) / advance - 1.).floor() * advance;
        let back = tokens.bg.blend(tokens.wash_hunk);
        if let Some((_, row)) = next.filter(|(next, _)| heads.iter().all(|head| head.0 != *next)) {
            let of = self.pane.downgrade();
            cx.defer(move |cx| drop(of.update(cx, |pane, cx| pane.bring(row, cx))));
        }
        for (n, row, (y, height), end, is_busy) in heads {
            let id = ElementId::from(("hunk", n));
            let focus = self.focus(&id, row, window, cx);
            let of = self.pane.downgrade();
            if next.is_some_and(|(next, _)| next == n) {
                let (focus, of) = (focus.clone(), of.clone());
                window.defer(cx, move |window, cx| {
                    let _ = of.update(cx, |pane, cx| pane.go_to_hunk(&focus, window, cx));
                });
            }
            let button = Button::new(id, action.clone()).disabled(is_busy).track_focus(&focus).on_click(
                move |event, window, cx| {
                    let is_key = matches!(event, ClickEvent::Keyboard(_));
                    let _ = of.update(cx, |pane, cx| pane.press_hunk(n, is_key, window, cx));
                },
            );
            if end > left {
                // Over the end of a head that is too long for its room.
                let dots =
                    mono(div(), cx).size_full().bg(back).text_size(tokens.text_md).flex().items_center();
                self.all.push((self.at(cut, y, width - cut, height), dots.child("…").into_any_element()));
            }
            let button = div()
                .size_full()
                .px(px(8.))
                .flex()
                .items_center()
                .justify_end()
                .block_mouse_except_scroll()
                .child(button);
            let bounds = self.at(left, y, width - left, height);
            self.all.push((bounds, crate::ui::text(cx).size_full().child(button).into_any_element()));
        }
    }

    /// Over each marked character: which one it is. A press goes to the text.
    fn odd(&mut self, all: Vec<(Bounds<Pixels>, Odd)>, cx: &mut App) {
        for (n, (bounds, odd)) in all.into_iter().enumerate() {
            let element = div().id(("odd", n)).size_full().tooltip(tooltip(about(odd, cx)));
            self.all.push((bounds, element.into_any_element()));
        }
    }

    // ---- folded blocks ----

    /// After the first line of each: how much is hidden, and a press shows it.
    fn folds(&mut self, window: &mut Window, cx: &mut App) {
        let pane = self.pane.read(cx);
        let Some(shown) = &pane.shown else { return };
        let (rows, seen) = (&shown.rows, pane.visible());
        let Some(lane) = pane.lanes().all().first().cloned() else { return };
        // One more on each side, for Tab.
        let first =
            rows.hidden.partition_point(|hidden| hidden.start <= rows.line_of(seen.start)).saturating_sub(1);
        let last = rows
            .hidden
            .partition_point(|hidden| hidden.start <= rows.line_of(seen.end.saturating_sub(1)) + 1);
        let hidden = rows.hidden.get(first..(last + 1).min(rows.hidden.len())).unwrap_or(&[]);
        let advance = pane.lanes().advance;
        let slide = pane.scroll.at().0 as f32;
        let all: Vec<_> = hidden
            .iter()
            .filter_map(|hidden| {
                let line = hidden.start.checked_sub(1)?;
                let (block, _) = rows.fold_at(line)?;
                let row = rows.row_of(line);
                let end = lane.text + rows.sheet.columns(Side::New, line) as f32 * advance - slide;
                let found = pane.found_in(hidden.clone(), None);
                Some((block, row, (end, pane.offset(row)), hidden.len() as u32, found))
            })
            .collect();
        for (block, row, (x, y), lines, found) in all {
            let text = hidden_with(lines, found, cx);
            let id = ElementId::from(("folded", block));
            let focus = self.focus(&id, row, window, cx);
            let mut press = Press::new(id, SharedString::from(format!("{}: {text}", say(Word::Show, cx))));
            press.tooltip = Some(say(Word::Show, cx));
            press.focus = Some(focus);
            let of = self.pane.downgrade();
            press.on_click = Some(Box::new(move |_, window, cx| {
                let _ = of.update(cx, |pane, cx| pane.open_fold(block, window, cx));
            }));
            let press = press
                .element(0., px(2.))
                .block_mouse_except_scroll()
                .h_full()
                .px(px(4.))
                .text_size(px(11.))
                .text_color(rgb(if found > 0 { FOUND } else { FOLDED_TEXT }))
                .child(SharedString::from(format!("⋯ {text}")));
            let press = crate::ui::text(cx).size_full().flex().child(press);
            self.all.push((self.at(x + 4., y, 400., ROW), press.into_any_element()));
        }
    }

    // ---- hidden lines ----

    fn bars(&mut self, window: &mut Window, cx: &mut App) {
        let pane = self.pane.read(cx);
        let Some(shown) = &pane.shown else { return };
        let seen = pane.visible();
        let rows = &shown.rows;
        let is_bar = |&row: &usize| matches!(rows.get(row), Content::Bar(_));
        // One more on each side, for Tab. Usually they are not far.
        let near = |rows: &mut dyn Iterator<Item = usize>| rows.take(2000).find(is_bar);
        let above = near(&mut (0..seen.start).rev());
        let below = near(&mut (seen.end..rows.len()));
        let bars: Vec<_> = above
            .into_iter()
            .chain(seen.clone().filter(is_bar))
            .chain(below)
            .filter_map(|row| {
                let Content::Bar(region) = rows.get(row) else { return None };
                let hidden = rows.reveal.regions().get(region as usize)?.hidden_new();
                let flat = rows.sheet.flat_of(Side::New, hidden.start)?;
                // Its lines did not change, so they are one after the other.
                let of = |side| pane.found_in(flat..flat + hidden.len() as u32, side);
                let found =
                    if rows.is_split() { [of(Some(Side::Old)), of(Some(Side::New))] } else { [of(None); 2] };
                Some((
                    row,
                    region,
                    (hidden.len() as u32, found, names(&rows.sheet, hidden)),
                    pane.offset(row),
                ))
            })
            .collect();
        let folds = folds(rows, seen);
        let folds: Vec<_> = folds.into_iter().map(|(region, row)| (region, row, pane.offset(row))).collect();
        let lanes: Vec<Lane> = pane.lanes().all().to_vec();
        let dragged = pane.dragged_edge();
        if let [_, right] = lanes.as_slice() {
            self.divider(right.left, window, cx);
        }
        for (n, lane) in lanes.iter().enumerate() {
            for (row, region, (lines, found, names), y) in &bars {
                let (row, region, lines, y) = (*row, *region, *lines, *y);
                // Once, and on the side that is there now.
                let names: &[_] = if n + 1 == lanes.len() { names } else { &[] };
                let text = hidden_with(lines, found.get(n).copied().unwrap_or(0), cx);
                let bar = self.bar(region, row, (text, names), lane, n, dragged, window, cx);
                self.all.push((self.at(lane.left, y - LIFTED, lane.width, f32::from(BAR)), bar));
            }
            for &(region, row, y) in &folds {
                let Some(x) = lane.sign_at() else { continue };
                let id = ElementId::from(("fold", region * 2 + n as u32));
                let focus = self.focus(&id, row, window, cx);
                let mut press = Press::new(id, say(Word::HideAgain, cx));
                press.tooltip = Some(press.label.clone());
                press.focus = Some(focus);
                press.mouse_only = n > 0;
                let of = self.pane.downgrade();
                press.on_click = Some(Box::new(move |_, window, cx| {
                    let _ = of.update(cx, |pane, cx| pane.fold_region(region, window, cx));
                }));
                let press = press.element(0., px(2.)).size_full().justify_center();
                let press = press.block_mouse_except_scroll().child(Glyph::Fold.element(10., rgb(BAR_TEXT)));
                self.all.push((self.at(lane.left + x, y, 10., ROW), press.into_any_element()));
            }
        }
    }

    /// Between the two sides, like a `Splitter` between two panes. Pressing it
    /// twice puts it back in the middle.
    fn divider(&mut self, left: f32, window: &mut Window, cx: &mut App) {
        let (of, again, stepped) = (self.pane.downgrade(), self.pane.downgrade(), self.pane.downgrade());
        let focus = focus_in_view(&"divider".into(), window, cx);
        let is_lit = is_ringed(&focus, window, cx) || self.pane.read(cx).is_pulling_divider();
        let grip = div()
            .id("divider")
            .test_support()
            .role(Role::Splitter)
            .aria_label(say(Word::Sides, cx))
            .aria_orientation(Orientation::Vertical)
            .aria_numeric_value(f64::from((self.pane.read(cx).ratio() * 100.).round()))
            .aria_min_numeric_value(f64::from(MIN_RATIO * 100.))
            .aria_max_numeric_value(f64::from(100. - MIN_RATIO * 100.))
            .track_focus(&focus.tab_stop(true))
            .size_full()
            .block_mouse_except_scroll()
            .cursor(CursorStyle::ResizeLeftRight)
            .when(is_lit, |this| this.bg(rgb(EDGE_LIT)))
            .hover(|style| style.bg(rgb(EDGE_LIT)))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = of.update(cx, |pane, cx| pane.pull_divider(cx));
                cx.stop_propagation();
            })
            .on_click(move |event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    let _ = again.update(cx, |pane, cx| pane.set_ratio(0.5, cx));
                }
            })
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                let direction = match event.keystroke.key.as_str() {
                    "left" => -1.,
                    "right" => 1.,
                    _ => return,
                };
                let step = if event.keystroke.modifiers.shift { 0.08 } else { 0.02 };
                let _ = stepped.update(cx, |pane, cx| pane.set_ratio(pane.ratio() + direction * step, cx));
                cx.stop_propagation();
            });
        let height = f32::from(self.view.size.height);
        self.all.push((self.at(left - 2., 0., 4., height), grip.into_any_element()));
    }

    #[allow(clippy::too_many_arguments)]
    fn bar(
        &mut self,
        region: u32,
        row: usize,
        (text, names): (SharedString, &[(u32, SharedString)]),
        lane: &Lane,
        n: usize,
        dragged: Option<(u32, bool)>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let of = self.pane.downgrade();
        let key = region * 2 + n as u32;
        let id = ElementId::from(("show", key));
        let focus = self.focus(&id, row, window, cx);
        let mut press = Press::new(id, SharedString::from(format!("{}: {text}", say(Word::Show, cx))));
        press.tooltip = Some(say(Word::ShowKeys, cx));
        press.focus = Some(focus);
        let by_key = self.pane.downgrade();
        press.mouse_only = n > 0;
        let show = {
            let of = of.clone();
            move |window: &mut Window, cx: &mut App| {
                let _ = of.update(cx, |pane, cx| pane.show_region(region, window, cx));
            }
        };
        let show_too = show.clone();
        press.on_click = Some(Box::new(move |_, window, cx| show(window, cx)));
        let icon = press
            .element(0., px(2.))
            .size(px(16.))
            .justify_center()
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let above = match event.keystroke.key.as_str() {
                    "up" => true,
                    "down" => false,
                    _ => return,
                };
                if !event.keystroke.modifiers.modified() {
                    let _ = by_key.update(cx, |pane, cx| pane.show_more(region, above, window, cx));
                    cx.stop_propagation();
                }
            })
            .child(Glyph::Unfold.element(14., rgb(BAR_TEXT)));
        let names: Vec<_> = names
            .iter()
            .enumerate()
            .flat_map(|(n, (flat, name))| {
                let id = ElementId::from(("name", (u64::from(key) << 8) + n as u64));
                let focus = self.focus(&id, row, window, cx);
                let mut press = Press::new(id, fill(Word::GoTo, &[("name", name.to_string())], cx));
                press.tooltip = Some(press.label.clone());
                press.focus = Some(focus);
                let (of, flat) = (self.pane.downgrade(), *flat);
                press.on_click = Some(Box::new(move |_, window, cx| {
                    let _ = of.update(cx, |pane, cx| pane.go_to_head(flat, window, cx));
                }));
                let press = press
                    .element(0., px(2.))
                    .max_w(px(300.))
                    .px(px(2.))
                    .hover(|style| style.text_color(gpui::white()))
                    .child(div().truncate().child(name.clone()));
                let between = div().opacity(0.6).child(if n == 0 { "|" } else { "›" });
                [between.into_any_element(), press.into_any_element()]
            })
            .collect();
        let edge = |above: bool, cx: &App| {
            let of = of.clone();
            let again = of.clone();
            let is_lit = dragged == Some((region, above));
            div()
                .id((if above { "edge-above" } else { "edge-below" }, key))
                .test_support()
                .role(Role::Button)
                .aria_label(say(if above { Word::MoreAtTop } else { Word::MoreAtBottom }, cx))
                .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                    let _ = again.update(cx, |pane, cx| pane.show_more(region, above, window, cx));
                })
                .absolute()
                .left_0()
                .right_0()
                .h(px(EDGE))
                .map(|this| if above { this.top_0() } else { this.bottom_0() })
                .cursor(CursorStyle::ResizeUpDown)
                .when(is_lit, |this| this.bg(rgb(EDGE_LIT)))
                .hover(|style| style.bg(rgb(EDGE_LIT)))
                .tooltip(tooltip(say(Word::ShowAbove, cx)))
                .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                    let _ = of.update(cx, |pane, cx| pane.pull_edge(region, above, event.position.y, cx));
                    cx.stop_propagation();
                })
        };
        let line = || div().absolute().left_0().right_0().h(px(1.)).bg(gpui::black().opacity(0.35));
        crate::ui::text(cx)
            .id(("bar", key))
            .size_full()
            .relative()
            .block_mouse_except_scroll()
            .bg(tokens(cx).bg)
            .text_color(rgb(BAR_TEXT))
            .child(line().top_0())
            .child(line().bottom_0())
            .child(edge(true, cx))
            .child(edge(false, cx))
            .child(div().absolute().left(px(lane.text - 30.)).top(px(4.)).child(icon))
            .child(
                div()
                    .absolute()
                    .left(px(lane.text))
                    .right_0()
                    .top(px(EDGE - 3.))
                    .flex()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(("hidden", key))
                            .test_support()
                            .role(Role::Label)
                            .aria_label(text.clone())
                            .flex_none()
                            .cursor_pointer()
                            .on_click(move |event: &ClickEvent, window, cx| {
                                if event.click_count() == 2 {
                                    show_too(window, cx);
                                }
                            })
                            .child(text),
                    )
                    .children(names),
            )
            .into_any_element()
    }

    // ---- blame ----

    fn blame(&mut self, window: &mut Window, cx: &mut App) {
        let pane = self.pane.read(cx);
        let Some(sheet) = pane.sheet().cloned() else { return };
        let Kind::Blame(blame) = &sheet.kind else { return };
        let seen = pane.visible();
        let starts = |line: &usize| blame.starts(*line as u32);
        // One more on each side, for Tab.
        let above = (0..seen.start).rev().take(2000).find(starts);
        let below = (seen.end..blame.of.len()).take(2000).find(starts);
        let lines: Vec<_> =
            above.into_iter().chain(seen).chain(below).map(|line| (line, pane.offset(line))).collect();
        let tokens = tokens(cx);
        for (line, y) in lines {
            let (is_start, Some(commit)) = (starts(&line), blame.commit(line as u32)) else { continue };
            let short: SharedString = commit.oid.get(..7).unwrap_or(&commit.oid).to_owned().into();
            let id = ElementId::from(("commit", line));
            let focus = self.focus(&id, line, window, cx);
            let mut press = Press::new(id, SharedString::from(format!("{short} {}", commit.summary)));
            let about = format!("{}\n{} <{}>", commit.summary, commit.author, commit.author_mail);
            press.tooltip = Some(about.into());
            press.focus = Some(focus);
            press.mouse_only = !is_start;
            let (of, oid) = (self.pane.downgrade(), commit.oid.clone());
            press.on_click = Some(Box::new(move |_, _, cx| {
                let _ = of.update(cx, |_, cx| cx.emit(PaneEvent::Jump(oid.clone())));
            }));
            let who = is_start.then(|| format!("{} · {}", commit.author, when(commit.author_time, cx)));
            let gutter = press
                .element(0., px(0.))
                .size_full()
                .block_mouse_except_scroll()
                .gap(px(8.))
                .px(px(10.))
                .text_color(tokens.fg_dim)
                .text_size(tokens.text_sm)
                .whitespace_nowrap()
                .hover(|style| style.text_color(tokens.accent).bg(tokens.bg_raised));
            let gutter = mono(gutter, cx).children(who.map(|who| {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_none().text_color(tokens.accent).child(short))
                    .child(div().flex_1().min_w_0().truncate().child(who))
            }));
            let border = if is_start { 1. } else { 0. };
            let bounds = self.at(0., y + border, GUTTER, BLAME_ROW);
            self.all.push((bounds, gutter.into_any_element()));
        }
    }
}

/// The blocks that begin in hidden lines and go on after them, the outermost
/// first, with the line that each begins with.
fn names(sheet: &Sheet, hidden: std::ops::Range<u32>) -> Vec<(u32, SharedString)> {
    let blocks = sheet.blocks(Side::New);
    let around = blocks.path(hidden.end).into_iter().filter_map(|n| blocks.get(n));
    around
        .filter(|block| hidden.contains(&block.first))
        .filter_map(|block| {
            let name = names::name(sheet.new.line(block.first))?;
            Some((sheet.flat_of(Side::New, block.first)?, SharedString::from(name.to_owned())))
        })
        .collect()
}

/// The lines that stay at the top: a press goes to them.
pub fn stuck(pane: &Entity<Pane>, view: Bounds<Pixels>, lines: Vec<(u32, f32)>, cx: &mut App) -> Vec<Placed> {
    let all = lines.into_iter().rev().filter_map(|(line, y)| {
        let sheet = pane.read(cx).sheet()?.clone();
        let text = sheet.at(line, None).trim();
        let label = format!("{} {}: {text}", say(Word::GoToLine, cx).trim_end_matches('…'), line + 1);
        let mut press = Press::new(("stuck", line), SharedString::from(label));
        // The keyboard has a way to go to any line.
        press.mouse_only = true;
        let of = pane.downgrade();
        press.on_click = Some(Box::new(move |_, window, cx| {
            let _ = of.update(cx, |pane, cx| pane.go_to_head(line, window, cx));
        }));
        let press = press
            .element(0., px(0.))
            .size_full()
            .block_mouse_except_scroll()
            .hover(|style| style.bg(gpui::white().opacity(0.06)));
        let bounds =
            Bounds::new(view.origin + point(px(0.), px(y)), size(view.size.width - SCROLLBAR, px(ROW)));
        Some((bounds, press.into_any_element()))
    });
    all.collect()
}

/// The regions that are shown again as a whole, with the row they start at.
fn folds(rows: &Arranged, seen: std::ops::Range<usize>) -> Vec<(u32, usize)> {
    let flat = |row: usize| match rows.get(row) {
        Content::Line(_, new) => Some(rows.sheet.flat(new?).new),
        Content::Bar(_) => None,
    };
    let regions = rows.reveal.regions();
    seen.filter_map(|row| {
        let line = flat(row)?;
        let at = regions.binary_search_by_key(&line, |region| region.new).ok()?;
        let region = regions.get(at)?;
        region.hidden_new().is_empty().then_some((at as u32, row))
    })
    .collect()
}
