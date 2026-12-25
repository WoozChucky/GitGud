//! Where HEAD and the branches have been, to find commits again.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, point, prelude::*, px, uniform_list, AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Point, Role, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_git::ops::reflog::ReflogEntry;
use gud_integrations::time::epoch;
use gud_ui_core::menus;
use gud_ui_core::repo::head;

use crate::app::{actions, AppModel, RepoState};
use crate::bridge::{Epoch, Ticket};
use crate::code::Patch;
use crate::dates;
use crate::overlay::{self, title, Modal, ModalId};
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{
    is_by_keyboard, mono, one_line, tooltip, visible, Button, Select, SelectEvent, SelectOption, SCROLLBAR,
};

/// Whether the menu entry for it can be used.
pub const IS_THERE: bool = true;

const LINE: Pixels = px(27.);

/// The arrows go through entries. The change of one is asked for when they rest.
const PAUSE: Duration = Duration::from_millis(150);

pub fn open(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    let repo = repo.clone();
    // Once the click is over that asks for it.
    window.defer(cx, move |window, cx| {
        let view = cx.new(|cx| Reflog::new(&repo, window, cx));
        let first = view.read(cx).list.clone();
        let modal = Modal::new(cx.t("repoHeader.reflog"), view.clone(), first);
        let id = overlay::open_modal(modal.width(px(760.)).close_on_backdrop(), window, cx);
        view.update(cx, |view, _| view.id = id);
    });
}

enum Entries {
    Loading,
    /// None, or why there are none.
    Said(SharedString),
    Some(Rc<Vec<ReflogEntry>>),
}

struct Reflog {
    repo: Entity<RepoState>,
    refs: Entity<Select>,
    entries: Entries,
    chosen: Option<usize>,
    /// What the chosen entry changed.
    patch: Entity<Patch>,
    /// Where HEAD and the branches were when the entries were read.
    seen: Option<Places>,
    list: FocusHandle,
    scroll: UniformListScrollHandle,
    lists: Epoch,
    patches: Epoch,
    /// Whether the change of the chosen entry is not asked for yet.
    is_waiting: bool,
    id: ModalId,
    _changes: [Subscription; 3],
}

/// HEAD, and the branches.
fn refs(repo: &RepoState) -> Vec<SelectOption> {
    let branches = repo.facts().branches.iter();
    let branches = branches.map(|branch| SelectOption::new(branch.name.clone(), one_line(&branch.name)));
    std::iter::once(SelectOption::new("", "HEAD")).chain(branches).collect()
}

/// HEAD with its branch, and what each branch points at.
type Places = ([Option<String>; 2], Vec<(String, String)>);

/// None while they are read: that nothing is known yet is no change.
fn places(repo: &RepoState) -> Option<Places> {
    let data = repo.data();
    let status = data.status.as_ref()?;
    let head = [head(status).map(str::to_owned), status.branch.clone()];
    let branches = data.branches.as_ref()?.iter();
    Some((head, branches.map(|branch| (branch.name.clone(), branch.oid.clone())).collect()))
}

/// Where an entry is after new ones came in front of it.
fn same(old: &[ReflogEntry], at: usize, new: &[ReflogEntry]) -> Option<usize> {
    let entry = old.get(at)?;
    let is = |other: &ReflogEntry| {
        (&other.oid, &other.subject, &other.date) == (&entry.oid, &entry.subject, &entry.date)
    };
    let moved = (at + new.len()).checked_sub(old.len()).filter(|at| new.get(*at).is_some_and(is));
    moved.or_else(|| new.iter().position(is))
}

impl Reflog {
    fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let options = refs(repo.read(cx));
        let refs = cx.new(|cx| Select::new(cx.t("repoHeader.reflogSelectTitle"), options, "", cx));
        let profile = AppModel::get(cx).read(cx).ticket();
        let changes = [
            cx.subscribe(&refs, |this, _, _: &SelectEvent, cx| this.read(cx)),
            // The dialog may be there before they are read.
            cx.observe(repo, |this, repo, cx| this.follow_refs(&repo, cx)),
            // Another profile has other repositories.
            cx.observe_in(&AppModel::get(cx), window, move |this, _, window, cx| {
                if !profile.holds() {
                    this.close(window, cx);
                }
            }),
        ];
        let mut this = Self {
            repo: repo.clone(),
            refs,
            entries: Entries::Loading,
            chosen: None,
            patch: cx.new(|cx| Patch::new(window, cx)),
            seen: places(repo.read(cx)),
            list: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            lists: Epoch::default(),
            patches: Epoch::default(),
            is_waiting: false,
            id: ModalId::NONE,
            _changes: changes,
        };
        this.read(cx);
        this
    }

    /// Not from inside of its own update.
    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.defer(cx, move |window, cx| overlay::close_modal(id, window, cx));
    }

    fn follow_refs(&mut self, repo: &Entity<RepoState>, cx: &mut Context<Self>) {
        let options = refs(repo.read(cx));
        let before = self.refs.read(cx).value();
        self.refs.update(cx, |refs, cx| refs.set_options(options, &before, cx));
        // The branch that was shown is gone, and HEAD is chosen in its place.
        let is_other = self.refs.read(cx).value() != before;
        let now = places(repo.read(cx));
        let has_moved = now.is_some() && self.seen.is_some() && now != self.seen;
        if now.is_some() {
            self.seen = now;
        }
        if is_other {
            self.read(cx);
        } else if has_moved {
            self.ask(cx);
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.chosen = None;
        self.patches.end();
        self.entries = Entries::Loading;
        cx.notify();
        self.ask(cx);
    }

    /// What is there stays until the answer comes.
    fn ask(&mut self, cx: &mut Context<Self>) {
        let of = Some(self.refs.read(cx).value().to_string()).filter(|name| !name.is_empty());
        let repo = self.repo.read(cx);
        let (bridge, path) = (repo.bridge().clone(), repo.path().to_owned());
        let ticket = self.lists.next().and_also(repo.ticket());
        // Git calls it an error to ask for the past of what has none yet.
        let is_new = repo.data().status.as_ref().is_some_and(|status| head(status).is_none());
        let done =
            move |this: &mut Self, entries: Result<Vec<ReflogEntry>, String>, cx: &mut Context<Self>| {
                let before = std::mem::replace(&mut this.entries, Entries::Loading);
                this.entries = match entries {
                    Ok(entries) if !entries.is_empty() => Entries::Some(Rc::new(entries)),
                    Err(error) if !is_new => Entries::Said(visible(&error).into()),
                    _ => Entries::Said(cx.t("tabs.reflog.none")),
                };
                match before {
                    Entries::Some(old) => {
                        this.chosen = this.chosen.and_then(|at| match &this.entries {
                            Entries::Some(new) => same(&old, at, new),
                            _ => None,
                        });
                        if this.chosen.is_none() {
                            this.patches.end();
                        }
                    }
                    _ => this.scroll.scroll_to_item(0, ScrollStrategy::Top),
                }
                cx.notify();
            };
        bridge.call(ticket, |core| async move { core.repo_reflog(path, of).await }, done, cx);
    }

    fn entry(&self, at: usize) -> Option<&ReflogEntry> {
        match &self.entries {
            Entries::Some(entries) => entries.get(at),
            _ => None,
        }
    }

    /// `pause` is how long its change can wait, for whoever goes on to another.
    fn choose(&mut self, at: usize, pause: Option<Duration>, cx: &mut Context<Self>) {
        let Some(entry) = self.entry(at) else { return };
        let (oid, label) = (entry.oid.clone(), one_line(&entry.subject));
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        let is_same = self.chosen.and_then(|chosen| self.entry(chosen)).is_some_and(|old| old.oid == oid);
        self.chosen = Some(at);
        cx.notify();
        // The mouse does not wait for what the keyboard has begun.
        if is_same && (pause.is_some() || !self.is_waiting) {
            return;
        }
        let loading = cx.t("common.loading");
        self.patch.update(cx, |patch, cx| patch.say(loading, cx));
        let ticket = self.patches.next().and_also(self.repo.read(cx).ticket());
        self.is_waiting = pause.is_some();
        let Some(pause) = pause else { return self.load(ticket, oid, label, cx) };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause).await;
            let _ = this.update(cx, |this, cx| {
                if ticket.holds() {
                    this.is_waiting = false;
                    this.load(ticket, oid, label, cx);
                }
            });
        })
        .detach();
    }

    fn load(&mut self, ticket: Ticket, oid: String, label: SharedString, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let (bridge, path) = (repo.bridge().clone(), repo.path().to_owned());
        let done = move |this: &mut Self, text: Result<String, String>, cx: &mut Context<Self>| {
            let none = cx.t("tabs.reflog.noDiff");
            this.patch.update(cx, |patch, cx| match text {
                Ok(text) if text.trim().is_empty() => patch.say(none, cx),
                Ok(text) => patch.show(label, text, cx),
                Err(error) => patch.say(error.into(), cx),
            });
        };
        let target = format!("commit:{oid}");
        bridge.call(ticket, |core| async move { core.repo_diff(path, target, None).await }, done, cx);
    }

    fn menu(&mut self, at: usize, place: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(at, None, cx);
        if let Some(entry) = self.entry(at) {
            actions::open_menu(&self.repo, menus::reflog(&entry.oid, &entry.subject), place, window, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Entries::Some(entries) = &self.entries else { return };
        let last = entries.len() - 1;
        let page = (self.scroll.0.borrow().base_handle.bounds().size.height / LINE) as usize;
        let from = self.chosen;
        let key = &event.keystroke;
        if key.modifiers.control || key.modifiers.alt {
            return;
        }
        let to = match key.key.as_str() {
            "down" => from.map_or(0, |at| at + 1),
            "up" => from.map_or(0, |at| at.saturating_sub(1)),
            "pagedown" => from.unwrap_or(0) + page.max(1),
            "pageup" => from.unwrap_or(0).saturating_sub(page.max(1)),
            "home" => 0,
            "end" => last,
            "menu" => return self.menu_below(window, cx),
            "f10" if key.modifiers.shift => return self.menu_below(window, cx),
            _ => return,
        };
        self.choose(to.min(last), Some(PAUSE), cx);
        cx.stop_propagation();
    }

    /// With the keyboard: below the chosen line.
    fn menu_below(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.chosen else { return };
        let list = self.scroll.0.borrow().base_handle.clone();
        let top = list.bounds().top() + list.offset().y + LINE * (at + 1) as f32;
        let place =
            point(list.bounds().left() + px(6.), top.clamp(list.bounds().top(), list.bounds().bottom()));
        self.menu(at, place, window, cx);
        cx.stop_propagation();
    }

    fn lines(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Entries::Some(entries) = &self.entries else { return Vec::new() };
        let tokens = tokens(cx);
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        let has_bar = height > px(0.) && LINE * entries.len() as f32 > height;
        let is_ringed = self.list.is_focused(window) && is_by_keyboard(cx);
        let small = |text: SharedString| {
            div().flex_none().text_size(tokens.text_sm).text_color(tokens.fg_dim).child(text)
        };
        let lines = entries.get(range.clone()).unwrap_or_default().iter().zip(range);
        lines
            .map(|(entry, at)| {
                let is_chosen = self.chosen == Some(at);
                let subject = one_line(&entry.subject);
                // As Git writes it: `2026-12-21 23:21:22 +0000`.
                let time = epoch(&entry.date.replacen(' ', "T", 1).replace(' ', ""));
                // What is looked for was lost at some time of the day.
                let exact =
                    time.map_or_else(|| one_line(&entry.date), |time| dates::date_and_time(time).into());
                let ago = time.map_or_else(|| exact.clone(), |time| dates::when(time, cx));
                let short: SharedString = entry.oid.chars().take(7).collect::<String>().into();
                let selector = one_line(&entry.selector);
                let line = div()
                    .id(("entry", at))
                    .test_support()
                    .role(Role::ListBoxOption)
                    .aria_label(format!("{selector} {subject}"))
                    .aria_selected(is_chosen)
                    .relative()
                    .w_full()
                    .h(LINE)
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(6.))
                    .border_t_1()
                    .border_color(tokens.border)
                    .cursor_pointer()
                    .map(|this| match is_chosen {
                        true => this.bg(tokens.wash_selected),
                        false => this.hover(|style| style.bg(tokens.wash_white)),
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(at, None, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.menu(at, event.position, window, cx);
                        }),
                    )
                    .child(mono(small(selector), cx))
                    .child(
                        div()
                            .id("subject")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(tokens.text_md)
                            .tooltip(tooltip(subject.clone()))
                            .child(subject),
                    )
                    .child(small(exact).id("date").when(!ago.is_empty(), |this| this.tooltip(tooltip(ago))))
                    .child(mono(small(short), cx).id("oid").tooltip(tooltip(entry.oid.clone())))
                    .when(is_chosen && is_ringed, |this| {
                        this.child(div().absolute().inset_0().border_1().border_color(tokens.accent_line))
                    });
                div().w_full().when(has_bar, |this| this.pr(SCROLLBAR)).child(line).into_any_element()
            })
            .collect()
    }
}

impl Render for Reflog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let room = window.viewport_size().height;
        let hint = |text: SharedString| {
            let line = tokens.text_sm * 1.5;
            div().text_size(tokens.text_sm).line_height(line).text_color(tokens.fg_dim).child(text)
        };
        let close = Button::new("close", cx.t("common.close"));
        let close = close.on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let top = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(title(cx.t("repoHeader.reflog"), cx))
            .child(
                div()
                    .id("refs")
                    .min_w_0()
                    .tooltip(tooltip(cx.t("repoHeader.reflogSelectTitle")))
                    .child(self.refs.clone()),
            )
            .child(div().flex_1())
            .child(close);
        let body = match &self.entries {
            Entries::Loading => hint(cx.t("common.loading")).into_any_element(),
            Entries::Said(text) => hint(text.clone())
                .id("said")
                .test_support()
                .role(Role::Status)
                .aria_label(text.clone())
                .into_any_element(),
            Entries::Some(entries) => {
                let height = (LINE * entries.len() as f32).min(room * 0.4);
                let lines = uniform_list("lines", entries.len(), cx.processor(Self::lines));
                div()
                    .relative()
                    .flex_none()
                    .h(height)
                    .child(lines.size_full().track_scroll(&self.scroll))
                    .child(Scrollbar::vertical(&self.scroll))
                    .into_any_element()
            }
        };
        let list = div()
            .id("entries")
            .test_support()
            .role(Role::ListBox)
            .aria_label(cx.t("repoHeader.reflog"))
            .track_focus(&self.list)
            .on_key_down(cx.listener(Self::on_key))
            .flex_none()
            .child(body);
        let patch = self.chosen.map(|_| {
            div()
                .flex_none()
                .h(room * 0.3)
                .bg(tokens.bg)
                .border_1()
                .border_color(tokens.border)
                .rounded(tokens.radius_sm)
                .overflow_hidden()
                .child(self.patch.clone())
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(top)
            .child(hint(cx.t("tabs.reflog.hint")))
            .child(list)
            .children(patch)
    }
}
