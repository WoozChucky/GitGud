//! The accounts of the profile, with hosts of repositories and with trackers.

use gpui::{div, prelude::*, App, Context, Entity, SharedString, Subscription, Window};
use gud_app::is_same_address;

use super::parts::{card, card_icon};
use super::remembered::Remembered;
use super::sign_in;
use crate::accounts::{self, Accounts, Owner, Service};
use crate::app::actions::open_web;
use crate::app::{tell, AppModel};
use crate::bridge::Epoch;
use crate::overlay::{self, ConfirmDialog, FormDialog, FormValues, PromptDialog};
use crate::shell::clone::set_source;
use crate::shell::repo_dialog;
use crate::texts::{error_text, texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{one_line, paragraph, visible, Button, ButtonKind, EmptyState, IconName, SettingSection};

pub struct IntegrationsTab {
    owner: Owner,
    accounts: Option<Accounts>,
    error: Option<SharedString>,
    asked: Epoch,
    /// The press that a form is on its way for.
    connecting: Epoch,
    /// Of the accounts that were asked for last.
    revision: u64,
    remembered: Entity<Remembered>,
    _changes: Subscription,
}

impl IntegrationsTab {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let changes = cx.observe_in(&model, window, |this: &mut Self, model, _, cx| {
            let revision = model.read(cx).revision();
            if revision != this.revision {
                this.revision = revision;
                this.load(cx);
            }
        });
        let mut this = Self {
            owner: Owner::now(cx),
            accounts: None,
            error: None,
            asked: Epoch::default(),
            connecting: Epoch::default(),
            revision: model.read(cx).revision(),
            remembered: cx.new(Remembered::new),
            _changes: changes,
        };
        this.load(cx);
        this
    }

    /// What is shown stays until the answer is there.
    fn load(&mut self, cx: &mut Context<Self>) {
        let latest = self.asked.next();
        let accounts = self.owner.run_ordered(accounts::accounts, cx);
        cx.spawn(async move |this, cx| {
            let accounts = accounts.await;
            let _ = this.update(cx, |this, cx| {
                if !latest.holds() || !this.owner.is_shown() {
                    return;
                }
                match accounts {
                    Ok(accounts) => (this.accounts, this.error) = (Some(accounts), None),
                    Err(error) => {
                        (this.accounts, this.error) = (None, Some(visible(&error_text(&error, cx)).into()))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn connect(&mut self, service: Service, window: &mut Window, cx: &mut Context<Self>) {
        let Some(accounts) = self.accounts.clone() else { return };
        let latest = self.connecting.next();
        let owner = self.owner.clone();
        let server = accounts.server(service).map(str::to_owned);
        if service != Service::Azure {
            let fields = accounts.fields(service, None, cx);
            return window.defer(cx, move |window, cx| ask_token(service, server, fields, owner, window, cx));
        }
        let path = AppModel::get(cx).read(cx).active().map(|repo| repo.read(cx).path().to_owned());
        let known = owner.run(|core, profile| accounts::organization(core, profile, path), cx);
        cx.spawn_in(window, async move |this, cx| {
            // It can be typed as well.
            let known = known.await.unwrap_or_default();
            // By now the user can be somewhere else.
            let _ = this.update_in(cx, |_, window, cx| {
                if latest.holds() && owner.is_shown() && !overlay::is_open(cx) {
                    let fields = accounts.fields(service, known, cx);
                    window.defer(cx, move |window, cx| ask_token(service, server, fields, owner, window, cx));
                }
            });
        })
        .detach();
    }

    fn disconnect(&self, service: Service, window: &mut Window, cx: &mut Context<Self>) {
        let title = texts(cx).with("settings.integrations.disconnectTitle", &[("name", &service.name())]);
        let dialog = ConfirmDialog::new(title).message(cx.t("settings.integrations.disconnectHint"));
        let dialog = dialog.confirm_label(cx.t("settings.integrations.disconnect")).danger();
        let owner = self.owner.clone();
        window.defer(cx, move |window, cx| {
            let answer = dialog.ask(window, cx);
            cx.spawn(async move |cx| {
                if answer.await {
                    let done = cx.update(|cx| {
                        owner.run_ordered(
                            move |core, profile| accounts::disconnect(core, profile, service),
                            cx,
                        )
                    });
                    let done = done.await;
                    cx.update(|cx| match done {
                        Ok(()) => owner.changed(cx),
                        Err(error) => owner.failed(error, cx),
                    });
                }
            })
            .detach();
        });
    }

    fn change_server(&self, service: Service, window: &mut Window, cx: &mut Context<Self>) {
        let Some(accounts) = &self.accounts else { return };
        let is_connected = accounts.is_connected(service);
        let now = accounts.server(service).unwrap_or_default().to_owned();
        let owner = self.owner.clone();
        window.defer(cx, move |window, cx| {
            let prompt = PromptDialog::new(cx.t("settings.integrations.serverLabel"))
                .message(cx.t("settings.integrations.serverHint"))
                .value(now.clone())
                .placeholder("https://git.corp.example");
            let answer = prompt.ask(window, cx);
            window
                .spawn(cx, async move |cx| {
                    let Some(url) = answer.await else { return };
                    let url = url.trim().to_owned();
                    // With a slash more it is no other one.
                    if url == now || is_same_address(&url, &now) {
                        return;
                    }
                    if is_connected {
                        let sure = cx.update(|window, cx| {
                            let title = texts(cx)
                                .with("settings.integrations.serverChange", &[("name", &service.name())]);
                            let dialog = ConfirmDialog::new(title);
                            dialog
                                .message(cx.t("settings.integrations.serverChangeHint"))
                                .confirm_label(cx.t("common.continue"))
                                .danger()
                                .ask(window, cx)
                        });
                        let Ok(sure) = sure else { return };
                        if !sure.await {
                            return;
                        }
                    }
                    let is_none = url.is_empty();
                    let done = cx.update(|_, cx| {
                        owner.run_ordered(
                            move |core, profile| accounts::set_server(core, profile, service, &url),
                            cx,
                        )
                    });
                    let Ok(done) = done else { return };
                    let done = done.await;
                    let _ = cx.update(|_, cx| match done {
                        Ok(()) if !owner.is_shown() => {}
                        Ok(()) => {
                            let said = match is_none {
                                true => cx.t("settings.integrations.serverCleared"),
                                false => cx.t("settings.integrations.serverSaved"),
                            };
                            tell(said, cx);
                            owner.changed(cx);
                        }
                        Err(error) => owner.failed(error, cx),
                    });
                })
                .detach();
        });
    }

    fn card(&self, accounts: &Accounts, service: Service, cx: &Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let is_connected = accounts.is_connected(service);
        let server = accounts.server(service);
        let detail = server.or(accounts.jira_site().filter(|_| service == Service::Jira && is_connected));
        let mut about = vec![if is_connected {
            (cx.t("settings.integrations.connected"), tokens.green)
        } else {
            (cx.t("settings.integrations.notConnected"), tokens.fg_dim)
        }];
        // Spaces at the end of a text take no room.
        about.extend(detail.map(|detail| (format!("\u{a0}· {}", one_line(detail)).into(), tokens.fg_dim)));

        let has_app = service.app().is_some();
        let button = |id: &'static str, key: &'static str| Button::new(id, cx.t(key));
        let servers = has_app.then(|| {
            button("server", "settings.integrations.server")
                .kind(ButtonKind::Ghost)
                .on_click(cx.listener(move |this, _, window, cx| this.change_server(service, window, cx)))
        });
        // The sign-in knows the servers of GitHub and GitLab only.
        let browser = (has_app && !is_connected && server.is_none()).then(|| {
            button("browser", "settings.integrations.browser").on_click(cx.listener(
                move |this, _, window, cx| {
                    let client = this.accounts.as_ref().and_then(|accounts| accounts.client(service));
                    sign_in::begin(service, client.map(str::to_owned), this.owner.clone(), window, cx);
                },
            ))
        });
        let clone = (is_connected && service.is_host()).then(|| {
            button("clone", "repoDialog.cloneButton")
                .on_click(move |_, window, cx| clone_from(service, window, cx))
        });
        let account = if is_connected {
            button("disconnect", "settings.integrations.disconnect")
                .kind(ButtonKind::Danger)
                .on_click(cx.listener(move |this, _, window, cx| this.disconnect(service, window, cx)))
        } else {
            button("connect", "settings.integrations.connect")
                .kind(ButtonKind::Primary)
                .on_click(cx.listener(move |this, _, window, cx| this.connect(service, window, cx)))
        };
        let icon = card_icon(service.icon(), cx);
        card(service.id().into(), Some(icon), service.name(), &about, cx)
            .children(servers)
            .children(browser)
            .children(clone)
            .child(account)
    }
}

fn clone_from(host: Service, window: &mut Window, cx: &mut App) {
    set_source(Some(host), cx);
    repo_dialog::open(repo_dialog::Tab::Clone, window, cx);
}

/// The form of a service. What is wrong with it is said there, and what was
/// typed stays.
fn ask_token(
    service: Service,
    server: Option<String>,
    fields: Vec<crate::overlay::FormField>,
    owner: Owner,
    window: &mut Window,
    cx: &mut App,
) {
    let submit = move |values: FormValues, _: &mut Window, cx: &mut App| {
        let secrets = ["token", "key"].map(|name| values.text(name));
        let server = server.clone();
        let login =
            owner.run(move |core, profile| accounts::connect(core, profile, service, server, values), cx);
        let owner = owner.clone();
        cx.spawn(async move |cx| {
            let login = login
                .await
                .map_err(|error| gud_app::without(&error, &secrets.each_ref().map(|secret| &**secret)))?;
            cx.update(|cx| owner.connected(service, &login, cx));
            Ok(())
        })
    };
    let words = service.words();
    let title = texts(cx).with("settings.integrations.connectTo", &[("name", &service.name())]);
    let form = FormDialog::new(title, cx.t("settings.integrations.connect"), fields, submit)
        .message(cx.t(words.hint))
        .link(cx.t(words.create), move |values, _, cx| open_web(Some(service.token_page(&values)), cx));
    drop(form.ask(window, cx));
}

impl Render for IntegrationsTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(accounts) = &self.accounts else {
            let Some(error) = self.error.clone() else {
                return div().child(paragraph(cx.t("common.loading")).text_color(tokens(cx).fg_dim));
            };
            let failed = EmptyState::new(IconName::Plug, cx.t("common.loadError")).hint(error);
            let retry = cx.listener(|this, _, _, cx| this.load(cx));
            return div().child(failed.action("retry", cx.t("common.retry"), retry));
        };
        let hosts = Service::HOSTS.map(|service| self.card(accounts, service, cx));
        let trackers = Service::TRACKERS.map(|service| self.card(accounts, service, cx));
        div()
            .child(SettingSection::new(cx.t("settings.integrations.hosting")).children(hosts))
            .child(SettingSection::new(cx.t("settings.integrations.trackers")).children(trackers))
            .child(self.remembered.clone())
    }
}
