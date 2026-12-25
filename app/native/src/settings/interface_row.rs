//! The choice between the two interfaces.

use gpui::{prelude::*, App, Context, Entity, Focusable as _, SharedString, Subscription, Window};

use crate::app::AppModel;
use crate::overlay::ConfirmDialog;
use crate::switch;
use crate::texts::{locale, Translate as _};
use crate::ui::{Select, SelectEvent, SelectOption, SettingRow};

const WEB: &str = "web";
const NATIVE: &str = "native";

/// The row below the one for the language. This program shows native, so that is
/// what is chosen, and web is there with every GitGud.
struct InterfaceRow {
    select: Entity<Select>,
    _chosen: Subscription,
}

/// `.child(interface_row(window, cx))`; it keeps what it needs by itself, and
/// begins anew in another language.
pub fn interface_row(window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let id = SharedString::from(format!("interface-{}", locale(cx)));
    window.use_keyed_state(id, cx, InterfaceRow::new)
}

fn options(cx: &App) -> Vec<SelectOption> {
    vec![SelectOption::new(WEB, cx.t("interface.web")), SelectOption::new(NATIVE, cx.t("interface.native"))]
}

impl InterfaceRow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let select = cx.new(|cx| Select::new(cx.t("interface.title"), options(cx), NATIVE, cx).fill());
        let chosen = cx.subscribe_in(&select, window, |this, select, _: &SelectEvent, window, cx| {
            if select.read(cx).value() == WEB {
                this.ask(window, cx);
            }
        });
        Self { select, _chosen: chosen }
    }

    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let core = AppModel::get(cx).read(cx).bridge().core().clone();
        let mut message = cx.t("interface.askText").to_string();
        if core.terminals_at_work() {
            message = format!("{} {message}", cx.t("interface.askPrograms"));
        }
        let dialog = ConfirmDialog::new(cx.t("interface.askTitle"))
            .message(message)
            .confirm_label(cx.t("interface.restart"));
        let answer = dialog.ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await {
                if let Ok(change) = cx.update(|_, cx| switch::ask_for_web(cx)) {
                    change.await; // it says itself why it did not
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.select.update(cx, |select, cx| select.set_options(options(cx), NATIVE, cx));
            });
        })
        .detach();
    }
}

impl Render for InterfaceRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SettingRow::new(cx.t("interface.title"))
            .hint(cx.t("interface.hint"))
            .is_for(&self.select.focus_handle(cx))
            .child(self.select.clone())
    }
}
