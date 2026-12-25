//! Where the repository stands, and what is done to it most.

use gpui::{container_query, div, prelude::*, px, Context, Entity, SharedString, Subscription, Window};
use gud_app::external::ExternalTarget;
use gud_ui_core::menus::Action;
use gud_ui_core::repo::{Operation, Scope};

use crate::app::{actions, settings, AppModel, RepoState};
use crate::overlay::{self, MenuItem};
use crate::reflog;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{Anchor, Icon, IconName, Press, Tool};

pub struct Toolbar {
    repo: Entity<RepoState>,
    more: Anchor,
    is_more_open: bool,
    _changes: [Subscription; 2],
}

impl Toolbar {
    pub fn new(repo: &Entity<RepoState>, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let changes = [cx.observe(repo, |_, _, cx| cx.notify()), cx.observe(&model, |_, _, cx| cx.notify())];
        Self { repo: repo.clone(), more: Anchor::default(), is_more_open: false, _changes: changes }
    }

    fn open_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_more_open {
            return overlay::close_menu_later(window, cx);
        }
        let path = self.repo.read(cx).path().to_owned();
        let external = |label: SharedString, what: ExternalTarget, editor: Option<String>| {
            let path = path.clone();
            MenuItem::new(label, move |_, cx| actions::open_externally(&path, what, editor.clone(), cx))
        };
        let mut items = vec![external(cx.t("repoHeader.openEditor"), ExternalTarget::Editor, None)];
        for editor in settings(cx).editor_profiles.iter().filter(|editor| !editor.name.trim().is_empty()) {
            let label = texts(cx).with("repoHeader.openInNamedEditor", &[("name", &editor.name)]);
            items.push(external(label.into(), ExternalTarget::Editor, Some(editor.name.clone())));
        }
        items.push(external(cx.t("repoHeader.openTerminal"), ExternalTarget::Terminal, None));
        items.push(external(cx.t("repoHeader.openExplorer"), ExternalTarget::Explorer, None));
        let copied = path.clone();
        items.push(MenuItem::new(cx.t("menu.copyPath"), move |_, cx| actions::copy(copied.clone(), cx)));
        let repo = self.repo.clone();
        let lost = MenuItem::new(cx.t("repoHeader.reflogMenu"), move |window, cx| {
            reflog::open(&repo, window, cx);
        });
        items.push(lost.disabled(!reflog::IS_THERE).separated());
        let repo = self.repo.clone();
        let patch = move |window: &mut Window, cx: &mut gpui::App| actions::apply_patch(&repo, window, cx);
        items.push(MenuItem::new(cx.t("menu.applyPatch"), patch));
        items.push(MenuItem::new(cx.t("repoHeader.refresh"), move |_, cx| {
            AppModel::get(cx).update(cx, |model, cx| model.refresh(&path, Scope::All, cx));
        }));
        self.is_more_open = true;
        cx.notify();
        let this = cx.weak_entity();
        let closed = move |_: &mut Window, cx: &mut gpui::App| {
            let _ = this.update(cx, |this, cx| {
                this.is_more_open = false;
                cx.notify();
            });
        };
        let below = self.more.bounds();
        window.defer(cx, move |window, cx| actions::open_menu_below(below, items, closed, window, cx));
    }

    /// Back to the repository that this one is a submodule of.
    fn parent(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let path = self.repo.read(cx).path().to_owned();
        let model = AppModel::get(cx);
        let parent = model.read(cx).tabs().get(&path)?.parent.clone()?;
        model.read(cx).repo(&parent)?;
        let name = model.read(cx).label(&parent);
        let tokens = tokens(cx);
        let mut press = Press::new("parent-repo", name.clone());
        press.tooltip = Some(texts(cx).with("repoTabs.backTo", &[("name", &name)]).into());
        press.on_click = Some(Box::new(move |_, _, cx| model.update(cx, |model, cx| model.close(&path, cx))));
        let element = press.element(1., tokens.radius_sm);
        Some(
            element
                .flex_shrink_1()
                .min_w(px(34.))
                .gap(px(5.))
                .mr(px(8.))
                .px(px(8.))
                .py(px(4.))
                .border_1()
                .border_color(gpui::transparent_black())
                .rounded(tokens.radius_sm)
                .text_size(tokens.text_md)
                .text_color(tokens.fg_dim)
                .hover(|style| style.bg(tokens.wash_white).text_color(tokens.fg))
                .child(Icon::new(IconName::Back).size(px(13.)))
                .child(div().min_w_0().truncate().child(name)),
        )
    }

    fn branch(&self, with_upstream: bool, cx: &Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let texts = texts(cx);
        let status = self.repo.read(cx).data().status.clone();
        let upstream = status.as_ref().and_then(|status| status.upstream.clone());
        let about = match (&status, &upstream) {
            (Some(status), Some(upstream)) => texts.with(
                "repoHeader.aheadBehind",
                &[("ahead", &status.ahead), ("behind", &status.behind), ("upstream", upstream)],
            ),
            _ => texts.get("branches.noUpstream").to_owned(),
        };
        let name = match &status {
            Some(status) => status.branch.clone().map_or_else(|| cx.t("repoHeader.detached"), Into::into),
            // It could not be read. What happened stands below.
            None if self.repo.read(cx).error().is_some() => {
                AppModel::get(cx).read(cx).label(self.repo.read(cx).path()).into()
            }
            None => cx.t("common.loading"),
        };
        let hint = status.is_some().then(|| match upstream {
            Some(upstream) => upstream.into(),
            None => cx.t("branches.noUpstream"),
        });
        div()
            .id("branch-state")
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(7.))
            .tooltip(crate::ui::tooltip(about))
            .child(Icon::new(IconName::Branch).size(px(14.)).colour(tokens.accent))
            .child(div().min_w_0().truncate().font_weight(tokens.semibold).child(name))
            .children(hint.filter(|_| with_upstream).map(|hint| {
                div().min_w_0().truncate().text_size(tokens.text_md).text_color(tokens.fg_dim).child(hint)
            }))
    }

    fn content(&mut self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let (icon_only, narrow) = (width <= 680., width <= 480.);
        let tokens = tokens(cx);
        let repo = self.repo.clone();
        let state = repo.read(cx);
        let running = |operation: Operation| state.operations().is_running(&operation);
        let status = state.data().status.as_deref();
        let has_no_remote = state.data().remotes.as_ref().is_some_and(|remotes| remotes.is_empty());
        let upstream = status.is_some_and(|status| status.upstream.is_some());
        let (ahead, behind) = status.map_or((0, 0), |status| (count(status.ahead), count(status.behind)));
        let is_on_branch = status.is_some_and(|status| status.branch.is_some());
        let is_changed = status.is_some_and(|status| !status.entries.is_empty());
        let last_stash = state.data().stashes.as_ref().and_then(|stashes| stashes.first().cloned());

        type Do = fn(&Entity<RepoState>, &mut Window, &mut gpui::App);
        let tool = |id: &'static str, icon: IconName, label: SharedString, title: SharedString, act: Do| {
            let repo = repo.clone();
            Tool::new(id, icon, label)
                .icon_only(icon_only)
                .narrow(narrow)
                .tooltip(title)
                .on_click(move |_, window, cx| act(&repo, window, cx))
        };
        let line = || div().flex_none().w(px(1.)).h(px(20.)).mx(px(5.)).bg(tokens.border);

        let fetch_title = if has_no_remote { cx.t("toasts.noRemote") } else { cx.t("repoHeader.fetchTitle") };
        let fetch = tool("fetch", IconName::Fetch, cx.t("repoHeader.fetch"), fetch_title, actions::fetch)
            .disabled(has_no_remote)
            .busy(running(Operation::Fetch));
        let title = cx.t("repoHeader.pullTitle");
        let pull = tool("pull", IconName::Pull, cx.t("repoHeader.pull"), title, actions::pull)
            .badge(behind)
            .disabled(!upstream)
            .busy(running(Operation::Pull));
        let title = if upstream { cx.t("repoHeader.pushTitle") } else { cx.t("repoHeader.publishTitle") };
        let push = tool("push", IconName::Push, cx.t("repoHeader.push"), title, actions::push)
            .badge(ahead)
            .disabled(has_no_remote || !is_on_branch)
            .busy(running(Operation::Push));
        let title = cx.t("modal.createBranch");
        let branch =
            tool("branch", IconName::Branch, cx.t("repoHeader.branch"), title, actions::create_branch);
        let title = cx.t("modal.stashHint");
        let stash = tool("stash", IconName::Stash, cx.t("tabs.changes.stash"), title, actions::stash)
            .disabled(!is_changed)
            .busy(running(Operation::Stash));
        let title = match &last_stash {
            Some(stash) => stash.subject.clone().into(),
            None => cx.t("empty.stashTitle"),
        };
        let unstash = tool("unstash", IconName::Unstash, cx.t("tabs.changes.stashPop"), title, pop_last)
            .disabled(last_stash.is_none())
            .busy(running(Operation::StashPop));

        let model = AppModel::get(cx);
        let is_terminal_open = model.read(cx).is_terminal_open();
        let terminal = Tool::new("terminal", IconName::Terminal, cx.t("repoHeader.terminal"))
            .icon_only(icon_only)
            .narrow(narrow)
            .tooltip(cx.t("repoHeader.terminalTitle"))
            .pressed(is_terminal_open)
            .on_click(move |_, _, cx| {
                model.update(cx, |model, cx| model.show_terminal(!is_terminal_open, cx));
            });
        let more = Tool::new("more", IconName::More, cx.t("common.actions"))
            .icon_only(true)
            .narrow(narrow)
            .tooltip(cx.t("common.actions"))
            .on_click(cx.listener(|this, _, window, cx| this.open_more(window, cx)));
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .pr(px(8.))
            .pl(px(12.))
            .children(self.parent(cx))
            .child(self.branch(!narrow, cx))
            .child(div().flex_1())
            .child(fetch)
            .child(pull)
            .child(push)
            .child(line())
            .child(branch)
            .child(stash)
            .child(unstash)
            .child(line())
            .child(terminal)
            .child(self.more.around(more))
    }
}

/// How many commits; Git has no negative ones.
fn count(commits: i32) -> u32 {
    commits.try_into().unwrap_or(0)
}

/// Applies the stash that was made last and deletes it.
fn pop_last(repo: &Entity<RepoState>, window: &mut Window, cx: &mut gpui::App) {
    let stashes = repo.read(cx).data().stashes.clone();
    if let Some(stash) = stashes.as_ref().and_then(|stashes| stashes.first()) {
        actions::perform(repo, Action::StashPop(stash.oid.clone()), window, cx);
    }
}

impl Render for Toolbar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        // How much fits depends on the width of the middle, not of the window.
        let content = container_query(move |size, _, cx| {
            this.update(cx, |this, cx| this.content(size.width.into(), cx).into_any_element())
        });
        div().size_full().overflow_hidden().border_b_1().border_color(tokens(cx).border).child(content)
    }
}
