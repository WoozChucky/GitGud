//! Signing in with the browser, from the first request until it is approved,
//! cancelled or failed. However its window goes, the wait ends with it.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot::{self, Sender};
use gpui::{
    div, prelude::*, px, App, Context, FocusHandle, FontWeight, Role, SharedString, Subscription, Window,
};
use gpui_base::{SelectableText, TestSupportExt as _};
use gud_app::Event;

use crate::accounts::{self, Owner, Service};
use crate::app::actions::open_web;
use crate::app::AppModel;
use crate::clipboard;
use crate::overlay::{self, error_box, FormDialog, FormField, FormValues, Modal, ModalId};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{paragraph, Button, ButtonKind, Live, Spinner};

/// `client` is the app it is done with. Without one it is asked for first.
pub fn begin(service: Service, client: Option<String>, owner: Owner, window: &mut Window, cx: &mut App) {
    match client.filter(|id| !id.trim().is_empty()) {
        Some(client) => show(service, client, owner, window, cx),
        None => ask_client(service, String::new(), owner, window, cx),
    }
}

/// Not from inside of an update of a view that has the keyboard.
fn ask_client(service: Service, client: String, owner: Owner, window: &mut Window, cx: &mut App) {
    let Some(app) = service.app() else { return };
    let field = FormField::text("id", cx.t("settings.integrations.clientId")).value(client).required();
    let (of, chosen) = (owner.clone(), Rc::<RefCell<String>>::default());
    let typed = chosen.clone();
    let submit = move |values: FormValues, _: &mut Window, cx: &mut App| {
        let id = values.text("id").trim().to_owned();
        typed.borrow_mut().clone_from(&id);
        let set = of.run_ordered(move |core, profile| accounts::set_client(core, profile, service, &id), cx);
        cx.spawn(async move |_| set.await)
    };
    let title = texts(cx).with("settings.integrations.signIn", &[("name", &service.name())]);
    let form = FormDialog::new(title, cx.t("common.continue"), vec![field], submit)
        .message(cx.t(app.hint))
        .link(cx.t("settings.integrations.createOAuthApp"), |_, _, cx| open_web(Some(app.page.into()), cx));
    window.defer(cx, move |window, cx| {
        let is_set = form.ask(window, cx);
        window
            .spawn(cx, async move |cx| {
                if is_set.await && owner.is_shown() {
                    let _ = cx.update(|window, cx| {
                        owner.changed(cx);
                        show(service, chosen.take(), owner, window, cx);
                    });
                }
            })
            .detach();
    });
}

enum Stage {
    Starting,
    Approve { url: String, code: Option<SharedString> },
    Failed(SharedString),
}

struct SignIn {
    service: Service,
    client: String,
    owner: Owner,
    stage: Stage,
    /// Is dropped when nobody waits any more, which cancels it.
    running: Option<Sender<()>>,
    /// Of the main button, whichever it is now.
    main: FocusHandle,
    id: ModalId,
    _events: [Subscription; 2],
}

fn show(service: Service, client: String, owner: Owner, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        if !owner.is_shown() {
            return;
        }
        let view = cx.new(|cx| SignIn::new(service, client, owner, window, cx));
        let title = texts(cx).with("settings.integrations.signIn", &[("name", &service.name())]);
        let main = view.read(cx).main.clone();
        let id = overlay::open_modal(Modal::new(title, view.clone(), main).width(px(460.)), window, cx);
        view.update(cx, |view, cx| {
            view.id = id;
            view.start(window, cx);
        });
    });
}

impl SignIn {
    fn new(
        service: Service,
        client: String,
        owner: Owner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let model = AppModel::get(cx);
        let events = [
            cx.subscribe_in(&model, window, |this, _, event: &Event, window, cx| {
                this.hear(event, window, cx)
            }),
            // What is approved from now on would be for a profile nobody sees.
            cx.observe_in(&model, window, |this, _, window, cx| {
                if !this.owner.is_shown() {
                    this.close(window, cx);
                }
            }),
        ];
        let main = cx.focus_handle();
        let (stage, id) = (Stage::Starting, ModalId::NONE);
        Self { service, client, owner, stage, running: None, main, id, _events: events }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.defer(cx, move |window, cx| overlay::close_modal(id, window, cx));
    }

    /// The keyboard goes to the main button of it.
    fn enter(&mut self, stage: Stage, window: &mut Window, cx: &mut Context<Self>) {
        self.stage = stage;
        self.main.focus(window, cx);
        cx.notify();
    }

    fn hear(&mut self, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        let Event::SignIn { provider, url, code } = event else { return };
        if self.running.is_some() && provider == self.service.id() {
            let code = code.clone().map(SharedString::from);
            self.enter(Stage::Approve { url: url.clone(), code }, window, cx);
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let service = self.service;
        let (running, wanted) = oneshot::channel();
        self.running = Some(running);
        self.enter(Stage::Starting, window, cx);
        let answer =
            self.owner.run(move |core, profile| accounts::sign_in(core, profile, service, wanted), cx);
        let owner = self.owner.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, _| this.running = None);
            match answer {
                // It counts also when it was approved while the window closed,
                // but only for the profile that asked.
                Ok(login) => {
                    let _ = cx.update(|_, cx| {
                        if let Some(login) = login {
                            owner.connected(service, &login, cx);
                        }
                    });
                    let _ = this.update_in(cx, |this, window, cx| this.close(window, cx));
                }
                Err(error) => {
                    let failed = Stage::Failed(error.trim_end().to_owned().into());
                    let _ = this.update_in(cx, |this, window, cx| this.enter(failed, window, cx));
                }
            }
        })
        .detach();
    }

    fn open_page(&mut self, cx: &mut Context<Self>) {
        let Stage::Approve { url, code } = &self.stage else { return };
        let (url, code) = (url.clone(), code.clone());
        if let Some(code) = code {
            clipboard::copy(code.to_string(), cx, |_| ());
        }
        // Also when nothing was copied: the code can be read and typed.
        open_web(Some(url), cx);
    }

    fn change_client(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        ask_client(self.service, self.client.clone(), self.owner.clone(), window, cx);
    }

    fn code(&self, code: &SharedString, cx: &App) -> impl IntoElement {
        let tokens = tokens(cx);
        let text = SelectableText::new("text", code.clone()).selection_color(tokens.accent_selection);
        div()
            .id("sign-in-code")
            .test_support()
            .role(Role::Status)
            .aria_label(code.clone())
            .flex()
            .justify_center()
            .p(px(14.))
            .bg(tokens.bg_input)
            .border_1()
            .border_color(tokens.border)
            .rounded(tokens.radius_sm)
            .font_family(tokens.font_mono.family.clone())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(26.))
            .line_height(px(34.))
            .child(text)
    }
}

impl Render for SignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dim = tokens(cx).fg_dim;
        let name = self.service.name();
        let with = |key: &'static str| texts(cx).with(key, &[("name", &name)]);
        let title = with("settings.integrations.signIn");
        let waits = |text: SharedString| {
            let status = div().id("status").role(Role::Status).aria_label(text.clone());
            let status = status.flex().items_center().gap(px(6.)).text_color(dim);
            Live::polite(status.child(Spinner::new("waiting")).child(text))
        };
        let mut body = div().flex().flex_col().gap(px(10.)).child(overlay::title(title.into(), cx));
        body = match &self.stage {
            Stage::Starting => body.child(waits(with("settings.integrations.starting").into())),
            Stage::Approve { code, .. } => {
                let ask = match code {
                    Some(_) => with("settings.integrations.approveCode"),
                    None => with("settings.integrations.approve"),
                };
                body.child(paragraph(ask).text_color(dim))
                    .children(code.as_ref().map(|code| self.code(code, cx)))
                    .child(waits(cx.t("settings.integrations.waiting")))
            }
            Stage::Failed(error) => body.child(error_box(error.clone(), cx)),
        };
        let cancel = Button::new("cancel", cx.t("common.cancel")).kind(ButtonKind::Ghost);
        let cancel = cancel.on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let main = |id, label: SharedString| {
            Button::new(id, label).kind(ButtonKind::Primary).track_focus(&self.main)
        };
        let actions = match &self.stage {
            Stage::Starting => overlay::actions().child(cancel.track_focus(&self.main)),
            Stage::Approve { code, .. } => {
                let label = match code {
                    Some(_) => with("settings.integrations.copyAndOpen"),
                    None => with("settings.integrations.openAgain"),
                };
                let open = cx.listener(|this, _, _, cx| this.open_page(cx));
                overlay::actions().child(cancel).child(main("open", label.into()).on_click(open))
            }
            Stage::Failed(_) => {
                let page = self.service.app().map(|app| {
                    let label = with("settings.integrations.openAppSettings");
                    let button = Button::new("app", label).kind(ButtonKind::Link);
                    let open = move |_: &_, _: &mut Window, cx: &mut App| open_web(Some(app.page.into()), cx);
                    div().mr_auto().child(button.on_click(open))
                });
                let change = Button::new("client", cx.t("settings.integrations.changeClientId"))
                    .kind(ButtonKind::Ghost)
                    .on_click(cx.listener(|this, _, window, cx| this.change_client(window, cx)));
                let retry = cx.listener(|this, _, window, cx| this.start(window, cx));
                let retry = main("retry", cx.t("common.retry")).on_click(retry);
                overlay::actions().children(page).child(change).child(cancel).child(retry)
            }
        };
        body.child(actions)
    }
}
