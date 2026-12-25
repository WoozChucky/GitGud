//! The language, news, what is shown, and problems.

use std::collections::BTreeSet;

use gpui::{div, prelude::*, App, Context, SharedString, Subscription, Window};
use gud_app::problems::open_problem_log;
use gud_i18n::LANGUAGES;

use super::parts::{buttons, change, check, Choice};
use crate::app::{settings, tell_error, AppModel};
use crate::texts::{texts, words, Translate as _};
use crate::ui::{Button, SelectOption, SettingSection};

const MINUTES: [u32; 7] = [1, 2, 5, 10, 15, 30, 60];

pub struct GeneralTab {
    language: Choice,
    minutes: Choice,
    date: Choice,
    _changes: Subscription,
}

fn languages(cx: &App) -> (Vec<SelectOption>, SharedString) {
    let known = LANGUAGES.iter().map(|(code, name)| SelectOption::new(*code, *name));
    let auto = SelectOption::new("", cx.t("settings.general.languageAuto"));
    let now = settings(cx).locale.clone().unwrap_or_default();
    (std::iter::once(auto).chain(known).collect(), now.into())
}

/// Somebody may have written another number into the file.
fn minutes(cx: &App) -> (Vec<SelectOption>, SharedString) {
    let now = settings(cx).sync.minutes;
    let all: BTreeSet<u32> = MINUTES.into_iter().chain([now]).filter(|minutes| *minutes > 0).collect();
    let option = |minutes: u32| {
        let label = match minutes {
            1 => cx.t("settings.general.syncMinute").to_string(),
            _ => texts(cx).with("settings.general.syncMinutes", &[("n", &minutes)]),
        };
        SelectOption::new(minutes.to_string(), label)
    };
    let never = SelectOption::new("0", cx.t("settings.general.syncNever"));
    (all.into_iter().map(option).chain([never]).collect(), now.to_string().into())
}

fn dates(cx: &App) -> (Vec<SelectOption>, SharedString) {
    let options = vec![
        SelectOption::new("relative", cx.t("settings.edit.authorDateRelative")),
        SelectOption::new("absolute", cx.t("settings.edit.authorDateAbsolute")),
    ];
    (options, settings(cx).display.author_date.clone().into())
}

fn open_problems(cx: &mut App) {
    // Starting the Explorer can take a moment.
    let opened = cx.background_executor().spawn(async { open_problem_log() });
    cx.spawn(async move |cx| {
        if let Err(error) = opened.await {
            cx.update(|cx| tell_error(error, cx));
        }
    })
    .detach();
}

impl GeneralTab {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let changes = cx.observe(&AppModel::get(cx), |this: &mut Self, _, cx| {
            for choice in [&this.language, &this.minutes, &this.date] {
                choice.follow(cx);
            }
            cx.notify();
        });
        let language = Choice::new(
            words(|cx| cx.t("settings.general.language")),
            languages,
            |_: &mut Self, code, _, cx| {
                let code = Some(code.to_string()).filter(|code| !code.is_empty());
                change(|ui| ui.locale = code, cx);
            },
            window,
            cx,
        );
        let minutes = Choice::new(
            words(|cx| cx.t("settings.general.syncEvery")),
            minutes,
            |_: &mut Self, minutes, _, cx| {
                if let Ok(minutes) = minutes.parse() {
                    change(|ui| ui.sync.minutes = minutes, cx);
                }
            },
            window,
            cx,
        );
        let date = Choice::new(
            words(|cx| cx.t("settings.edit.authorDate")),
            dates,
            |_: &mut Self, date, _, cx| change(|ui| ui.display.author_date = date.to_string(), cx),
            window,
            cx,
        );
        Self { language, minutes, date, _changes: changes }
    }
}

impl Render for GeneralTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = settings(cx);
        // The row for the interface belongs below that for the language.
        let language = SettingSection::new(cx.t("settings.general.language"))
            .child(self.language.row(cx).hint(cx.t("settings.general.languageHint")));
        let sync = SettingSection::new(cx.t("settings.general.sync"))
            .hint(cx.t("settings.general.syncHint"))
            .child(self.minutes.row(cx));
        let hint = match ui.sync.minutes {
            0 => cx.t("settings.general.notifyOff"),
            _ => cx.t("settings.general.notifyHint"),
        };
        let notify = &ui.notify;
        let commits = cx.t("settings.general.notify.commits");
        let pulls = cx.t("settings.general.notify.pulls");
        let issues = cx.t("settings.general.notify.issues");
        let notices = SettingSection::new(cx.t("notices.title"))
            .hint(hint)
            .child(check("commits", commits, notify.commits, |ui, on| ui.notify.commits = on))
            .child(check("pulls", pulls, notify.pulls, |ui, on| ui.notify.pulls = on))
            .child(check("issues", issues, notify.issues, |ui, on| ui.notify.issues = on));
        let pictures = cx.t("settings.edit.graphAvatars");
        let pictures =
            check("pictures", pictures, ui.display.graph_avatars, |ui, on| ui.display.graph_avatars = on);
        let display =
            SettingSection::new(cx.t("settings.edit.display")).child(self.date.row(cx)).child(pictures);
        // The section for updates belongs here.
        let open = Button::new("problems", cx.t("settings.general.openProblems"));
        let problems = SettingSection::new(cx.t("settings.general.problems"))
            .hint(cx.t("settings.general.problemsHint"))
            .child(buttons().child(open.on_click(|_, _, cx| open_problems(cx))));
        div().child(language).child(sync).child(notices).child(display).child(problems)
    }
}
