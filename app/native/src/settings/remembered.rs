//! What the profile answers Git with by itself. Never the secrets.

use gpui::{div, prelude::*, Context, SharedString, Window};
use gud_app::{Core, ProfileId};
use gud_store::Remembered as Entry;

use super::parts::{card, card_icon};
use crate::accounts::{self, Owner};
use crate::app::tell_error;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{one_line, paragraph, Button, IconName, SettingSection};

pub struct Remembered {
    owner: Owner,
    /// None until they are known.
    entries: Option<Vec<Entry>>,
}

impl Remembered {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self { owner: Owner::now(cx), entries: None };
        this.load(None, cx);
        this
    }

    /// After forgetting one of them.
    fn load(&mut self, forget: Option<Entry>, cx: &mut Context<Self>) {
        let work = move |core: &Core, profile: ProfileId| {
            let done = forget.map_or(Ok(()), |one| accounts::forget(core, profile, one.kind, one.target));
            Ok((done, core.get_settings()?.remembered))
        };
        let entries = self.owner.run_ordered(work, cx);
        cx.spawn(async move |this, cx| {
            let entries = entries.await;
            let _ = this.update(cx, |this, cx| {
                if !this.owner.is_shown() {
                    return;
                }
                let done = entries.and_then(|(done, entries)| {
                    this.entries = Some(entries);
                    done
                });
                if let Err(error) = done {
                    tell_error(error, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn card(&self, at: usize, entry: &Entry, cx: &Context<Self>) -> impl IntoElement {
        let kind = match entry.kind.as_str() {
            "u" => cx.t("settings.remembered.kind.u"),
            "p" => cx.t("settings.remembered.kind.p"),
            _ => cx.t("settings.remembered.kind.pw"),
        };
        let target = one_line(&entry.target);
        let label = texts(cx).with("settings.remembered.forgetOne", &[("target", &target)]);
        let forget = entry.clone();
        let button = Button::new("forget", label)
            .text(cx.t("settings.remembered.forget"))
            .tooltip(target)
            .on_click(cx.listener(move |this, _, _, cx| this.load(Some(forget.clone()), cx)));
        let icon = card_icon(IconName::Person, cx);
        let id = (SharedString::new_static("remembered"), at).into();
        card(id, Some(icon), &entry.target, &[(kind, tokens(cx).fg_dim)], cx).child(button)
    }
}

impl Render for Remembered {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(entries) = &self.entries else { return div() };
        let none = entries
            .is_empty()
            .then(|| paragraph(cx.t("settings.remembered.none")).text_color(tokens(cx).fg_dim));
        let cards: Vec<_> = entries.iter().enumerate().map(|(at, entry)| self.card(at, entry, cx)).collect();
        div().child(
            SettingSection::new(cx.t("settings.remembered.title"))
                .hint(cx.t("settings.remembered.hint"))
                .children(cards)
                .children(none),
        )
    }
}
