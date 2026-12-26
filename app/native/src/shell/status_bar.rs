//! What Git is doing now and what it last said.

use std::time::Duration;

use gpui::{div, prelude::*, px, App, ClickEvent, Context, Entity, Hsla, SharedString, Subscription, Window};
use gpui_base::TestSupportExt as _;

use super::parts::{pane_head, pane_title};
use super::{about, shortcuts};
use gud_ui_core::repo::titles;
use gud_ui_core::updates;

use crate::app::{actions, AppModel};
use crate::dates;
use crate::texts::{texts, words, Translate as _};
use crate::theme::{tokens, LINE_MONO};
use crate::ui::{lit_when, tooltip, Icon, IconButton, IconName, Press, ReadText, Spinner};

/// How often `Fetched 2 min ago` is told again.
const RETELL: Duration = Duration::from_secs(30);

pub struct StatusBar {
    model: Entity<AppModel>,
    /// Of the repository in front, for what is running in it.
    _repo: Option<Subscription>,
    _changes: Subscription,
}

/// A button without a frame.
struct Plain {
    id: &'static str,
    icon: Option<IconName>,
    label: SharedString,
    /// Empty when the label says it all.
    title: SharedString,
    colour: Option<Hsla>,
    disabled: bool,
}

impl StatusBar {
    pub fn new(model: &Entity<AppModel>, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(RETELL).await;
            // Nothing is drawn again when there is nothing to tell.
            let told = this.update(cx, |this, cx| {
                let model = this.model.read(cx);
                let active = model.front().and_then(|repo| model.last_look(repo.read(cx).path()));
                if active.is_some() {
                    cx.notify();
                }
            });
            if told.is_err() {
                return;
            }
        })
        .detach();
        let changes = cx.observe(model, |this, _, cx| this.follow(cx));
        let mut this = Self { model: model.clone(), _repo: None, _changes: changes };
        this.follow(cx);
        this
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let repo = self.model.read(cx).active().cloned();
        self._repo = repo.map(|repo| cx.observe(&repo, |_, _, cx| cx.notify()));
        cx.notify();
    }

    fn button(
        &self,
        what: Plain,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tokens = tokens(cx);
        let mut press = Press::new(what.id, what.label.clone());
        press.tooltip = Some(what.title).filter(|title| !title.is_empty());
        press.disabled = what.disabled;
        press.on_click = Some(Box::new(on_click));
        press
            .element(1., tokens.radius_sm)
            .gap(px(5.))
            .px(px(7.))
            .py(px(2.))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(tokens.radius_sm)
            .text_color(what.colour.unwrap_or(tokens.fg_dim))
            .hover(lit_when(!what.disabled, |style| {
                style.bg(tokens.btn_bg_hover).border_color(tokens.accent)
            }))
            .children(what.icon.map(|icon| Icon::new(icon).size(px(12.))))
            .child(what.label)
    }

    /// How fresh the remote branches are. Pressing it fetches, and that fetch
    /// may ask for the password that a background one had to do without.
    fn last_look(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let model = self.model.read(cx);
        let repo = model.front()?.clone();
        let look = model.last_look(repo.read(cx).path())?.clone();
        let hint = cx.t("statusbar.fetchNow");
        let (label, title, colour) = match look.error {
            Some(error) => {
                (cx.t("statusbar.fetchFailed"), format!("{error}\n{hint}").into(), Some(tokens(cx).yellow))
            }
            None => {
                let time = dates::when_millis(look.at, cx);
                (texts(cx).with("statusbar.fetched", &[("time", &time)]).into(), hint, None)
            }
        };
        let icon = Some(IconName::Fetch);
        let what = Plain { id: "fetched", icon, label, title, colour, disabled: false };
        Some(self.button(what, move |_, window, cx| actions::fetch(&repo, window, cx), cx))
    }

    fn log(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let model = self.model.read(cx);
        let (log, is_open) = (model.log()?.clone(), model.is_log_open());
        let (icon, label, colour) = match log.failed {
            true => (IconName::Cross, cx.t("statusbar.lastFailed"), Some(tokens(cx).red)),
            false => (IconName::Terminal, cx.t("statusbar.output"), None),
        };
        let (icon, title) = (Some(icon), log.title);
        let what = Plain { id: "output", icon, label, title, colour, disabled: false };
        let model = self.model.clone();
        let toggle = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            model.update(cx, |model, cx| model.show_log(!is_open, cx));
        };
        Some(self.button(what, toggle, cx))
    }

    /// There is a new version. Pressing it downloads that and then asks.
    fn update(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let model = self.model.read(cx);
        let (version, downloading) = (model.update()?.latest.as_deref()?, model.downloading());
        let what = Plain {
            id: "update",
            icon: None,
            label: updates::button(version, downloading).text(&texts(cx)).into(),
            title: SharedString::default(),
            colour: Some(tokens(cx).accent),
            disabled: downloading.is_some(),
        };
        let model = self.model.clone();
        let install = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            model.update(cx, |model, cx| model.install_update(window, cx));
        };
        Some(self.button(what, install, cx))
    }
}

impl Render for StatusBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let model = self.model.read(cx);
        let version = model.about().map(|about| SharedString::from(format!("v{}", about.version)));
        let is_in_front = model.front().is_some();
        // What runs is told on a page too, where the repository is not seen.
        let state = model.active().filter(|repo| is_in_front || repo.read(cx).doing().is_some());
        let state = state.map(|repo| {
            let repo = repo.read(cx);
            match repo.doing() {
                Some((operation, waiting)) => {
                    let text = format!("{}…", operation.title().text(&texts(cx)));
                    let waiting = (!waiting.is_empty()).then(|| {
                        let titles = titles(&waiting, &texts(cx));
                        texts(cx).with("statusbar.waiting", &[("titles", &titles)])
                    });
                    let whole = [Some(text.clone()), waiting.clone()];
                    let whole = whole.into_iter().flatten().collect::<Vec<_>>().join(" ");
                    div()
                        .id("running")
                        .test_support()
                        .role(gpui::Role::Status)
                        .aria_label(whole)
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .text_color(tokens.fg)
                        .child(Spinner::new("spinner"))
                        .child(text)
                        .children(waiting.map(|text| div().text_color(tokens.fg_dim).child(text)))
                }
                None => {
                    let path = SharedString::from(repo.path().to_owned());
                    div()
                        .id("path")
                        .test_support()
                        .min_w_0()
                        .truncate()
                        .tooltip(tooltip(path.clone()))
                        .child(path)
                }
            }
        });
        let plain = |id, label, title| Plain { id, icon: None, label, title, colour: None, disabled: false };
        let keys = plain("shortcuts", cx.t("statusbar.shortcuts"), cx.t("shortcuts.title"));
        let title = cx.t("about.title");
        let about = plain("about", version.unwrap_or_else(|| title.clone()), title);
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .bg(tokens.bg_chrome)
            .border_t_1()
            .border_color(tokens.border)
            .text_size(tokens.text_sm)
            .text_color(tokens.fg_dim)
            .children(state)
            .child(div().flex_1())
            .children(self.last_look(cx))
            .children(self.log(cx))
            .child(self.button(keys, |_, window, cx| shortcuts::open(window, cx), cx))
            .children(self.update(cx))
            .child(self.button(about, |_, window, cx| about::open(window, cx), cx))
    }
}

/// All of what a command has printed, above the status bar.
pub struct OutputPanel {
    model: Entity<AppModel>,
    text: Entity<ReadText>,
    _changes: Subscription,
}

impl OutputPanel {
    pub fn new(model: &Entity<AppModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let label = words(|cx| cx.t("statusbar.output"));
        let mut this = Self {
            model: model.clone(),
            text: cx.new(|cx| ReadText::new(label, window, cx)),
            _changes: cx.observe_in(model, window, |this, _, window, cx| this.fill(window, cx)),
        };
        this.fill(window, cx);
        this
    }

    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(log) = self.model.read(cx).log() else { return };
        let output = Some(log.output.clone()).filter(|text| !text.is_empty());
        let output = output.unwrap_or_else(|| cx.t("statusbar.noOutput"));
        // What is selected stays selected while it is the same.
        if self.text.read(cx).text(cx) != output {
            self.text.update(cx, |text, cx| text.set_text(output, window, cx));
        }
        cx.notify();
    }
}

impl Render for OutputPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let Some(log) = self.model.read(cx).log().cloned() else { return div().id("output-panel") };
        let room = window.viewport_size();
        // As high as the text with its broken lines, up to a third of the
        // window. A letter is a little more than half as wide as it is high.
        let columns = (f32::from(room.width - px(28.)) / (f32::from(tokens.text_md) * 0.6)).max(1.);
        let text = self.text.read(cx).text(cx);
        let lines: f32 =
            text.trim_end().lines().map(|line| (line.chars().count() as f32 / columns).ceil().max(1.)).sum();
        let height = tokens.text_md * LINE_MONO * lines.max(1.) + px(22.);
        let close = self.model.clone();
        div()
            .id("output-panel")
            .role(gpui::Role::Region)
            .aria_label(cx.t("statusbar.output"))
            .flex_none()
            .flex()
            .flex_col()
            .max_h(room.height * 0.34)
            .border_t_1()
            .border_color(tokens.border)
            .bg(tokens.bg)
            .child(
                pane_head(cx)
                    .min_h(px(32.))
                    .child(pane_title(log.title, cx).when(log.failed, |this| this.text_color(tokens.red)))
                    .child(
                        IconButton::new("close", IconName::Cross, cx.t("common.close")).on_click(
                            move |_, _, cx| close.update(cx, |model, cx| model.show_log(false, cx)),
                        ),
                    ),
            )
            .child(div().h(height).min_h_0().child(self.text.clone()))
    }
}
