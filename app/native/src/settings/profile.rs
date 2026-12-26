//! The profile itself, and the others.

use gpui::{div, prelude::*, px, transparent_black, App, Context, Entity, Role, Subscription, Window};
use gpui_base::TestSupportExt as _;
use gud_store::Profile;

use super::parts::{buttons, card, Line};
use crate::app::AppModel;
use crate::overlay::ConfirmDialog;
use crate::shell::profile_menu::{badge as picture, colour_of, new_profile, COLOURS};
use crate::texts::{texts, words, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    badge, tell_failure, Button, IconButton, IconName, Press, Saved, SettingRow, SettingSection,
};

/// The one that is there in any case.
const DEFAULT: &str = "default";

pub struct ProfileTab {
    model: Entity<AppModel>,
    name: Line,
    git_name: Line,
    git_email: Line,
    _changes: Subscription,
}

fn now(of: fn(&Profile) -> &str) -> impl Fn(&App) -> gpui::SharedString {
    move |cx| AppModel::get(cx).read(cx).profile().map_or("", of).to_owned().into()
}

fn change(change: impl FnOnce(&mut Profile), cx: &mut App) -> Saved {
    AppModel::get(cx).update(cx, |model, cx| {
        let id = model.profile().map(|profile| profile.id.clone()).unwrap_or_default();
        model.change_profile(&id, change, cx)
    })
}

fn delete(profile: &Profile, window: &mut Window, cx: &mut App) {
    let id = profile.id.clone();
    let title = texts(cx).with("profiles.deleteTitle", &[("name", &profile.name)]);
    let dialog = ConfirmDialog::new(title).message(cx.t("profiles.deleteHint"));
    let answer = dialog.confirm_label(cx.t("common.delete")).danger().ask(window, cx);
    let model = AppModel::get(cx);
    cx.spawn(async move |cx| {
        if answer.await {
            model.update(cx, |model, cx| model.delete_profile(&id, cx));
        }
    })
    .detach();
}

impl ProfileTab {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let changes = cx.observe_in(&model, window, |this, _, window, cx| {
            for line in [&this.name, &this.git_name, &this.git_email] {
                line.follow(window, cx);
            }
            cx.notify();
        });
        let name = Line::new(
            words(|cx| cx.t("profiles.name")),
            now(|profile| &profile.name),
            |text, cx| change(|profile| profile.name = text, cx),
            window,
            cx,
        );
        let git_name = Line::new(
            words(|cx| cx.t("profiles.gitName")),
            now(|profile| &profile.git_name),
            |text, cx| change(|profile| profile.git_name = text, cx),
            window,
            cx,
        );
        let git_email = Line::new(
            words(|cx| cx.t("profiles.gitEmail")),
            now(|profile| &profile.git_email),
            |text, cx| change(|profile| profile.git_email = text, cx),
            window,
            cx,
        );
        let of_git = || words(|cx| cx.t("profiles.gitDefault"));
        Self {
            model,
            name: name.required(cx),
            git_name: git_name.placeholder(of_git(), window, cx),
            git_email: git_email.placeholder(of_git(), window, cx),
            _changes: changes,
        }
    }

    fn colours(profile: &Profile, cx: &App) -> impl IntoElement {
        let tokens = tokens(cx);
        let name = cx.t("profiles.color");
        let colours = COLOURS.iter().enumerate().map(|(at, colour)| {
            let is_chosen = profile.color.eq_ignore_ascii_case(colour);
            let mut press = Press::new(("colour", at), format!("{name} {}", at + 1));
            press.role = Role::RadioButton;
            press.pressed = Some(is_chosen);
            press.on_click = Some(Box::new(move |_, _, cx| {
                let saved = change(|profile| profile.color = (*colour).to_owned(), cx);
                tell_failure(saved, cx);
            }));
            press
                .element(2., tokens.radius_pill)
                .size(px(22.))
                .rounded_full()
                .border_2()
                .border_color(if is_chosen { tokens.fg } else { transparent_black() })
                .bg(colour_of(colour, cx))
        });
        let row = div().id("colours").test_support().role(Role::RadioGroup).aria_label(name.clone());
        SettingRow::new(name.clone()).child(row.flex().gap(px(8.)).children(colours))
    }

    fn card(&self, at: usize, profile: &Profile, is_active: bool, cx: &App) -> impl IntoElement {
        let about = Some(profile.git_email.clone()).filter(|email| !email.is_empty());
        let about = about.map(|email| (email.into(), tokens(cx).fg_dim));
        let card = card(
            ("profile", at).into(),
            Some(picture(profile, cx).into_any_element()),
            &profile.name,
            about.as_slice(),
            cx,
        );
        if is_active {
            return card.child(badge(cx.t("profiles.active"), cx));
        }
        let (model, id, of) = (self.model.clone(), profile.id.clone(), profile.clone());
        let switch = Button::new("switch", cx.t("profiles.switch"))
            .on_click(move |_, _, cx| model.update(cx, |model, cx| model.switch_profile(&id, cx)));
        let delete = (profile.id != DEFAULT).then(|| {
            IconButton::new("delete", IconName::Trash, cx.t("common.delete"))
                .on_click(move |_, window, cx| delete(&of, window, cx))
        });
        card.child(switch).children(delete)
    }
}

impl Render for ProfileTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.model.read(cx);
        let Some(current) = state.profile() else { return div() };
        let cards = state.profiles().iter().enumerate();
        let cards = cards.map(|(at, profile)| self.card(at, profile, profile.id == current.id, cx));
        let this = SettingSection::new(cx.t("profiles.current"))
            .hint(cx.t("profiles.scopeHint"))
            .child(self.name.row(cx))
            .child(Self::colours(current, cx));
        let identity = SettingSection::new(cx.t("profiles.identity"))
            .hint(cx.t("profiles.identityHint"))
            .child(self.git_name.row(cx))
            .child(self.git_email.row(cx));
        let new = Button::new("new", cx.t("profiles.newItem"));
        let all = SettingSection::new(cx.t("profiles.all"))
            .children(cards)
            .child(buttons().child(new.on_click(|_, window, cx| new_profile(window, cx))));
        div().child(this).child(identity).child(all)
    }
}
