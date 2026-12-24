//! How each line of the sidebar looks.
//!
//! What the mouse does belongs to the last picture, and the lists can have
//! changed since. So the handlers know which line it is, and not where.

use std::rc::Rc;

use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, AnyElement, App, ClickEvent, Context, ElementId,
    Entity, Hsla, Role, SharedString, Window,
};
use gpui_base::{A11yDisabledExt as _, TestSupportExt as _};
use gud_git::{BranchInfo, SubmoduleInfo, SubmoduleState, WorktreeInfo};
use gud_ui_core::menus::Action;
use gud_ui_core::tabs::repo_name;

use super::column::{Line, Place};
use super::rows::{leaf, Key, Row, Section};
use super::{is_same_path, MenuAt, SidebarView};
use crate::app::{actions, DraggedRef, Grip, RepoState};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{caps, is_ringed, lit_when, steady, tooltip, Anchor, EmptyState, Icon, IconName, Press};

const ROW: f32 = 26.;
const HEAD: f32 = 30.;

/// The sections for what is on servers have nothing to show before step 5.
const NOT_YET: &str = "Not in the native interface yet";

pub(super) fn height(row: &Row) -> Line {
    match row {
        Row::Head { .. } => Line::Head(HEAD),
        Row::Remote { .. } | Row::Folder { .. } | Row::Item { .. } => Line::Row(ROW),
        Row::Empty(_) | Row::NoMatch | Row::Connect => Line::Text,
        Row::End { open } => Line::End(if *open { 7. } else { 1. }),
    }
}

/// A button with an icon that is smaller than the others.
pub(super) fn small_button(
    press: Press,
    icon: IconName,
    size: f32,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let tokens = tokens(cx);
    let disabled = press.disabled;
    press
        .element(1., tokens.radius_sm, window, cx)
        .size(px(size))
        .justify_center()
        .rounded(tokens.radius_sm)
        .text_color(tokens.fg_dim)
        .hover(lit_when(!disabled, |style| style.bg(tokens.wash_white_strong).text_color(tokens.fg)))
        .child(Icon::new(icon).size(px(15.)))
        .a11y_disabled(disabled)
}

/// A few letters at the end of a line.
struct Badge {
    text: SharedString,
    colour: Hsla,
    tooltip: Option<SharedString>,
    /// For screen readers.
    said: SharedString,
}

/// A button at the end of a line.
struct Button {
    icon: IconName,
    label: SharedString,
    action: Action,
}

struct Shown {
    id: ElementId,
    icon: IconName,
    label: SharedString,
    tooltip: SharedString,
    is_current: bool,
    is_dim: bool,
    badges: Vec<Badge>,
    buttons: Vec<Button>,
    /// What it is when it is dragged, and the commit it is at.
    grip: Option<(Grip, String)>,
}

impl Shown {
    fn new(id: String, icon: IconName, label: SharedString, tooltip: impl Into<SharedString>) -> Self {
        Self {
            id: SharedString::from(id).into(),
            icon,
            label,
            tooltip: tooltip.into(),
            is_current: false,
            is_dim: false,
            badges: Vec::new(),
            buttons: Vec::new(),
            grip: None,
        }
    }

    fn note(mut self, text: impl Into<SharedString>, colour: Hsla) -> Self {
        let text = text.into();
        self.badges.push(Badge { said: text.clone(), text, colour, tooltip: None });
        self
    }
}

fn owned(text: &str) -> SharedString {
    text.to_owned().into()
}

/// `WIP on main: 1a2b3c4 Subject` without what Git puts before it.
fn stash_label(subject: &str) -> &str {
    let rest = subject.strip_prefix("WIP on ").or_else(|| subject.strip_prefix("On "));
    let rest = rest.and_then(|rest| rest.split_once(':')).filter(|(branch, _)| !branch.is_empty());
    rest.and_then(|(_, rest)| rest.strip_prefix(' ')).unwrap_or(subject)
}

fn branch(branch: &BranchInfo, is_hidden: bool, cx: &App) -> Shown {
    let tokens = tokens(cx);
    let (name, texts) = (&branch.name, texts(cx));
    let follows = branch.upstream.as_ref().map(|name| format!(" ⇄ {name}")).unwrap_or_default();
    let tooltip = format!("{name}{follows}\n{}", branch.subject);
    let icon = if branch.is_current { IconName::Check } else { IconName::Branch };
    let mut shown = Shown::new(format!("branch:{name}"), icon, owned(leaf(name)), tooltip);
    shown.is_current = branch.is_current;
    shown.is_dim = is_hidden;
    shown.grip = Some((Grip::Branch(name.clone()), branch.oid.clone()));
    for (n, sign, key, colour) in [
        (branch.ahead, '↑', "sidebar.nAhead", tokens.accent),
        (branch.behind, '↓', "sidebar.nBehind", tokens.orange),
    ] {
        if n > 0 {
            let said = SharedString::from(texts.with(key, &[("n", &n)]));
            let text = format!("{sign}{n}").into();
            shown.badges.push(Badge { text, colour, tooltip: Some(said.clone()), said });
        }
    }
    if branch.upstream.is_none() {
        shown.badges.push(Badge {
            text: cx.t("sidebar.localOnly"),
            colour: tokens.fg_faint,
            tooltip: Some(cx.t("branches.noUpstreamHint")),
            said: cx.t("sidebar.localOnly"),
        });
    }
    if !branch.is_current {
        let (icon, label) = if shown.is_dim {
            (IconName::EyeOff, cx.t("sidebar.showBranch"))
        } else {
            (IconName::Eye, cx.t("sidebar.hideBranch"))
        };
        let action = Action::SetHidden { branches: vec![name.clone()], hidden: !shown.is_dim };
        shown.buttons.push(Button { icon, label, action });
    }
    shown
}

fn worktree(worktree: &WorktreeInfo, open: &str, cx: &App) -> Shown {
    let label = match &worktree.branch {
        Some(branch) => owned(branch),
        None => cx.t("tabs.worktrees.detached"),
    };
    let is_stale = worktree.prunable.is_some();
    let note = if is_stale {
        cx.t("tabs.worktrees.stale")
    } else if worktree.is_main {
        cx.t("tabs.worktrees.mainBadge")
    } else {
        owned(repo_name(&worktree.path))
    };
    let id = format!("worktree:{}", worktree.path);
    let mut shown =
        Shown::new(id, IconName::Worktree, label, owned(&worktree.path)).note(note, tokens(cx).fg_faint);
    shown.is_current = is_same_path(&worktree.path, open);
    shown.is_dim = is_stale;
    shown
}

fn submodule(submodule: &SubmoduleInfo, cx: &App) -> Shown {
    let tokens = tokens(cx);
    let at = submodule.describe.as_ref().unwrap_or(&submodule.oid);
    let tooltip = format!("{}\n{at}", submodule.path);
    let id = format!("submodule:{}", submodule.path);
    let shown = Shown::new(id, IconName::Submodule, owned(&submodule.path), tooltip);
    match submodule.state {
        SubmoduleState::InSync => shown,
        SubmoduleState::Uninitialized => {
            shown.note(cx.t("tabs.submodules.badgeUninitialized"), tokens.fg_faint)
        }
        SubmoduleState::Modified => shown.note(cx.t("tabs.submodules.badgeModified"), tokens.amber),
        SubmoduleState::Conflicted => shown.note(cx.t("tabs.submodules.badgeConflict"), tokens.red),
    }
}

type OnPress = Box<dyn Fn(&Entity<RepoState>, &mut Window, &mut App)>;

/// A button of a heading.
struct HeadButton {
    icon: IconName,
    label: SharedString,
    disabled: bool,
    run: OnPress,
}

impl HeadButton {
    fn new(
        icon: IconName,
        label: SharedString,
        run: impl Fn(&Entity<RepoState>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { icon, label, disabled: false, run: Box::new(run) }
    }

    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl SidebarView {
    pub(super) fn line(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(place.line).cloned() else { return gpui::Empty.into_any_element() };
        match row {
            Row::Head { section, count, open } => self.head(place, section, count, open, window, cx),
            Row::Remote { .. } | Row::Folder { .. } | Row::Item { .. } => {
                match row.key(&self.data).zip(self.shown(&row, cx)) {
                    Some((key, shown)) => self.row(place, &row, key, shown, window, cx),
                    None => gpui::Empty.into_any_element(),
                }
            }
            Row::Empty(section) => self.empty(section, cx),
            Row::End { .. } => {
                div().size_full().border_b_1().border_color(tokens(cx).border).into_any_element()
            }
            Row::NoMatch => {
                let state = EmptyState::new(IconName::Search, cx.t("empty.filterTitle"));
                wide(state.hint(cx.t("empty.filterHint")).compact())
            }
            Row::Connect => connect(window, cx).into_any_element(),
        }
    }

    // ---- headings ----

    fn title(&self, section: Section, cx: &App) -> (IconName, SharedString) {
        match section {
            Section::Branches => (IconName::Branch, cx.t("tabLabels.local")),
            Section::Remotes => (IconName::Cloud, cx.t("tabLabels.remote")),
            Section::Stashes => (IconName::Stash, cx.t("tabLabels.stashes")),
            Section::Tags => (IconName::Tag, cx.t("tabLabels.tags")),
            Section::Worktrees => (IconName::Worktree, cx.t("tabLabels.worktrees")),
            Section::Submodules => (IconName::Submodule, cx.t("tabLabels.submodules")),
            Section::Pulls => (IconName::Pulls, cx.t("tabLabels.pulls")),
            Section::Issues => {
                let host = match self.servers.as_ref().and_then(|servers| servers.host.as_deref()) {
                    Some("azure-devops") => return (IconName::Ring, cx.t("tabs.issues.workItems")),
                    Some("gitlab") => "GitLab",
                    Some("codeberg") => "Codeberg",
                    _ => "GitHub",
                };
                (IconName::Ring, texts(cx).with("tabs.issues.title", &[("host", &host)]).into())
            }
            Section::Jira => (IconName::Jira, cx.t("tabLabels.jira")),
            Section::Trello => (IconName::Trello, cx.t("tabLabels.trello")),
        }
    }

    fn head_buttons(&self, section: Section, cx: &App) -> Vec<HeadButton> {
        fn none<T>(list: &Option<std::sync::Arc<Vec<T>>>) -> bool {
            list.as_ref().is_none_or(|list| list.is_empty())
        }
        let plus = |label, run: fn(&Entity<RepoState>, &mut Window, &mut App)| {
            HeadButton::new(IconName::Plus, label, run)
        };
        let data = &self.data;
        match section {
            Section::Branches => vec![plus(cx.t("modal.createBranch"), actions::create_branch)],
            Section::Remotes => vec![plus(cx.t("modal.addRemote"), actions::add_remote)],
            Section::Stashes => {
                let is_clean = data.status.as_ref().is_none_or(|status| status.entries.is_empty());
                vec![plus(cx.t("modal.stash"), actions::stash).disabled(is_clean)]
            }
            Section::Tags => {
                let push =
                    HeadButton::new(IconName::Push, cx.t("tabs.tags.pushAllTitle"), actions::push_tags);
                let nothing = none(&data.tags) || none(&data.remotes);
                vec![push.disabled(nothing), plus(cx.t("modal.createTag"), actions::create_tag)]
            }
            Section::Worktrees => vec![plus(cx.t("modal.addWorktree"), actions::add_worktree)],
            Section::Submodules => {
                let label = cx.t("tabs.submodules.updateAllTitle");
                vec![HeadButton::new(IconName::Fetch, label, actions::update_submodules)]
            }
            Section::Pulls => {
                let mut branches = data.branches.iter().flat_map(|list| list.iter());
                let current = branches.find(|branch| branch.is_current).map(|branch| branch.name.clone());
                let label = match &current {
                    Some(name) => texts(cx).with("menu.pushAndPr", &[("name", name)]).into(),
                    None => cx.t("menu.openPullRequest"),
                };
                let disabled = current.is_none() || none(&data.remotes);
                let run = move |repo: &Entity<RepoState>, window: &mut Window, cx: &mut App| {
                    if let Some(name) = current.clone() {
                        actions::perform(repo, Action::PushForReview(name), window, cx);
                    }
                };
                vec![HeadButton::new(IconName::Plus, label, run).disabled(disabled)]
            }
            _ => Vec::new(),
        }
    }

    fn head(
        &self,
        place: Place,
        section: Section,
        count: Option<usize>,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = tokens(cx);
        let key = Rc::new(Key::Head(section));
        let (icon, title) = self.title(section, cx);
        let is_cursor = self.cursor.0 == place.line;
        let has_focus = is_cursor && self.focus.is_focused(window);
        let ringed = is_cursor && is_ringed(&self.focus, window, cx);
        let tabbed = is_cursor && self.focus.contains_focused(window, cx);
        let buttons: Vec<_> = self
            .head_buttons(section, cx)
            .into_iter()
            .enumerate()
            .map(|(at, button)| {
                let id = SharedString::from(format!("head:{}:{at}", section.id()));
                let mut press = Press::new(id, button.label.clone());
                press.tooltip = Some(button.label);
                press.disabled = button.disabled;
                press.mouse_only = !tabbed;
                let (repo, run, this, key) = (self.repo.clone(), button.run, cx.weak_entity(), key.clone());
                press.on_click = Some(Box::new(move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = this.update(cx, |this, cx| this.press(&key, cx));
                    run(&repo, window, cx);
                }));
                small_button(press, button.icon, 24., window, cx)
            })
            .collect();
        let small = |icon| Icon::new(icon).size(px(13.));
        let count_text = count.map(|count| count.to_string());
        div()
            .id(SharedString::from(format!("head:{}", section.id())))
            .test_support()
            .role(Role::TreeItem)
            .aria_label(title.clone())
            .when_some(count_text.clone(), |this, count| this.aria_description(count))
            .aria_expanded(open)
            .aria_level(1)
            .when(has_focus, |this| this.aria_active_descendant())
            // Lines pass below it while it stays at the top. Elsewhere it would
            // cover the line above it, where a pixel is not a whole one.
            .when(place.pinned, |this| this.bg(tokens.bg_alt).block_mouse_except_scroll())
            .relative()
            .size_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .pr(px(8.))
            .cursor_pointer()
            .text_color(tokens.fg_dim)
            .font_weight(tokens.semibold)
            .hover(|style| style.text_color(tokens.fg))
            .on_any_mouse_down({
                let key = key.clone();
                cx.listener(move |this, _, _, cx| this.press(&key, cx))
            })
            .on_click({
                let key = key.clone();
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.on_click(&key, event.click_count(), window, cx);
                })
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(6.))
                    .pr(px(4.))
                    .child(small(if open { IconName::Down } else { IconName::Right }))
                    .child(small(icon))
                    .child(caps(title, cx).min_w_0())
                    .children(count_text.map(|count| {
                        div()
                            .flex_none()
                            .text_size(tokens.text_sm)
                            .font_weight(tokens.medium)
                            .text_color(tokens.fg_faint)
                            .child(count)
                    })),
            )
            .children(buttons)
            .when(ringed, |this| this.child(frame(tokens.accent_line)))
            .into_any_element()
    }

    // ---- lines ----

    fn shown(&self, row: &Row, cx: &App) -> Option<Shown> {
        let tokens = tokens(cx);
        let fold = |open: bool| if open { IconName::Down } else { IconName::Right };
        Some(match row {
            Row::Remote { name, index, count, open } => {
                let url = index.and_then(|index| Some(owned(&self.data.remotes.as_ref()?.get(index)?.url)));
                let tooltip = url.unwrap_or_else(|| name.clone());
                let mut shown = Shown::new(format!("remote:{name}"), fold(*open), name.clone(), tooltip)
                    .note(count.to_string(), tokens.fg_faint);
                shown.buttons.push(Button {
                    icon: IconName::Fetch,
                    label: texts(cx).with("sidebar.fetchRemote", &[("name", name)]).into(),
                    action: Action::Fetch(name.to_string()),
                });
                shown
            }
            Row::Folder { remote, path, count, open, .. } => {
                let of = remote.as_ref().map(|name| name.as_str()).unwrap_or_default();
                let id = format!("folder:{of}:{path}");
                let shown = Shown::new(id, fold(*open), owned(leaf(path)), path.clone());
                if *open {
                    shown
                } else {
                    shown.note(count.to_string(), tokens.fg_faint)
                }
            }
            Row::Item { section, index, .. } => self.item(*section, *index, cx)?,
            _ => return None,
        })
    }

    fn item(&self, section: Section, index: usize, cx: &App) -> Option<Shown> {
        let data = &self.data;
        Some(match section {
            Section::Branches => {
                let of = data.branches.as_ref()?.get(index)?;
                branch(of, self.hidden_names.contains(&of.name), cx)
            }
            Section::Remotes => {
                let branch = data.remote_branches.as_ref()?.get(index)?;
                let full = format!("{}/{}", branch.remote, branch.name);
                let tooltip = format!("{full}\n{}", branch.subject);
                let label = owned(leaf(&branch.name));
                let mut shown = Shown::new(format!("remote-branch:{full}"), IconName::Branch, label, tooltip);
                shown.grip = Some((Grip::RemoteBranch(full), branch.oid.clone()));
                shown
            }
            Section::Stashes => {
                let stash = data.stashes.as_ref()?.get(index)?;
                let label = owned(stash_label(&stash.subject));
                let tooltip = format!("{} — {}", stash.index, stash.subject);
                let mut shown = Shown::new(format!("stash:{}", stash.oid), IconName::Stash, label, tooltip);
                shown.buttons.push(Button {
                    icon: IconName::Unstash,
                    label: cx.t("menu.stashPop"),
                    action: Action::StashPop(stash.oid.clone()),
                });
                shown
            }
            Section::Tags => {
                let tag = data.tags.as_ref()?.get(index)?;
                let tooltip = format!("{}\n{}\n{}", tag.name, tag.subject, tag.date);
                Shown::new(format!("tag:{}", tag.name), IconName::Tag, owned(&tag.name), tooltip)
            }
            Section::Worktrees => worktree(data.worktrees.as_ref()?.get(index)?, &self.path, cx),
            Section::Submodules => submodule(data.submodules.as_ref()?.get(index)?, cx),
            _ => return None,
        })
    }

    fn row(
        &self,
        place: Place,
        row: &Row,
        key: Key,
        shown: Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = tokens(cx);
        let depth = match row {
            Row::Folder { depth, .. } | Row::Item { depth, .. } => *depth,
            _ => 0,
        };
        let has_menu = Self::has_menu(row);
        let is_cursor = self.cursor.0 == place.line;
        let has_focus = is_cursor && self.focus.is_focused(window);
        let ringed = is_cursor && is_ringed(&self.focus, window, cx);
        // Or one of its buttons has it.
        let focused = is_cursor && self.focus.contains_focused(window, cx);
        let is_menu_open = self.menu.as_deref() == Some(&key);
        let key = Rc::new(key);
        let paler = |element: gpui::Div| if shown.is_dim { element.opacity(0.45) } else { element };
        let badges: Vec<_> = shown
            .badges
            .iter()
            .enumerate()
            .map(|(at, badge)| {
                div()
                    .id(("badge", at))
                    .flex_shrink_0()
                    .max_w(gpui::relative(0.45))
                    .truncate()
                    .text_size(tokens.text_sm)
                    .font_weight(tokens.medium)
                    .text_color(badge.colour)
                    .when_some(badge.tooltip.clone(), |this, text| this.tooltip(tooltip(text)))
                    .child(badge.text.clone())
            })
            .collect();
        let said: Vec<&str> = shown.badges.iter().map(|badge| badge.said.as_str()).collect();
        let said = said.join(", ");
        // Only for the line somebody is at: nobody sees the others.
        let is_at = place.hovered || focused || is_menu_open;
        let buttons = (is_at && (has_menu || !shown.buttons.is_empty())).then(|| {
            let is_shown = focused || is_menu_open;
            // Two lines can have buttons at once, and nothing may be the same
            // for both: neither the focus nor where the menu opens.
            window.with_id(shown.id.clone(), |window| {
                self.row_buttons(&key, &shown, has_menu, focused, is_shown, window, cx).into_any_element()
            })
        });
        let mut element = div()
            .id(shown.id)
            .test_support()
            .role(Role::TreeItem)
            .aria_label(shown.label.clone())
            .when(!said.is_empty(), |this| this.aria_description(said))
            .aria_level(row.level() + 1)
            .when_some(row.open(), |this, open| this.aria_expanded(open))
            .when(shown.is_current, |this| this.aria_selected(true))
            .when(has_focus, |this| this.aria_active_descendant())
            .group("row")
            .relative()
            .size_full()
            .flex()
            .items_center()
            .gap(px(7.))
            .pl(px(22. + depth as f32 * 14.))
            .pr(px(8.))
            .cursor_pointer()
            .tooltip(tooltip(shown.tooltip))
            .map(|this| {
                if shown.is_current {
                    let this = this.bg(tokens.wash_current).font_weight(tokens.semibold);
                    // It looks the same with the mouse in it. But without this
                    // it is not drawn again then, and has no buttons.
                    this.hover(|style| style)
                } else {
                    let this = if is_menu_open || has_focus { this.bg(tokens.wash_row) } else { this };
                    this.hover(|style| style.bg(tokens.wash_row))
                }
            })
            .on_any_mouse_down({
                let key = key.clone();
                cx.listener(move |this, _, _, cx| this.press(&key, cx))
            })
            .on_click({
                let key = key.clone();
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.on_click(&key, event.click_count(), window, cx);
                })
            })
            .child(paler(div().flex_none()).child(
                Icon::new(shown.icon).size(px(13.)).colour(if shown.is_current {
                    tokens.green
                } else {
                    tokens.fg_dim
                }),
            ))
            .child(paler(div().flex_1().min_w_0()).truncate().child(shown.label))
            .children(badges)
            .children(buttons)
            .when(ringed, |this| this.child(frame(tokens.accent_line)));
        if has_menu {
            element = element.on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.is_right_click() {
                    this.open_menu(&key, MenuAt::Mouse(event.position()), window, cx);
                }
            }));
        }
        if let Some((grip, oid)) = shown.grip {
            let dragged = DraggedRef::new(&self.repo, grip.clone());
            let over = (self.repo.clone(), grip, oid);
            let on = over.clone();
            element = element
                .on_drag(dragged, DraggedRef::ghost)
                .child(steady())
                .drag_over::<DraggedRef>(move |style, dragged, _, cx| {
                    let (repo, grip, oid) = &over;
                    if dragged.fits(repo, grip, oid, cx) {
                        style.bg(tokens.line_drop.opacity(0.25))
                    } else {
                        style
                    }
                })
                .on_drop::<DraggedRef>(move |dragged, window, cx| {
                    let (repo, grip, oid) = &on;
                    dragged.drop_on(repo, grip, oid, window, cx);
                });
        }
        element.into_any_element()
    }

    /// Laid over the end of the line, so that nothing moves when they show.
    #[allow(clippy::too_many_arguments)]
    fn row_buttons(
        &self,
        key: &Rc<Key>,
        shown: &Shown,
        has_menu: bool,
        tabbed: bool,
        is_shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let back = tokens(cx).bg_alt;
        let count = shown.buttons.len() + usize::from(has_menu);
        let mut buttons = Vec::with_capacity(count);
        for (at, button) in shown.buttons.iter().enumerate() {
            let mut press = Press::new(("button", at), button.label.clone());
            press.tooltip = Some(button.label.clone());
            press.mouse_only = !tabbed;
            let (repo, action, this, key) =
                (self.repo.clone(), button.action.clone(), cx.weak_entity(), key.clone());
            press.on_click = Some(Box::new(move |event, window, cx| {
                cx.stop_propagation();
                let _ = this.update(cx, |this, cx| {
                    this.press(&key, cx);
                    // The button can be gone afterwards, with the focus.
                    if !matches!(event, ClickEvent::Keyboard(_)) {
                        this.focus.focus(window, cx);
                    }
                });
                actions::perform(&repo, action.clone(), window, cx);
            }));
            buttons.push(small_button(press, button.icon, 24., window, cx).into_any_element());
        }
        if has_menu {
            let label = cx.t("common.actions");
            let mut press = Press::new("more", label.clone());
            press.tooltip = Some(label);
            press.mouse_only = !tabbed;
            let anchor = window.use_keyed_state("more-anchor", cx, |_, _| Anchor::default()).read(cx).clone();
            let (below, key) = (anchor.clone(), key.clone());
            press.on_click = Some(Box::new(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_menu(&key, MenuAt::Button(below.bounds()), window, cx);
            })));
            let button = small_button(press, IconName::More, 24., window, cx);
            buttons.push(anchor.around(button).into_any_element());
        }
        let width = 10. + 24. * count as f32;
        let fade = linear_gradient(
            90.,
            linear_color_stop(back.opacity(0.), 0.),
            linear_color_stop(back, 10. / width),
        );
        div()
            .absolute()
            .right(px(4.))
            .top(px(1.))
            .bottom(px(1.))
            .w(px(width))
            .pl(px(10.))
            .flex()
            .items_center()
            .bg(fade)
            // A menu or something dragged can be between it and the mouse.
            .when(!is_shown, |this| this.invisible().group_hover("row", |style| style.visible()))
            .children(buttons)
    }

    // ---- the rest ----

    fn empty(&self, section: Section, cx: &App) -> AnyElement {
        let text = match section {
            Section::Branches => cx.t("empty.branches"),
            Section::Remotes => cx.t("empty.remotesHint"),
            Section::Stashes => cx.t("empty.stashHint"),
            Section::Tags => cx.t("empty.tagsHint"),
            Section::Worktrees => cx.t("empty.worktreesHint"),
            Section::Submodules => cx.t("tabs.submodules.none"),
            _ => {
                let (icon, _) = self.title(section, cx);
                let has_no_host = self.servers.as_ref().is_some_and(|servers| servers.host.is_none());
                let state = if section == Section::Pulls && has_no_host {
                    EmptyState::new(icon, cx.t("tabs.pulls.emptyNoOrigin")).hint(cx.t("tabs.pulls.noOrigin"))
                } else {
                    EmptyState::new(icon, NOT_YET)
                };
                return wide(state.compact());
            }
        };
        let tokens = tokens(cx);
        div()
            .w_full()
            .pt(px(2.))
            .pr(px(12.))
            .pb(px(6.))
            .pl(px(28.))
            .text_size(tokens.text_md)
            .line_height(gpui::relative(1.4))
            .text_color(tokens.fg_faint)
            .child(text)
            .into_any_element()
    }
}

/// Takes the whole width: a line says itself how wide it is.
fn wide(child: impl IntoElement) -> AnyElement {
    div().w_full().child(child).into_any_element()
}

/// Around the line the keyboard is in.
fn frame(colour: Hsla) -> impl IntoElement {
    div().absolute().inset_0().border_1().border_color(colour)
}

/// Leads to the settings, which are not there yet.
fn connect(window: &mut Window, cx: &mut App) -> impl IntoElement {
    let tokens = tokens(cx);
    let label = cx.t("sidebar.connectTracker");
    let mut press = Press::new("connect-tracker", label.clone());
    press.disabled = true;
    let button = press
        .element(1., tokens.radius_sm, window, cx)
        .gap(px(7.))
        .px(px(11.))
        .py(px(5.))
        .text_size(tokens.text_md)
        .text_color(tokens.fg_dim)
        .child(Icon::new(IconName::Plug).size(px(13.)))
        .child(label)
        .a11y_disabled(true);
    // Not margins: they are no part of how high the line is.
    div().flex().px(px(6.)).py(px(8.)).child(button)
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;

    fn badges(shown: &Shown) -> Vec<(&str, &str, Hsla)> {
        shown.badges.iter().map(|badge| (badge.text.as_ref(), badge.said.as_ref(), badge.colour)).collect()
    }

    #[gpui_kit::test]
    fn a_branch_says_how_far_it_is_from_its_upstream(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::texts::init(Some("en"), cx);
            let (accent, orange, faint) = (tokens(cx).accent, tokens(cx).orange, tokens(cx).fg_faint);
            let mut side = BranchInfo {
                name: "feat/side".into(),
                oid: "1".repeat(40),
                upstream: Some("origin/feat/side".into()),
                ahead: 2,
                behind: 3,
                is_current: false,
                subject: "Something".into(),
            };
            let shown = branch(&side, false, cx);
            assert_eq!(badges(&shown), [("↑2", "2 ahead", accent), ("↓3", "3 behind", orange)]);
            assert_eq!(shown.tooltip, "feat/side ⇄ origin/feat/side\nSomething");
            side.behind = 0;
            assert_eq!(badges(&branch(&side, false, cx)), [("↑2", "2 ahead", accent)]);
            (side.ahead, side.upstream) = (0, None);
            assert_eq!(badges(&branch(&side, false, cx)), [("local", "local", faint)]);

            let (seen, hidden) = (branch(&side, false, cx), branch(&side, true, cx));
            assert!(!seen.is_dim && hidden.is_dim);
            let eye = |shown: &Shown| shown.buttons.first().map(|button| button.label.clone());
            assert_eq!(eye(&seen).as_deref(), Some("Hide in graph"));
            assert_eq!(eye(&hidden).as_deref(), Some("Show in graph"));
            side.is_current = true;
            assert_eq!(eye(&branch(&side, false, cx)), None);
        });
    }

    #[gpui_kit::test]
    fn a_worktree_says_which_one_it_is(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::texts::init(Some("en"), cx);
            let mut tree = WorktreeInfo {
                path: "C:/src/Shop-Other".into(),
                head_oid: "1".repeat(40),
                branch: Some("side".into()),
                prunable: None,
                is_main: false,
            };
            let look = |tree: &WorktreeInfo| {
                let shown = worktree(tree, "c:\\src\\shop-other\\", cx);
                (shown.label.to_string(), shown.badges[0].text.to_string(), shown.is_current, shown.is_dim)
            };
            assert_eq!(look(&tree), ("side".into(), "Shop-Other".into(), true, false));
            (tree.path, tree.is_main) = ("C:/src/shop".into(), true);
            assert_eq!(look(&tree), ("side".into(), "main".into(), false, false));
            (tree.branch, tree.is_main, tree.prunable) = (None, false, Some("gone".into()));
            assert_eq!(look(&tree), ("detached".into(), "stale".into(), false, true));
        });
    }

    #[gpui_kit::test]
    fn a_submodule_says_what_is_the_matter_with_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::texts::init(Some("en"), cx);
            let (faint, amber, red) = (tokens(cx).fg_faint, tokens(cx).amber, tokens(cx).red);
            for (state, badge) in [
                (SubmoduleState::InSync, None),
                (SubmoduleState::Uninitialized, Some(("uninitialized", faint))),
                (SubmoduleState::Modified, Some(("modified", amber))),
                (SubmoduleState::Conflicted, Some(("conflict", red))),
            ] {
                let info = SubmoduleInfo {
                    path: "libs/a".into(),
                    oid: "1".into(),
                    state,
                    describe: Some("v1".into()),
                };
                let shown = submodule(&info, cx);
                assert_eq!(shown.tooltip, "libs/a\nv1");
                let seen: Vec<_> =
                    badges(&shown).into_iter().map(|(text, _, colour)| (text, colour)).collect();
                assert_eq!(seen, badge.into_iter().collect::<Vec<_>>(), "{state:?}");
            }
        });
    }

    #[test]
    fn a_stash_goes_by_what_was_typed_for_it() {
        assert_eq!(stash_label("WIP on main: 1a2b3c4 Subject"), "1a2b3c4 Subject");
        assert_eq!(stash_label("On feat/x: my work: part 2"), "my work: part 2");
        assert_eq!(stash_label("On Monday"), "On Monday");
        assert_eq!(stash_label("Something: else"), "Something: else");
        assert_eq!(stash_label("On : x"), "On : x");
    }
}
