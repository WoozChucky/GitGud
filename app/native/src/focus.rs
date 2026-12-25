//! The pull requests of all open repositories, on a page of their own.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, FocusHandle, Focusable, Global, ListAlignment,
    ListOffset, ListState, Role, SharedString, Subscription, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_app::pulls::{FocusFeed, FocusNote, FocusPr};
use gud_integrations::PrState;
use gud_ui_core::hosting::{Jump, LineIds};

use crate::app::{AppModel, Page};
use crate::bridge::Epoch;
use crate::hosting::pull_detail::{badge, described, title};
use crate::hosting::pulls::{state_key, state_name, state_row};
use crate::texts::{error_text, texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    is_ringed, one_line, row_ring, tab_list, time_ago, tooltip, visible, with_focus, Chip, ChipKind,
    IconButton, IconName, TabRows,
};

/// Whether the button for it can be used.
pub const IS_THERE: bool = true;

/// How many each repository is asked for. This is a look around and no deep
/// list.
const LIMIT: u32 = 25;

type Items = Rc<Vec<Rc<FocusPr>>>;

/// For what the feed is asked.
#[derive(Clone, PartialEq, Eq)]
struct Asked {
    profile: Option<String>,
    /// Of the accounts.
    revision: u64,
    state: PrState,
}

/// What is known. It outlives the page, so that coming back to it shows
/// something at once.
struct Feed {
    model: Entity<AppModel>,
    state: PrState,
    asked: Option<Asked>,
    /// The open repositories it was asked for.
    paths: BTreeSet<String>,
    poll: u64,
    items: Option<Items>,
    notes: Vec<SharedString>,
    error: Option<SharedString>,
    questions: Epoch,
    /// The page is there.
    is_seen: bool,
    _changes: Subscription,
}

struct Kept(Entity<Feed>);

impl Global for Kept {}

impl Feed {
    /// That of the window that is open.
    fn get(cx: &mut App) -> Entity<Self> {
        let model = AppModel::get(cx);
        if let Some(Kept(feed)) = cx.try_global::<Kept>() {
            if feed.read(cx).model == model {
                return feed.clone();
            }
        }
        let feed = cx.new(|cx| Self {
            state: PrState::Open,
            asked: None,
            paths: BTreeSet::new(),
            poll: 0,
            items: None,
            notes: Vec::new(),
            error: None,
            questions: Epoch::default(),
            is_seen: false,
            _changes: cx.observe(&model, |this: &mut Self, _, cx| this.follow(cx)),
            model,
        });
        cx.set_global(Kept(feed.clone()));
        feed
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let was_seen = std::mem::replace(&mut self.is_seen, model.page() == Page::Focus);
        let now = Asked {
            profile: model.profile().map(|profile| profile.id.clone()),
            revision: model.revision(),
            state: self.state,
        };
        let is_other = self.asked.as_ref().is_some_and(|asked| *asked != now);
        // One whose folder is gone has nothing to say.
        let there = model.tabs().tabs().iter().filter(|tab| !model.tabs().is_missing(&tab.path));
        let paths: BTreeSet<_> = there.map(|tab| tab.path.clone()).collect();
        let (has_others, poll) = (self.paths != paths, model.poll());
        if is_other {
            // It can be of another account.
            self.forget(cx);
        }
        if has_others {
            self.leave_out(&paths, cx);
        }
        let is_time = self.asked.is_none() || !was_seen || has_others || self.poll != poll;
        if self.is_seen && is_time {
            (self.asked, self.paths, self.poll) = (Some(now), paths, poll);
            self.ask(cx);
        }
    }

    fn forget(&mut self, cx: &mut Context<Self>) {
        let _ = self.questions.next(); // what is on its way does not count
        (self.asked, self.items, self.error) = (None, None, None);
        self.notes.clear();
        cx.notify();
    }

    /// Those of a tab that is closed go with it.
    fn leave_out(&mut self, open: &BTreeSet<String>, cx: &mut Context<Self>) {
        let Some(items) = &self.items else { return };
        if items.iter().any(|item| !open.contains(&item.repo_path)) {
            let left = items.iter().filter(|item| open.contains(&item.repo_path));
            self.items = Some(Rc::new(left.cloned().collect()));
            cx.notify();
        }
    }

    fn choose(&mut self, state: PrState, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            self.refresh(cx);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.forget(cx);
        self.follow(cx);
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let ticket = self.questions.next().and_also(model.ticket());
        let (paths, state) = (self.paths.iter().cloned().collect(), state_name(self.state).to_owned());
        let profile = model.profile_id();
        let work =
            |core: gud_app::Core| async move { core.focus_prs(profile, paths, state, Some(LIMIT)).await };
        model.bridge().clone().call(ticket, work, Self::answer, cx);
    }

    fn answer(&mut self, feed: Result<FocusFeed, String>, cx: &mut Context<Self>) {
        match feed {
            Ok(feed) => {
                let before = self.items.take();
                let items = feed.items.into_iter().map(Rc::new).collect();
                let items = with_unread(items, before.iter().flat_map(|items| &**items), &feed.notes);
                self.items = Some(Rc::new(items));
                self.notes = feed.notes.iter().map(|note| visible(&note.text).into()).collect();
                self.error = None;
            }
            // Nothing new could be found out; what is there still holds.
            Err(_) if self.items.is_some() => return,
            Err(error) => self.error = Some(visible(&error_text(&error, cx)).into()),
        }
        cx.notify();
    }
}

/// A repository that could not be read this time has what it had before.
fn with_unread<'a>(
    mut items: Vec<Rc<FocusPr>>,
    before: impl Iterator<Item = &'a Rc<FocusPr>>,
    notes: &[FocusNote],
) -> Vec<Rc<FocusPr>> {
    let is_unread = |item: &Rc<FocusPr>| notes.iter().any(|note| note.repo_path == item.repo_path);
    let read: BTreeSet<_> = items.iter().map(|item| item.repo_path.clone()).collect();
    let old = before.filter(|item| !read.contains(&item.repo_path) && is_unread(item)).cloned();
    let count = items.len();
    items.extend(old);
    if items.len() > count {
        items.sort_by(|a, b| b.pr.updated_at.cmp(&a.pr.updated_at));
    }
    items
}

pub struct FocusView {
    feed: Entity<Feed>,
    /// Those that `list` was made for, and what tells them apart.
    items: Items,
    lines: Rc<Vec<u64>>,
    ids: LineIds<(String, u64)>,
    list: TabRows,
    focus: FocusHandle,
    _changes: Subscription,
}

impl FocusView {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let feed = Feed::get(cx);
        // The page is made while the model tells of it.
        let of = feed.downgrade();
        cx.defer(move |cx| drop(of.update(cx, Feed::follow)));
        let mut this = Self {
            _changes: cx.observe(&feed, |this, _, cx| this.follow(cx)),
            feed,
            items: Rc::default(),
            lines: Rc::default(),
            ids: LineIds::default(),
            list: TabRows::new(ListState::new(0, ListAlignment::Top, px(200.))),
            focus: cx.focus_handle(),
        };
        this.follow(cx);
        this
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let items = self.feed.read(cx).items.clone().unwrap_or_default();
        if !Rc::ptr_eq(&items, &self.items) {
            let lines = self.ids.of(items.iter().map(|item| (item.repo_path.clone(), item.pr.number)));
            let stays = self.in_view(&lines);
            // Only what changed is measured again.
            let is_same = |(a, b): &(&Rc<FocusPr>, &Rc<FocusPr>)| {
                a.repo_path == b.repo_path && a.host == b.host && a.pr == b.pr
            };
            let same = self.items.iter().zip(&*items).take_while(is_same).count();
            self.list.list.splice(same..self.items.len(), items.len() - same);
            // GPUI would go on behind what is new, even when that is everything.
            self.list.list.scroll_to(stays.unwrap_or_default());
            (self.items, self.lines) = (items, Rc::new(lines));
        }
        cx.notify();
    }

    /// Where to scroll to among `lines`, so that the first one in view stays
    /// where it is, or the next one that is still there. Who is at the top sees
    /// what is new there.
    fn in_view(&self, lines: &[u64]) -> Option<ListOffset> {
        let top = self.list.list.logical_scroll_top();
        if top.item_ix == 0 && top.offset_in_item <= px(0.) {
            return None;
        }
        self.lines.iter().enumerate().skip(top.item_ix).find_map(|(at, id)| {
            let offset_in_item = if at == top.item_ix { top.offset_in_item } else { px(0.) };
            let item_ix = lines.iter().position(|line| line == id)?;
            Some(ListOffset { item_ix, offset_in_item })
        })
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (of, again) = (self.feed.clone(), self.feed.clone());
        let choose = move |state, cx: &mut App| of.update(cx, |feed, cx| feed.choose(state, cx));
        let refresh = IconButton::new("refresh", IconName::Fetch, cx.t("common.refreshTitle"));
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .py(px(8.))
            .border_b_1()
            .border_color(tokens(cx).border)
            .child(state_row(self.feed.read(cx).state, choose, cx))
            .child(div().flex_1())
            .child(refresh.on_click(move |_, _, cx| again.update(cx, Feed::refresh)))
    }

    fn row(&self, at: usize, cx: &App) -> AnyElement {
        let Some(item) = self.items.get(at).cloned() else { return gpui::Empty.into_any_element() };
        let (tokens, pull) = (tokens(cx), &item.pr);
        let (repo, title) = (one_line(&item.repo_name), title(pull, cx));
        let hint = texts(cx).with("tabs.focus.jumpTitle", &[("number", &pull.number)]);
        let said = format!("{} · {}", one_line(&pull.author.login), time_ago(&pull.updated_at, cx));
        let draft = pull.draft.then(|| Chip::state(ChipKind::Draft, &cx.t("tabs.pulls.badgeDraft")));
        let jump = {
            let item = item.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                let (path, host) = (item.repo_path.clone(), item.host.clone());
                let jump = Jump { path, host, pull: item.pr.clone() };
                AppModel::get(cx).update(cx, |model, cx| model.jump_to_pull(jump, cx));
            }
        };
        let line = div()
            .id("pull")
            .test_support()
            .role(Role::Button)
            .aria_label(format!("{repo} #{} {title}", pull.number))
            .aria_description(described(pull, cx))
            .relative()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(5.))
            .border_b_1()
            .border_color(tokens.border)
            .cursor_pointer()
            .hover(|style| style.bg(tokens.wash_row))
            .tooltip(tooltip(hint))
            .on_click(jump)
            .child(
                div()
                    .flex_none()
                    .min_w(px(90.))
                    .max_w(px(160.))
                    .truncate()
                    .font_weight(tokens.semibold)
                    .text_color(tokens.accent)
                    .child(repo),
            )
            .child(
                div()
                    .flex_none()
                    .min_w(px(44.))
                    .font_weight(tokens.semibold)
                    .text_color(tokens.fg_dim)
                    .child(format!("#{}", pull.number)),
            )
            .child(div().flex_1().min_w_0().truncate().child(title))
            .children(draft)
            .children(badge(pull, cx))
            .child(
                div()
                    .flex_none()
                    .max_w(gpui::relative(0.4))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(tokens.fg_dim)
                    .child(said),
            );
        with_focus("pull", move |focus, window, cx| {
            let ringed = is_ringed(&focus, window, cx);
            line.when(ringed, |this| this.child(row_ring(cx))).track_focus(&focus.tab_stop(true))
        })
        .into_any_element()
    }

    /// What is above the list: why there is none, and what is missing in it.
    fn said(&self, cx: &App) -> Vec<SharedString> {
        let feed = self.feed.read(cx);
        let mut said: Vec<_> = feed.error.iter().chain(&feed.notes).cloned().collect();
        match &feed.items {
            None if feed.error.is_none() => said.push(cx.t("common.loading")),
            // Notes already explain an empty feed.
            Some(items) if items.is_empty() && said.is_empty() => {
                let state = cx.t(state_key(feed.state));
                said.push(texts(cx).with("tabs.focus.empty", &[("state", &state)]).into());
            }
            _ => {}
        }
        said
    }
}

/// What has the keyboard when the page opens.
impl Focusable for FocusView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FocusView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let said = self.said(cx);
        let notes = said.into_iter().enumerate().map(|(at, note)| {
            let line = div().id(("note", at)).test_support().role(Role::Label).aria_label(note.clone());
            line.child(note)
        });
        let notes: Vec<_> = notes.collect();
        // Many of them must not leave the list without room.
        let notes = (!notes.is_empty()).then(|| {
            let place = div().id("notes").flex_none().max_h(gpui::relative(0.4)).overflow_y_scroll();
            place.px(px(14.)).py(px(6.)).text_color(tokens.fg_dim).children(notes)
        });
        let lines = self.lines.clone();
        let key = move |at: usize, _: &App| Some(lines.get(at)?.to_string().into());
        let rows = tab_list(&self.list, key, cx.processor(|this, at, _, cx| this.row(at, cx)));
        let list =
            div().relative().flex_1().min_h_0().child(rows).child(Scrollbar::vertical(&self.list.list));
        div()
            .id("focus-view")
            .test_support()
            .role(Role::Region)
            .aria_label(cx.t("tabs.focusTitle"))
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(self.head(cx))
            .children(notes)
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use gud_integrations::{PullRequest, UserRef};

    use super::*;

    fn item(name: &str, number: u64, day: u8) -> Rc<FocusPr> {
        let time = format!("2026-01-{day:02}T00:00:00Z");
        let pr = PullRequest {
            number,
            title: "One".into(),
            state: PrState::Open,
            author: UserRef { login: "ana".into(), avatar_url: None },
            source_branch: "topic".into(),
            target_branch: "main".into(),
            draft: false,
            created_at: time.clone(),
            updated_at: time,
            url: String::new(),
            labels: Vec::new(),
            body: String::new(),
            head_commit: None,
        };
        let host = serde_json::from_value(serde_json::json!({
            "profile": "default", "provider": "github", "server": null,
            "repo": { "owner": "o", "name": name }, "login": "",
        }));
        Rc::new(FocusPr { repo_path: format!("C:/{name}"), repo_name: name.into(), host: host.unwrap(), pr })
    }

    #[test]
    fn what_could_not_be_read_this_time_keeps_what_it_had() {
        let before = [item("a", 1, 9), item("b", 2, 8), item("c", 3, 7)];
        let numbers = |now: Vec<Rc<FocusPr>>, notes: &[&str]| {
            let note = |name: &&str| FocusNote { repo_path: format!("C:/{name}"), text: "no".into() };
            let notes: Vec<_> = notes.iter().map(note).collect();
            let items = with_unread(now, before.iter(), &notes);
            items.iter().map(|item| item.pr.number).collect::<Vec<_>>()
        };
        assert_eq!(numbers(vec![item("b", 4, 8)], &["a"]), [1, 4], "`c` has none any more");
        assert_eq!(numbers(vec![], &["ab"]), [0; 0]);
        assert_eq!(numbers(vec![], &["a", "b", "c"]), [1, 2, 3]);
    }
}
