//! The files while some of them are in conflict or were until a moment ago: those
//! first, then the solved ones, then all others. One list, so that none of the
//! parts takes room from another, however many files it has.

use gpui::{ClickEvent, MouseUpEvent};
use gud_ui_core::stopped;

use super::*;
use crate::changes::conflicts::{kind, mark, mark_all, not_markable, open_tool, replace, undo};
use crate::merge;
use crate::overlay::MenuItem;
use crate::ui::{Icon, Press};

/// The headings, which are lines as well.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Head {
    /// Of a list that can be folded.
    List(usize),
    /// Of the two that are there always.
    Others,
    /// Of one of those.
    Side(usize),
}

enum Line {
    Head(Head),
    File(usize, usize),
}

/// The part of the tree of elements a line is in: the same file can be in two.
fn name(list: usize) -> &'static str {
    match list {
        CONFLICTED => "conflicted",
        SOLVED => "resolved",
        UNSTAGED => "unstaged",
        _ => "staged",
    }
}

impl Listing {
    pub(super) fn is_one(&self) -> bool {
        !self.split.conflicted.is_empty() || !self.solved.is_empty()
    }

    /// The headings, each with how many lines of which list follow.
    fn parts(&self) -> impl Iterator<Item = (Head, usize, usize)> + '_ {
        let list = |head, list| (head, list, self.files.len(list));
        let is_there = |list: usize| self.files.len(list) > 0;
        [
            Some(list(Head::List(CONFLICTED), CONFLICTED)),
            (self.count(SOLVED) > 0).then(|| list(Head::List(SOLVED), SOLVED)),
            Some((Head::Others, UNSTAGED, 0)),
            is_there(UNSTAGED).then(|| list(Head::Side(UNSTAGED), UNSTAGED)),
            is_there(STAGED).then(|| list(Head::Side(STAGED), STAGED)),
        ]
        .into_iter()
        .flatten()
    }

    fn lines(&self) -> usize {
        self.parts().map(|(.., files)| 1 + files).sum()
    }

    fn line_at(&self, mut place: usize) -> Option<Line> {
        for (head, list, files) in self.parts() {
            if place == 0 {
                return Some(Line::Head(head));
            }
            if place <= files {
                return Some(Line::File(list, place - 1));
            }
            place -= 1 + files;
        }
        None
    }

    pub(super) fn place(&self, wanted: usize, line: usize) -> usize {
        let mut before = 0;
        for (head, list, files) in self.parts() {
            before += 1;
            if list == wanted && head != Head::Others {
                break;
            }
            before += files;
        }
        before + line
    }

    fn conflict(&self, path: &str) -> Option<&ConflictFile> {
        self.conflicts.get(*self.known.get(path)?)
    }
}

impl ChangesView {
    pub(super) fn one_list(&self, listing: &Listing, cx: &mut Context<Self>) -> impl IntoElement {
        let count = listing.lines();
        let lines = cx.processor(move |this, range: Range<usize>, window, cx| {
            let Some(listing) = &this.listing else { return Vec::new() };
            let bar = rows::has_bar(&this.all, count);
            let line = |at| match listing.line_at(at)? {
                Line::Head(head) => Some(this.panel_head(listing, head, cx)),
                Line::File(list, line) => {
                    let row = this.line(listing, list, line, window, cx)?;
                    Some(div().id(name(list)).w_full().child(row).into_any_element())
                }
            };
            let lines: Vec<AnyElement> = range.filter_map(line).collect();
            let room = |line| div().w_full().when(bar, |this| this.pr(SCROLLBAR)).child(line);
            lines.into_iter().map(|line| room(line).into_any_element()).collect()
        });
        let leave = cx.listener(|this, inside: &bool, _, cx| {
            if !inside && this.hovered.take().is_some() {
                cx.notify();
            }
        });
        div()
            .id("all")
            .on_hover(leave)
            .relative()
            .flex_1()
            .min_h_0()
            .child(gpui::uniform_list("lines", count, lines).size_full().track_scroll(&self.all))
            .child(Scrollbar::vertical(&self.all))
    }

    fn panel_head(&self, listing: &Listing, head: Head, cx: &mut Context<Self>) -> AnyElement {
        let tokens = tokens(cx);
        let (list, text) = match head {
            Head::List(list) | Head::Side(list) => (list, heading(listing, list, cx)),
            Head::Others => (UNSTAGED, texts(cx).with("conflicts.others", &[("n", &listing.others)]).into()),
        };
        let row = div()
            .h(rows::LINE)
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .pr(px(8.))
            .bg(tokens.bg_alt)
            .text_color(tokens.fg_dim)
            .border_b_1()
            .border_color(tokens.border);
        let (Head::List(_) | Head::Others) = head else {
            return row
                .pl(px(28.))
                .child(caps(text, cx).flex_1().min_w_0())
                .children(self.head_buttons(listing, list, cx))
                .into_any_element();
        };
        let is_folded = self.folded.contains(&list);
        let id = match head {
            Head::Others => "fold-others",
            Head::List(CONFLICTED) => "fold-conflicted",
            _ => "fold-resolved",
        };
        let mut press = Press::new(id, text.clone());
        press.on_click = Some(Box::new(cx.listener(move |this, _, _, cx| this.fold_list(head, cx))));
        let fold = press
            .element(0., tokens.radius_sm)
            .aria_expanded(!is_folded)
            .flex_1()
            .min_w_0()
            .h_full()
            .pl(px(8.))
            .gap(px(6.))
            .child(
                div().flex_none().w(px(14.)).text_center().text_color(tokens.fg_faint).child(if is_folded {
                    "▸"
                } else {
                    "▾"
                }),
            )
            .child(caps(text, cx).flex_1().min_w_0());
        let is_busy = self.repo.read(cx).operations().is_any();
        let all = (list == CONFLICTED && head != Head::Others && listing.count(CONFLICTED) > 0).then(|| {
            Compact::new("mark-all", cx.t("conflicts.markAll"), (8., 1.))
                .size(tokens.text_xs)
                .dim()
                .tooltip(cx.t("conflicts.markAllTitle"))
                .disabled(is_busy)
                .on_click(cx.listener(|this, _, window, cx| mark_all(&this.repo, window, cx)))
        });
        row.child(fold).children(all).into_any_element()
    }

    fn fold_list(&mut self, head: Head, cx: &mut Context<Self>) {
        let lists: &[usize] = match &head {
            Head::Others => &[UNSTAGED, STAGED],
            Head::List(list) | Head::Side(list) => std::slice::from_ref(list),
        };
        for list in lists {
            if !self.folded.remove(list) {
                self.folded.insert(*list);
            }
        }
        if let Some(listing) = &mut self.listing {
            listing.files.fold(&self.folded);
            self.hand.at = self.hand.at.as_ref().and_then(|at| listing.files.follow(at));
        }
        cx.notify();
    }

    /// A file in conflict, or one that is solved.
    pub(super) fn solving_line(
        &self,
        listing: &Listing,
        (list, line): (usize, usize),
        (role, index, depth): (Role, usize, usize),
        marks: Marks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tokens = tokens(cx);
        let is_conflict = list == CONFLICTED;
        let (path, xy) = match is_conflict {
            true => listing.change(list, index).map(|change| (change.path, change.xy))?,
            false => (&*listing.solved.get(index)?.path, ""),
        };
        let kind = is_conflict.then(|| kind(xy, cx));
        let label = match &kind {
            Some(kind) => format!("{kind}: {path}"),
            None => texts(cx).with("conflicts.solved", &[("path", &path)]),
        };
        let selected = match is_conflict {
            true => self.solving.as_deref() == Some(path),
            false => self.is_open(path, list),
        };
        let lit = self.menu_of.as_ref().is_some_and(|(of, menu)| *of == list && menu == path);
        let has_focus = marks.active && self.focus.is_focused(window);
        let shows_actions = lit || selected || self.hovered == Some((list, line)) || has_focus;
        let is_unsaved = is_conflict && !selected && merge::is_unsaved(self.repo.read(cx), path, cx);
        let note = match &kind {
            Some(_) if is_unsaved => Some((cx.t("merge.unsaved"), tokens.amber)),
            Some(kind) if xy != "UU" => Some((kind.clone(), tokens.fg_dim)),
            _ => None,
        };
        let note = note
            .filter(|_| !shows_actions)
            .map(|(text, colour)| div().flex_none().text_size(tokens.text_sm).text_color(colour).child(text));
        let buttons = shows_actions.then(|| self.solving_buttons(listing, (list, line), path, cx));
        let hint = kind.map_or_else(|| path.to_owned(), |kind| format!("{path}\n{kind}"));
        let take = cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            this.hand.at = this.listing.as_ref().and_then(|listing| listing.files.at(list, line));
            cx.notify();
        });
        let open = cx.listener(move |this, event: &ClickEvent, _, cx| {
            // The second click of two would close it again.
            if event.click_count() > 1 {
                return;
            }
            if let Some(at) = this.listing.as_ref().and_then(|listing| listing.files.at(list, line)) {
                this.open_at(&at, true, cx);
            }
        });
        let mark = if is_conflict {
            let letter = Letter { text: "!".into(), colour: tokens.amber, strong: true, width: 14. };
            letter.element(cx).into_any_element()
        } else {
            let check = Icon::new(IconName::Check).size(px(14.));
            div().flex_none().text_color(tokens.green).child(check).into_any_element()
        };
        Some(
            rows::line(
                path.to_owned().into(),
                label.into(),
                (role, depth),
                Marks { selected, lit, ..marks },
                cx,
            )
            .tooltip(tooltip(hint))
            .on_hover(cx.listener(hovers(list, line)))
            .on_mouse_down(MouseButton::Left, take)
            .on_mouse_down(MouseButton::Right, cx.listener(opens_menu(list, line)))
            .on_click(open)
            .child(mark)
            .child(rows::path(path, listing.in_folders, cx))
            .children(note)
            .children(buttons)
            .into_any_element(),
        )
    }

    /// The keyboard has the menu for these, so Tab passes them by.
    fn solving_buttons(
        &self,
        listing: &Listing,
        (list, line): (usize, usize),
        path: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_busy = self.busy.contains(path);
        let of = path.to_owned();
        let main = if list == CONFLICTED {
            let why = listing.conflict(path).map_or_else(
                || Some(cx.t("conflicts.mustChoose")),
                |file| not_markable(file, self.repo.read(cx), cx),
            );
            let is_off = is_busy || why.is_some();
            let hint = why.unwrap_or_else(|| cx.t("conflicts.markTitle"));
            Compact::new("mark", cx.t("tabs.changes.stageResolved"), (8., 2.))
                .tooltip(hint)
                .disabled(is_off)
                .on_click(cx.listener(move |this, _, window, cx| this.solve_with(&of, "accept", window, cx)))
        } else {
            Compact::new("undo", cx.t("conflicts.undo"), (8., 2.))
                .tooltip(cx.t("conflicts.undoTitle"))
                .disabled(is_busy)
                .on_click(cx.listener(move |this, _, window, cx| this.undo(&of, window, cx)))
        };
        let this = cx.weak_entity();
        let more = move |event: &ClickEvent, window: &mut Window, cx: &mut gpui::App| {
            let _ = this.update(cx, |this, cx| {
                if let Some(at) = this.listing.as_ref().and_then(|listing| listing.files.at(list, line)) {
                    this.open_menu(&at, event.position(), window, cx);
                }
            });
        };
        // A press beside a button that is disabled is not one on the line.
        div()
            .id("actions")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_: &MouseUpEvent, _, _| ())
            .child(main.mouse_only())
            .child(rows::action(IconName::More, cx.t("common.actions"), more, cx))
    }

    /// `strategy` as `Core::repo_resolve_conflict` has it. All but `accept` replace
    /// what is in the file.
    fn solve_with(
        &mut self,
        path: &str,
        strategy: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = self.listing.as_ref().and_then(|listing| listing.conflict(path)).cloned();
        let Some(file) = file.filter(|_| self.busy.insert(path.to_owned())) else { return };
        cx.notify();
        let this = cx.weak_entity();
        flow::start(&self.repo, window, cx, async move |flow| {
            let path = file.path.clone();
            if strategy == "accept" {
                mark(flow, file).await;
            } else {
                replace(flow, &path, Some(&file.stages), &[file.worktree], strategy, None).await;
            }
            flow.with(|cx| is_done(&this, &path, cx));
        });
    }

    fn undo(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy.insert(path.to_owned()) {
            return;
        }
        cx.notify();
        let (this, of) = (cx.weak_entity(), path.to_owned());
        undo(&self.repo, path, window, cx, move |cx| is_done(&this, &of, cx));
    }

    pub(super) fn solving_items(
        &self,
        listing: &Listing,
        list: usize,
        path: &str,
        cx: &mut Context<Self>,
    ) -> Vec<MenuItem> {
        let (repo, is_busy) = (self.repo.clone(), self.busy.contains(path));
        let others = |cx: &gpui::App| {
            let mut items = actions::menu_items(&repo, menus::solving(path, list == SOLVED), cx).into_iter();
            items.next().map(MenuItem::separated).into_iter().chain(items).collect::<Vec<_>>()
        };
        let this = cx.weak_entity();
        let does = |act: fn(&mut Self, &str, &mut Window, &mut Context<Self>)| {
            let (this, path) = (this.clone(), path.to_owned());
            move |window: &mut Window, cx: &mut gpui::App| {
                let _ = this.update(cx, |this, cx| act(this, &path, window, cx));
            }
        };
        if list == SOLVED {
            let undo = MenuItem::new(cx.t("conflicts.undo"), does(Self::undo)).disabled(is_busy);
            return [vec![undo], others(cx)].concat();
        }
        let file = listing.conflict(path);
        let can_mark = file.is_some_and(|file| not_markable(file, self.repo.read(cx), cx).is_none());
        let has = |side: fn(&ConflictFile) -> bool| file.is_some_and(side);
        let data = self.repo.read(cx).data();
        let texts = texts(cx);
        let [ours, theirs] = stopped::sides(data.stopped()).map(|side| side.text(&texts));
        let is_any = self.repo.read(cx).operations().is_any();
        let items = vec![
            MenuItem::new(
                cx.t("merge.open"),
                does(|this, path, _, cx| merge::open(&this.repo.clone(), path, cx)),
            ),
            MenuItem::new(
                cx.t("tabs.changes.openInTool"),
                does(|this, path, window, cx| open_tool(&this.repo.clone(), path, window, cx)),
            ),
            MenuItem::new(
                cx.t("tabs.changes.stageResolved"),
                does(|this, path, window, cx| this.solve_with(path, "accept", window, cx)),
            )
            .disabled(!can_mark)
            .separated(),
            MenuItem::new(ours, does(|this, path, window, cx| this.solve_with(path, "ours", window, cx)))
                .disabled(!has(|file| file.has_ours)),
            MenuItem::new(theirs, does(|this, path, window, cx| this.solve_with(path, "theirs", window, cx)))
                .disabled(!has(|file| file.has_theirs)),
            MenuItem::new(
                cx.t("common.delete"),
                does(|this, path, window, cx| this.solve_with(path, "delete", window, cx)),
            )
            .danger(),
        ];
        let items = items.into_iter().map(|item| if is_busy { item.disabled(true) } else { item }).collect();
        let all = MenuItem::new(
            cx.t("conflicts.markAll"),
            does(|this, _, window, cx| mark_all(&this.repo.clone(), window, cx)),
        );
        [items, others(cx), vec![all.disabled(is_any).separated()]].concat()
    }
}

fn is_done(view: &gpui::WeakEntity<ChangesView>, path: &str, cx: &mut gpui::App) {
    let _ = view.update(cx, |this, cx| {
        this.busy.remove(path);
        cx.notify();
    });
}
