//! A pull request for a branch that the remote has. What the form decides is in
//! `gud_ui_core::create_pull`.

use std::future::Future;

use gpui::{
    div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Role, SharedString,
    Subscription, Window,
};
use gpui_base::TestSupportExt as _;
use gud_app::hosting::Host;
use gud_app::pulls::{PullCommits, PullTarget, PullTargets};
use gud_app::remotes::BackgroundFetch;
use gud_app::{Core, CoreTask};
use gud_integrations::PullRequest;
use gud_ui_core::create_pull::{Commented, Fetched, Missing, NewPull, PullForm, PullText, Range, Target};
use gud_ui_core::drafts::Written;
use gud_ui_core::history::SettingsTab;
use gud_ui_core::hosting::{provider, Jump, Provider};
use gud_ui_core::links::pull_request_url;

use crate::app::actions::open_web;
use crate::app::{tell, ticket, AppModel, RepoState};
use crate::bridge::Ticket;
use crate::overlay::{actions, close_modal, error_box, open_modal, title, Modal, ModalId};
use crate::texts::{error_text, texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    one_line, tooltip, visible, Button, ButtonKind, Checkbox, FieldEvent, Icon, IconName, Select,
    SelectEvent, SelectOption, Spinner, TextArea, TextField, WriteButton, WritePress, Writing,
};
use crate::{memory, settings};

/// Asks for the details. Where the host is not known or not connected its
/// website does.
pub fn open(repo: &Entity<RepoState>, remote: &str, branch: &str, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| CreatePull::new(repo, remote, branch, window, cx));
    let first = view.read(cx).title.focus_handle(cx);
    let of = view.downgrade();
    let dialog = Modal::new(cx.t("createPull.title"), view.clone(), first).width(px(640.)).on_escape(
        move |window, cx| {
            // What is on its way cannot be called back, and its error is said here.
            let _ = of.update(cx, |this, cx| {
                if !this.is_busy {
                    this.close(window, cx)
                }
            });
        },
    );
    let id = open_modal(dialog, window, cx);
    view.update(cx, |view, cx| {
        view.id = id;
        view.load(window, cx);
        view.fetch(window, cx);
    });
}

/// Goes to the account that has seen the branches, whatever is active by now.
fn create(core: &Core, host: Host, into: &PullTarget, pull: NewPull) -> CoreTask<PullRequest> {
    let (repo, NewPull { head, base, text, draft, .. }) = (into.repo.clone(), pull);
    core.run(
        |core| async move { core.create_pull(host, repo, head, base, text.title, text.body, draft).await },
    )
}

enum Shown {
    Loading,
    Failed(SharedString),
    Form { host: Host, provider: Option<&'static Provider>, targets: Vec<PullTarget> },
}

struct CreatePull {
    repo: Entity<RepoState>,
    core: Core,
    path: String,
    remote: String,
    branch: String,
    shown: Shown,
    form: PullForm,
    /// For what the commits were asked.
    asked: Option<(Range, Fetched)>,
    head: Entity<Select>,
    into: Entity<Select>,
    base: Entity<Select>,
    title: Entity<TextField>,
    body: Entity<TextArea>,
    tick: FocusHandle,
    is_busy: bool,
    error: Option<SharedString>,
    /// Of the profile it was opened in.
    profile: Ticket,
    id: ModalId,
    _events: Vec<Subscription>,
}

impl CreatePull {
    fn new(
        repo: &Entity<RepoState>,
        remote: &str,
        branch: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (core, path) = (repo.read(cx).bridge().core().clone(), repo.read(cx).path().to_owned());
        let saved = memory::get(&PullForm::key(&path, branch), cx);
        let form = PullForm::new(&path, remote, branch, saved.as_ref());
        let select = |label: &'static str, cx: &mut Context<Self>| {
            let (label, choose) = (cx.t(label), cx.t("createPull.choose"));
            cx.new(|cx| Select::new(label, Vec::new(), "", cx).in_dialog().fill().placeholder(choose))
        };
        let (head, into, base) = (
            select("createPull.fromBranch", cx),
            select("createPull.intoRepo", cx),
            select("createPull.intoBranch", cx),
        );
        let title = cx.new(|cx| {
            let field = TextField::new(cx.t("createPull.name"), window, cx).in_dialog();
            field.placeholder(cx.t("createPull.namePlaceholder"), window, cx)
        });
        let body = cx.new(|cx| {
            let field = TextArea::new(cx.t("createPull.description"), window, cx).in_dialog().rows(9);
            field.placeholder(cx.t("createPull.descriptionPlaceholder"), window, cx).spelled(cx)
        });
        let events = vec![
            cx.subscribe_in(&head, window, |this, select, _: &SelectEvent, window, cx| {
                let head = select.read(cx).value();
                this.route(|form| form.choose_head(&head), window, cx);
            }),
            cx.subscribe_in(&into, window, |this, select, _: &SelectEvent, window, cx| {
                let at = select.read(cx).value().parse().unwrap_or(0);
                this.route(|form| form.choose_target(at), window, cx);
            }),
            cx.subscribe_in(&base, window, |this, select, _: &SelectEvent, window, cx| {
                let base = select.read(cx).value();
                this.route(|form| form.choose_base(&base), window, cx);
            }),
            cx.subscribe_in(&title, window, |this, _, event, window, cx| this.typed(event, window, cx)),
            cx.subscribe_in(&body, window, |this, _, event, window, cx| this.typed(event, window, cx)),
        ];
        Self {
            repo: repo.clone(),
            core,
            path,
            remote: remote.to_owned(),
            branch: branch.to_owned(),
            shown: Shown::Loading,
            form,
            asked: None,
            head,
            into,
            base,
            title,
            body,
            tick: cx.focus_handle(),
            is_busy: false,
            error: None,
            profile: ticket(cx),
            id: ModalId::NONE,
            _events: events,
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form.stop_writing();
        let id = self.id;
        window.defer(cx, move |window, cx| close_modal(id, window, cx));
    }

    /// The answer counts while the profile is the same and `ticket` holds.
    fn ask<T: Send + 'static, Fut>(
        &self,
        ticket: Ticket,
        work: impl FnOnce(Core) -> Fut,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        Fut: Future<Output = Result<T, String>> + Send + 'static,
    {
        self.wait_for(self.core.run(work), ticket, done, window, cx);
    }

    fn wait_for<T: 'static>(
        &self,
        answer: impl Future<Output = Result<T, String>> + 'static,
        ticket: Ticket,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = self.profile.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            if ticket.holds() && profile.holds() {
                let _ = this.update_in(cx, |this, window, cx| done(this, answer, window, cx));
            }
        })
        .detach();
    }

    // ---- what is there ----

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = Shown::Loading;
        cx.notify();
        let (path, remote) = (self.path.clone(), self.remote.clone());
        let profile = self.repo.read(cx).profile().clone();
        let work = |core: Core| async move { core.pull_targets(profile, path, remote).await };
        self.ask(Ticket::always(), work, Self::loaded, window, cx);
    }

    fn loaded(
        &mut self,
        targets: Result<Option<PullTargets>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let PullTargets { host, provider: name, targets } = match targets {
            Ok(Some(targets)) => targets,
            Ok(None) => {
                let facts = self.repo.read(cx).facts();
                let remote = facts.remotes.iter().find(|one| one.name == self.remote);
                let url = remote.and_then(|remote| pull_request_url(remote, None, &self.branch));
                self.close(window, cx);
                return open_web(url, cx);
            }
            Err(error) => {
                self.shown = Shown::Failed(visible(&error_text(&error, cx)).into());
                return cx.notify();
            }
        };
        let known = targets.iter().map(|target| Target {
            name: target.repo.full_name(),
            branches: target.branches.clone(),
            default_branch: target.default_branch.clone(),
            remote: target.remote.clone(),
        });
        self.form.set_targets(known.collect());
        self.shown = Shown::Form { host, provider: provider(name), targets };
        self.route(|_| (), window, cx);
        self.title.focus_handle(cx).focus(window, cx);
    }

    fn fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fetched = AppModel::get(cx).read(cx).fetch_in_background(self.path.clone());
        let done = |this: &mut Self,
                    done: Result<BackgroundFetch, String>,
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            let fetched = if done.is_ok_and(|done| done.ran) { Fetched::Done } else { Fetched::Failed };
            this.route(|form| form.set_fetched(fetched), window, cx);
        };
        self.wait_for(fetched, Ticket::always(), done, window, cx);
    }

    /// Changes from where or into what, and looks for its commits.
    fn route(&mut self, change: impl FnOnce(&mut PullForm), window: &mut Window, cx: &mut Context<Self>) {
        change(&mut self.form);
        let options = |names: &mut dyn Iterator<Item = &str>| -> Vec<_> {
            names.map(|name| SelectOption::new(name.to_owned(), one_line(name))).collect()
        };
        let heads = options(&mut self.form.heads().into_iter());
        let bases = options(&mut self.form.bases());
        let targets = self.form.targets().iter().enumerate();
        let targets = targets.map(|(at, target)| SelectOption::new(at.to_string(), one_line(&target.name)));
        let (targets, target) = (targets.collect(), self.form.target_at().to_string());
        self.head.update(cx, |select, cx| select.set_options(heads, self.form.head(), cx));
        self.into.update(cx, |select, cx| select.set_options(targets, &target, cx));
        let base = self.form.base().unwrap_or_default();
        self.base.update(cx, |select, cx| select.set_options(bases, base, cx));
        self.follow(window, cx);
        self.look_for_commits(window, cx);
    }

    fn look_for_commits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.form.range().map(|range| (range, self.form.fetched()));
        if self.asked == wanted {
            return;
        }
        self.asked = wanted.clone();
        let Some((range, fetched)) = wanted else { return };
        let (path, of) = (self.path.clone(), range.clone());
        let work = |core: Core| async move { core.pull_commits(path, of.base, of.head).await };
        let done = move |this: &mut Self,
                         commits: Result<PullCommits, String>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            // The host is asked in the end, so this is no reason to stop anybody.
            let Ok(PullCommits { total, commits }) = commits else { return };
            let newest = commits.into_iter().next().map(|commit| (commit.subject, commit.body));
            this.form.set_commits((range, fetched), total, newest);
            this.follow(window, cx);
        };
        self.ask(Ticket::always(), work, done, window, cx);
    }

    /// Shows what the form has now.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let PullText { title, body } = self.form.text();
        let is_fixed = self.is_busy || self.form.is_writing();
        for select in [&self.head, &self.into, &self.base] {
            select.update(cx, |select, cx| select.set_disabled(is_fixed, cx));
        }
        self.title.update(cx, |field, cx| {
            if *field.text(cx) != *title {
                field.replace_text(title, window, cx);
            }
            field.state().update(cx, |state, cx| state.set_readonly(is_fixed, cx));
        });
        self.body.update(cx, |field, cx| {
            if *field.text(cx) != *body {
                field.replace_text(body, window, cx);
            }
            field.state().update(cx, |state, cx| state.set_readonly(is_fixed, cx));
        });
        cx.notify();
    }

    fn typed(&mut self, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Submit => self.submit(window, cx),
            FieldEvent::Change => {
                let (title, body) = (self.title.read(cx).text(cx), self.body.read(cx).text(cx));
                let save = self.form.edit(PullText { title: title.into(), body: body.into() });
                memory::set(save, cx);
                cx.notify();
            }
        }
    }

    // ---- writing with the AI ----

    fn on_write(&mut self, press: WritePress, window: &mut Window, cx: &mut Context<Self>) {
        match press {
            WritePress::SetUp => {
                self.close(window, cx);
                window.defer(cx, |_, cx| settings::open(SettingsTab::Ai, cx));
            }
            WritePress::Write => self.write(window, cx),
            WritePress::Stop => {
                self.form.stop_writing();
                self.follow(window, cx);
            }
            WritePress::Undo => {
                let save = self.form.undo_writing();
                memory::set(save, cx);
                self.follow(window, cx);
            }
        }
    }

    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(range), Some(base)) = (self.form.range(), self.form.base().map(str::to_owned)) else {
            return;
        };
        if self.is_busy || self.form.is_writing() || self.form.no_range().is_some() {
            return;
        }
        let (request, draft) = self.form.start_writing();
        self.error = None;
        self.follow(window, cx);
        let (path, head) = (self.path.clone(), self.form.head().to_owned());
        let profile = self.repo.read(cx).profile().clone();
        let work = |core: Core| async move {
            core.ai_generate_pull_request(profile, path, range.base, range.head, head, base, draft).await
        };
        let done = move |this: &mut Self,
                         answer: Result<String, String>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            match (this.form.finish_writing(request, answer.as_deref().ok()), answer) {
                (Written::Text(save), _) => memory::set(save, cx),
                (Written::Failed, Err(error)) => this.error = Some(visible(&error_text(&error, cx)).into()),
                _ => return,
            }
            this.follow(window, cx);
        };
        self.ask(Ticket::always(), work, done, window, cx);
    }

    // ---- sending ----

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let Shown::Form { host, targets, .. } = &self.shown else { return };
        let Some(pull) = self.form.new_pull() else { return };
        let Some(into) = targets.get(pull.target) else { return };
        let answer = create(&self.core, host.clone(), into, pull);
        // The panels list what is in the repository of `origin`.
        let listed = (into.remote.as_deref() == Some("origin")).then(|| host.with_repo(into.repo.clone()));
        self.is_busy = true;
        self.error = None;
        self.follow(window, cx);
        let (path, branch, profile) = (self.path.clone(), self.branch.clone(), self.profile.clone());
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = cx.update(|window, cx| {
                let pull = match answer {
                    Ok(pull) => pull,
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.is_busy = false;
                            this.error = Some(visible(&error_text(&error, cx)).into());
                            this.follow(window, cx);
                        });
                        return;
                    }
                };
                // It is there, whoever still wants to know.
                memory::set(PullForm::sent(&path, &branch), cx);
                let _ = this.update(cx, |this, cx| this.close(window, cx));
                tell(texts(cx).with("toasts.pullCreated", &[("n", &pull.number)]), cx);
                if !profile.holds() {
                    return;
                }
                if let Some(host) = listed {
                    let model = AppModel::get(cx);
                    model.update(cx, |model, cx| model.show_new_pull(Jump { path, host, pull }, cx));
                } else {
                    open_web(Some(pull.url), cx);
                }
            });
        })
        .detach();
    }

    // ---- drawing ----

    /// One side of the way: a repository, and a branch of it.
    fn side(
        &self,
        legend: &'static str,
        repo: Option<&Target>,
        choice: Option<&Entity<Select>>,
        branch: &Entity<Select>,
        cx: &App,
    ) -> impl IntoElement {
        let tokens = tokens(cx);
        let name = one_line(repo.map(|repo| repo.name.as_str()).unwrap_or_default());
        let repo = match choice {
            Some(choice) => choice.clone().into_any_element(),
            None => div()
                .id(name.clone())
                .test_support()
                .role(Role::Label)
                .aria_label(name.clone())
                .h(px(35.))
                .flex()
                .items_center()
                .min_w_0()
                .tooltip(tooltip(name.clone()))
                .child(div().min_w_0().truncate().child(name))
                .into_any_element(),
        };
        div()
            .id(SharedString::from(legend.to_owned()))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().text_size(tokens.text_md).text_color(tokens.fg_dim).child(cx.t(legend)))
            .child(repo)
            .child(branch.clone())
    }

    fn commits(&self, cx: &App) -> Option<impl IntoElement> {
        let tokens = tokens(cx);
        let (text, colour) = match self.form.commented()? {
            Commented::New { total, base } => {
                let values: [(&str, &dyn std::fmt::Display); 2] = [("n", &total), ("base", &one_line(&base))];
                (texts(cx).with("createPull.commits", &values), tokens.fg_dim)
            }
            Commented::Looking => (texts(cx).get("createPull.checking").into(), tokens.fg_dim),
            Commented::None { base } => (no_commits(&base, cx), tokens.amber),
        };
        let line = div().id("commits").test_support().role(Role::Label).aria_label(text.clone());
        Some(line.text_size(tokens.text_md).text_color(colour).child(text))
    }

    fn write_button(&self, cx: &mut Context<Self>) -> Option<WriteButton> {
        let model = AppModel::get(cx);
        let ai = model.read(cx).ai().map(str::to_owned);
        let writing = match &ai {
            None => Writing::SetUp,
            Some(_) if self.form.is_writing() => Writing::Running,
            Some(_) => Writing::Ready { can_undo: self.form.can_undo() && !self.is_busy },
        };
        let no_range = self.form.no_range();
        let hint = match (&no_range, &ai) {
            (Some(missing), _) => missing_text(missing, cx),
            (None, Some(ai)) => texts(cx).with("createPull.writeTitle", &[("provider", ai)]),
            (None, None) => String::new(),
        };
        let press = cx.listener(|this, press: &WritePress, window, cx| this.on_write(*press, window, cx));
        let press = move |on: WritePress, window: &mut Window, cx: &mut App| press(&on, window, cx);
        let button = WriteButton::new("ai", writing, hint, press, cx)
            .disabled(self.is_busy || no_range.is_some())
            .set_up(cx.t("createPull.setUpAi"), cx.t("createPull.setUpAiTitle"));
        (ai.is_some() || settings::IS_THERE).then_some(button)
    }

    fn fields(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let label = |id: &'static str, key: &'static str, focus: FocusHandle, cx: &App| {
            let label = div().id(id).text_color(tokens.fg_dim).text_size(tokens.text_md).child(cx.t(key));
            label.on_click(move |_, window, cx| focus.focus(window, cx))
        };
        let choice = (self.form.targets().len() > 1).then_some(&self.into);
        let way = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(self.side("createPull.from", self.form.source(), None, &self.head, cx))
            .child(Icon::new(IconName::Right).size(px(16.)).colour(tokens.fg_dim))
            .child(self.side("createPull.into", self.form.target(), choice, &self.base, cx));
        let above = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(label("title-label", "createPull.name", self.title.focus_handle(cx), cx).flex_1())
            .children(self.write_button(cx));
        let title = div().flex().flex_col().gap(px(4.)).child(above).child(self.title.clone());
        let body = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(label("body-label", "createPull.description", self.body.focus_handle(cx), cx))
            .child(self.body.clone());
        let tick = Checkbox::new("draft", cx.t("createPull.draft"), self.form.draft)
            .disabled(self.is_busy)
            .track_focus(&self.tick)
            .on_change(cx.listener(|this, draft: &bool, _, cx| {
                this.form.draft = *draft;
                cx.notify();
            }));
        let tick = div().id("draft-hint").tooltip(tooltip(cx.t("createPull.draftHint"))).child(tick);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(way)
            .children(self.commits(cx))
            .child(title)
            .child(body)
            .child(div().flex().child(tick))
            .children(self.error.clone().map(|error| error_box(error, cx)))
            .child(self.buttons(cx))
    }

    fn buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = self.form.missing();
        let hint = missing.as_ref().map_or_else(|| "Ctrl+Enter".into(), |missing| missing_text(missing, cx));
        let label = if self.form.draft { "createPull.createDraft" } else { "createPull.create" };
        let create = Button::new("create", cx.t(label))
            .kind(ButtonKind::Primary)
            .tooltip(hint)
            .disabled(self.is_busy || !self.form.can_send())
            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)));
        actions().child(self.cancel(cx)).child(if self.is_busy { create.busy() } else { create })
    }

    fn cancel(&self, cx: &mut Context<Self>) -> Button {
        Button::new("cancel", cx.t("common.cancel"))
            .kind(ButtonKind::Ghost)
            .disabled(self.is_busy)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
    }
}

fn no_commits(base: &str, cx: &App) -> String {
    texts(cx).with("createPull.noCommits", &[("base", &one_line(base))])
}

fn missing_text(missing: &Missing, cx: &App) -> String {
    match missing {
        Missing::Base => cx.t("createPull.needsBase").into(),
        Missing::Commits { base } => no_commits(base, cx),
        Missing::Title => cx.t("createPull.needsTitle").into(),
    }
}

impl Render for CreatePull {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let host = match &self.shown {
            Shown::Form { provider, .. } => provider.map(|provider| provider.name),
            _ => None,
        };
        let head =
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(Icon::new(IconName::Pulls).size(px(14.)).colour(tokens.accent))
                .child(title(cx.t("createPull.title"), cx))
                .children(host.map(|host| {
                    div().ml_auto().text_color(tokens.fg_dim).text_size(tokens.text_md).child(host)
                }));
        let content = match &self.shown {
            Shown::Loading => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(tokens.fg_dim)
                .child(Spinner::new("loading"))
                .child(cx.t("common.loading"))
                .into_any_element(),
            Shown::Failed(error) => {
                let retry = Button::new("retry", cx.t("common.retry"))
                    .kind(ButtonKind::Primary)
                    .on_click(cx.listener(|this, _, window, cx| this.load(window, cx)));
                let error = error_box(error.clone(), cx);
                let buttons = actions().child(self.cancel(cx)).child(retry);
                div().flex().flex_col().gap(px(12.)).child(error).child(buttons).into_any_element()
            }
            Shown::Form { .. } => self.fields(cx).into_any_element(),
        };
        // From the choices and the box too.
        let submit = cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "enter" && event.keystroke.modifiers.secondary(cx) {
                this.submit(window, cx);
            }
        });
        div().id("create-pull").on_key_down(submit).flex().flex_col().gap(px(10.)).child(head).child(content)
    }
}
