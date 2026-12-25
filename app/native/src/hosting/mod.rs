//! What comes from the servers a repository belongs to: pull requests, issues
//! and tickets. What the lists decide is in `gud_ui_core::hosting`.

pub mod create_pull;
pub mod issues;
pub mod pulls;
pub mod trackers;

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use gpui::{div, prelude::*, px, AnyElement, App, Context, Entity, SharedString, Window};
use gud_app::Core;
use gud_ui_core::history::SettingsTab;
use gud_ui_core::hosting::{provider, Listing, Problem, Provider, Why};

use crate::app::RepoState;
use crate::bridge::Epoch;
use crate::settings;
use crate::texts::{texts, Translate as _};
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
type Fetch<T> = Rc<dyn Fn(Core, String) -> Answer<T>>;

/// A list of the host of a repository: when it is asked for, and what of it is
/// known. Whoever shows it observes it.
pub struct HostList<T> {
    repo: Entity<RepoState>,
    fetch: Fetch<T>,
    list: Listing<T>,
    provider: Option<&'static Provider>,
    questions: Epoch,
}

fn boxed<T, F>(fetch: impl Fn(Core, String) -> F + 'static) -> Fetch<T>
where
    F: Future<Output = Result<Vec<T>, String>> + Send + 'static,
{
    Rc::new(move |core, path| Box::pin(fetch(core, path)))
}

impl<T: Send + 'static> HostList<T> {
    /// `fetch` asks the core, with the path of the repository.
    pub fn new<F>(repo: &Entity<RepoState>, fetch: impl Fn(Core, String) -> F + 'static) -> Self
    where
        F: Future<Output = Result<Vec<T>, String>> + Send + 'static,
    {
        let questions = Epoch::default();
        Self { repo: repo.clone(), fetch: boxed(fetch), list: Listing::default(), provider: None, questions }
    }

    pub fn list(&self) -> &Listing<T> {
        &self.list
    }

    /// Changes what is there without asking the host.
    pub fn update(&mut self, change: impl FnOnce(&mut Vec<T>), cx: &mut Context<Self>) {
        self.list.update(change);
        cx.notify();
    }

    /// None until GitGud knows that it has an account there.
    pub fn provider(&self) -> Option<&'static Provider> {
        self.provider
    }

    /// Something else is listed from now on, such as those that are closed. The
    /// answers for what was before do not count.
    pub fn ask_for<F>(&mut self, fetch: impl Fn(Core, String) -> F + 'static, cx: &mut Context<Self>)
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
        if self.list.revision() != before {
            cx.notify();
        }
        let Some(asked) = asked else { return };
        let repo = self.repo.read(cx);
        let ticket = self.questions.next().and_also(repo.ticket());
        let (bridge, path, fetch) = (repo.bridge().clone(), repo.path().to_owned(), self.fetch.clone());
        let status = {
            let path = path.clone();
            move |core: Core| async move { core.integrations_status(path).await }
        };
        // First whether there is a host and an account: an error of the host
        // does not say so.
        let known = move |this: &mut Self,
                          status: Result<gud_app::hosting::IntegrationsStatus, String>,
                          cx: &mut Context<Self>| {
            let problem = match status {
                Err(error) => Some(Problem::Failed(error)),
                Ok(status) => {
                    let host = status.provider.filter(|id| provider(id).is_some());
                    this.provider = host.as_deref().and_then(provider).filter(|_| status.has_token);
                    match host {
                        None => Some(Problem::NoOrigin),
                        Some(host) if !status.has_token => {
                            let repo = status.repo.map(|repo| (repo.owner, repo.name));
                            Some(Problem::Disconnected { host, repo })
                        }
                        Some(_) => None,
                    }
                }
            };
            if let Some(problem) = problem {
                if this.list.answer(asked, Err(problem)) {
                    cx.notify();
                }
                return;
            }
            let ticket = this.questions.ticket().and_also(this.repo.read(cx).ticket());
            let bridge = this.repo.read(cx).bridge().clone();
            let done = |this: &mut Self, items: Result<Vec<T>, String>, cx: &mut Context<Self>| {
                if this.list.answer(asked, items.map_err(Problem::Failed)) {
                    cx.notify();
                }
            };
            bridge.call(ticket, move |core| fetch(core, path), done, cx);
        };
        bridge.call(ticket, status, known, cx);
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
            .hint(crate::ui::visible(error))
            .action("retry", cx.t("common.retry"), move |_, window, cx| retry(window, cx)),
        Problem::Disconnected { host, repo } => {
            let Some(host) = provider(host) else { return gpui::Empty.into_any_element() };
            let (owner, name) = repo.clone().unwrap_or_default();
            let (owner, name) = (crate::ui::one_line(&owner), crate::ui::one_line(&name));
            let hint = texts(cx).with(host.need_token, &[("owner", &owner), ("name", &name)]);
            let state = EmptyState::new(icon, cx.t(host.connect_title)).hint(hint);
            if settings::IS_THERE {
                state.action("connect", cx.t(host.connect), |_, _, cx| {
                    settings::open(SettingsTab::Integrations, cx);
                })
            } else {
                state
            }
        }
    };
    div().w_full().child(state).into_any_element()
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
