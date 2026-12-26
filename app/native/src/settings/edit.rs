//! What GitGud asks about before it does it.

use gpui::{prelude::*, Context, Subscription, Window};

use super::parts::check;
use crate::app::{settings, AppModel};
use crate::texts::Translate as _;
use crate::ui::SettingSection;

pub struct EditTab(#[allow(dead_code)] Subscription);

impl EditTab {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self(cx.observe(&AppModel::get(cx), |_, _, cx| cx.notify()))
    }
}

impl Render for EditTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = settings(cx);
        let ask = &ui.confirm;
        let force = cx.t("settings.edit.confirmForceDelete");
        let detached = cx.t("settings.edit.confirmDetached");
        let amend = cx.t("settings.edit.confirmAmend");
        let main = cx.t("settings.edit.confirmDefaultBranch");
        SettingSection::new(cx.t("settings.edit.confirmBefore"))
            .child(check("force", force, ask.delete_remote_force, |ui, on| {
                ui.confirm.delete_remote_force = on
            }))
            .child(check("detached", detached, ask.detached_head_commit, |ui, on| {
                ui.confirm.detached_head_commit = on;
            }))
            .child(check("amend", amend, ask.amend, |ui, on| ui.confirm.amend = on))
            .child(check("main", main, ask.default_branch_commit, |ui, on| {
                ui.confirm.default_branch_commit = on;
            }))
    }
}
