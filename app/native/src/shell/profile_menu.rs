//! The profiles and how to make one.

use gpui::{div, prelude::*, px, App, Entity, Hsla, Rgba, Window};
use gud_store::{Profile, ProfileDraft};
use gud_ui_core::history::SettingsTab;

use crate::app::AppModel;
use crate::overlay::{FormDialog, FormField, MenuItem};
use crate::settings;
use crate::texts::Translate as _;
use crate::theme::tokens;

pub const COLOURS: [&str; 8] =
    ["#45c4b0", "#61afef", "#7eca93", "#e5c07b", "#d19a66", "#e06c75", "#c678dd", "#a78bfa"];

fn colour(profile: &Profile, cx: &App) -> Hsla {
    colour_of(&profile.color, cx)
}

pub fn colour_of(colour: &str, cx: &App) -> Hsla {
    Rgba::try_from(colour).map_or_else(|_| tokens(cx).accent, Into::into)
}

/// The first letter of its name on its colour.
pub fn badge(profile: &Profile, cx: &App) -> impl IntoElement {
    let tokens = tokens(cx);
    let letter = profile.name.trim().chars().next().unwrap_or('?').to_uppercase().to_string();
    div()
        .flex_none()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(colour(profile, cx))
        .text_color(tokens.on_accent)
        .text_size(tokens.text_sm)
        .font_weight(tokens.semibold)
        .child(letter)
}

pub fn items(model: &Entity<AppModel>, cx: &App) -> Vec<MenuItem> {
    let state = model.read(cx);
    let active = state.profile().map(|profile| profile.id.clone());
    let profiles = state.profiles().iter().map(|profile| {
        let (model, id) = (model.clone(), profile.id.clone());
        let mark = if Some(&profile.id) == active.as_ref() { "✓ " } else { "" };
        MenuItem::new(format!("{mark}{}", profile.name), move |_, cx| {
            model.update(cx, |model, cx| model.switch_profile(&id, cx));
        })
    });
    let more = [
        MenuItem::new(cx.t("profiles.manage"), |_, cx| settings::open(SettingsTab::Profile, cx))
            .disabled(!settings::IS_THERE)
            .separated(),
        MenuItem::new(cx.t("profiles.newItem"), new_profile),
    ];
    profiles.chain(more).collect()
}

pub fn new_profile(window: &mut Window, cx: &mut App) {
    let model = AppModel::get(cx);
    let profiles = model.read(cx).profiles();
    let is_free = |colour: &&&str| profiles.iter().all(|profile| profile.color != **colour);
    let colour = (*COLOURS.iter().find(is_free).unwrap_or(&"#45c4b0")).to_owned();
    let default = cx.t("profiles.gitDefault");
    let fields = vec![
        FormField::text("name", cx.t("profiles.name"))
            .placeholder(cx.t("profiles.namePlaceholder"))
            .required(),
        FormField::text("git_name", cx.t("profiles.gitName")).placeholder(default.clone()),
        FormField::text("git_email", cx.t("profiles.gitEmail"))
            .placeholder(default)
            .hint(cx.t("profiles.identityHint")),
    ];
    let form =
        FormDialog::new(cx.t("profiles.new"), cx.t("profiles.create"), fields, move |values, _, cx| {
            let text = |name| values.text(name).trim().to_owned();
            let draft = ProfileDraft {
                name: text("name"),
                color: colour.clone(),
                git_name: text("git_name"),
                git_email: text("git_email"),
            };
            model.update(cx, |model, cx| model.create_profile(draft, cx))
        });
    drop(form.message(cx.t("profiles.newHint")).ask(window, cx)); // the form does the rest
}
