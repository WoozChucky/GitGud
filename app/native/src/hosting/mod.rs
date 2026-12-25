//! What comes from the servers a repository belongs to: pull requests, issues
//! and tickets. What the lists decide is in `gud_ui_core::hosting`.

pub mod create_pull;
mod issue_dialog;
pub mod issues;
pub mod pull_detail;
pub mod pulls;
mod ticket;
pub mod trackers;

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use gpui::{div, prelude::*, px, AnyElement, App, Context, ElementId, Entity, Role, SharedString, Window};
use gpui_base::TestSupportExt as _;
use gud_app::hosting::{Host, IntegrationsStatus};
use gud_app::Core;
use gud_ui_core::history::SettingsTab;
use gud_ui_core::hosting::{provider, Asked, Listing, Problem, Provider, Why};

use crate::app::RepoState;
use crate::bridge::Epoch;
use crate::settings;
use crate::texts::{error_text, texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{EmptyState, IconName};

/// What a section of the sidebar shows that comes from a server. It is as wide
/// as the sidebar and as high as it wants to be.
pub trait Panel: Render + Sized {
    /// For the heading. None while it is not known.
    fn count(&self, cx: &App) -> Option<usize>;

    /// The moment to ask the server, or not: the arguments are those of
    /// [`Listing::ask`]. It comes when the section is opened or its repository
    /// comes to the front, when the accounts change, and every few minutes.
    /// While nobody can see the section only the change of the accounts is told.
    fn ask(&mut self, why: Why, is_visible: bool, cx: &mut Context<Self>);
}

type Answer<T> = Pin<Box<dyn Future<Output = Result<Vec<T>, String>> + Send>>;
type Fetch<T> = Rc<dyn Fn(Core, Host) -> Answer<T>>;

/// A list of the host of a repository: when it is asked for, and what of it is
/// known. Whoever shows it observes it.
pub struct HostList<T> {
    repo: Entity<RepoState>,
    fetch: Fetch<T>,
    list: Listing<T>,
    host: Option<Host>,
    questions: Epoch,
}

fn boxed<T, F>(fetch: impl Fn(Core, Host) -> F + 'static) -> Fetch<T>
where
    F: Future<Output = Result<Vec<T>, String>> + Send + 'static,
{
    Rc::new(move |core, host| Box::pin(fetch(core, host)))
}

impl<T: Send + 'static> HostList<T> {
    /// `fetch` asks the core for what that host has.
    pub fn new<F>(repo: &Entity<RepoState>, fetch: impl Fn(Core, Host) -> F + 'static) -> Self
    where
        F: Future<Output = Result<Vec<T>, String>> + Send + 'static,
    {
        let questions = Epoch::default();
        Self { repo: repo.clone(), fetch: boxed(fetch), list: Listing::default(), host: None, questions }
    }

    pub fn list(&self) -> &Listing<T> {
        &self.list
    }

    /// Changes what is there without asking the host, for what was just done
    /// there. When it was being asked already it is asked again: that answer may
    /// be from before.
    pub fn update(&mut self, change: impl FnOnce(&mut Vec<T>), cx: &mut Context<Self>) {
        if self.list.update(change) {
            self.ask(Why::Poll, true, cx);
        }
        cx.notify();
    }

    /// None until GitGud knows that it has an account there.
    pub fn provider(&self) -> Option<&'static Provider> {
        self.host().and_then(|host| provider(host.provider()))
    }

    /// Where the list is from, with the account that sees it. Take it when the
    /// user opens or presses something, and give it to the commands: what is
    /// written goes there, or nowhere when the core has another account by then.
    pub fn host(&self) -> Option<&Host> {
        self.host.as_ref()
    }

    /// Something else is listed from now on, such as those that are closed. The
    /// answers for what was before do not count.
    pub fn ask_for<F>(&mut self, fetch: impl Fn(Core, Host) -> F + 'static, cx: &mut Context<Self>)
    where
        F: Future<Output = Result<Vec<T>, String>> + Send + 'static,
    {
        self.fetch = boxed(fetch);
        self.ask(Why::Changed, true, cx);
    }

    /// See [`Panel::ask`].
    pub fn ask(&mut self, why: Why, is_visible: bool, cx: &mut Context<Self>) {
        let before = self.list.revision();
        let asked = self.list.ask(why, is_visible);
        if why == Why::Changed {
            // It can be another account. Whoever still looks for the one before
            // must not find it.
            self.host = None;
            self.questions.end();
        }
        if self.list.revision() != before {
            cx.notify();
        }
        let Some(asked) = asked else { return };
        let repo = self.repo.read(cx);
        let ticket = self.questions.next().and_also(repo.ticket());
        let (bridge, path, profile) = (repo.bridge().clone(), repo.path().to_owned(), repo.profile().clone());
        let fetch = self.fetch.clone();
        let status = move |core: Core| async move { core.integrations_status(profile, path).await };
        // First whether there is a host and an account: an error of the host
        // does not say so.
        let known =
            move |this: &mut Self, status: Result<IntegrationsStatus, String>, cx: &mut Context<Self>| {
                let found = status.map_err(Problem::Failed).and_then(|status| {
                    let of = status.provider.filter(|id| provider(id).is_some()).ok_or(Problem::NoOrigin)?;
                    let repo = status.repo.map(|repo| (repo.owner, repo.name));
                    status.host.ok_or(Problem::Disconnected { host: of, repo })
                });
                let host = match found {
                    Ok(host) => host,
                    Err(problem) => return this.answer(asked, None, Err(problem), cx),
                };
                if this.host.is_none() {
                    this.host = Some(host.clone());
                    cx.notify();
                }
                let ticket = this.questions.ticket().and_also(this.repo.read(cx).ticket());
                let bridge = this.repo.read(cx).bridge().clone();
                let from = host.clone();
                let done = |this: &mut Self, items: Result<Vec<T>, String>, cx: &mut Context<Self>| {
                    this.answer(asked, Some(from), items.map_err(Problem::Failed), cx);
                };
                bridge.call(ticket, move |core| fetch(core, host), done, cx);
            };
        bridge.call(ticket, status, known, cx);
    }

    /// The host changes together with the list: what is on the screen stays
    /// with the account it was loaded with.
    fn answer(
        &mut self,
        asked: Asked,
        host: Option<Host>,
        answer: Result<Vec<T>, Problem>,
        cx: &mut Context<Self>,
    ) {
        if self.list.answer(asked, answer) {
            self.host = host;
            cx.notify();
        }
    }
}

/// Says why there is no list, and what to do about it. `icon` is that of the
/// section.
pub fn notice(
    problem: &Problem,
    icon: IconName,
    retry: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let state = match problem {
        Problem::NoOrigin => EmptyState::new(IconName::Remote, cx.t("tabs.pulls.emptyNoOrigin"))
            .hint(cx.t("tabs.pulls.noOrigin"))
            .compact(),
        Problem::Failed(error) => EmptyState::new(icon, cx.t("common.loadError"))
            .hint(crate::ui::visible(&error_text(error, cx)))
            .action("retry", cx.t("common.retry"), move |_, window, cx| retry(window, cx)),
        Problem::Disconnected { host, repo } => {
            let Some(host) = provider(host) else { return gpui::Empty.into_any_element() };
            let (owner, name) = repo.clone().unwrap_or_default();
            let (owner, name) = (crate::ui::one_line(&owner), crate::ui::one_line(&name));
            let hint = texts(cx).with(host.need_token, &[("owner", &owner), ("name", &name)]);
            let state = EmptyState::new(icon, cx.t(host.connect_title)).hint(hint);
            if settings::IS_THERE {
                state
                    .action("connect", cx.t(host.connect), |_, _, cx| {
                        settings::open(SettingsTab::Integrations, cx);
                    })
                    .tooltip(cx.t("tabs.pulls.connectTitle"))
            } else {
                state
            }
        }
    };
    div().w_full().child(state).into_any_element()
}

/// A line of such a list, which can be pressed. The ring and the card beside it
/// are up to whoever shows it.
pub(crate) fn list_row(
    id: impl Into<ElementId>,
    label: String,
    cx: &App,
) -> gpui_base::ObservedElement<gpui::Stateful<gpui::Div>> {
    let tokens = tokens(cx);
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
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
}

/// In place of a list that is on its way.
pub fn loading(cx: &App) -> AnyElement {
    let text = div().px(px(14.)).py(px(8.)).text_color(tokens(cx).fg_dim);
    text.child(cx.t("common.loading")).into_any_element()
}

/// Until what belongs here is written.
pub(crate) fn not_yet(icon: IconName) -> AnyElement {
    let text = SharedString::from("Not in the native interface yet");
    div().w_full().child(EmptyState::new(icon, text).compact()).into_any_element()
}
