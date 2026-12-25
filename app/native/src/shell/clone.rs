//! Clones a repository, from its address or from an account.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, SharedString, Subscription, Window,
};
use gud_app::Event;
use gud_ui_core::Save;

use super::account_repos::{AccountEvent, AccountRepos};
use crate::accounts::Service;
use crate::app::{actions, tell, tell_error, AppModel};
use crate::memory;
use crate::overlay::error_box;
use crate::texts::{texts, words, Translate as _, Words};
use crate::theme::tokens;
use crate::ui::{
    one_line, paragraph, Button, ButtonKind, FieldEvent, Icon, IconName, Press, Spinner, TextField,
};

/// Where the last clone came from: "url" or the id of a host.
const SOURCE: &str = "gg.clone.source";

/// The folder Git itself would pick: the last part of the address.
fn folder_for(url: &str) -> &str {
    let url = url.trim().trim_end_matches(['/', '\\']);
    let last = url.rsplit(['/', '\\', ':']).next().unwrap_or_default();
    last.strip_suffix(".git").filter(|name| !name.is_empty()).unwrap_or(last)
}

/// The place used last. None for an address.
fn source(cx: &App) -> Option<Service> {
    let saved = memory::get(SOURCE, cx)?;
    Service::HOSTS.into_iter().find(|host| Some(host.id()) == saved.as_str())
}

pub(crate) fn set_source(host: Option<Service>, cx: &mut App) {
    memory::set(Save { key: SOURCE.into(), value: host.map_or("url", Service::id).into() }, cx);
}

struct Job {
    id: String,
    line: Option<SharedString>,
    percent: Option<u8>,
}

pub struct ClonePanel {
    source: Option<Service>,
    repos: Option<Entity<AccountRepos>>,
    picks: Option<Subscription>,
    /// Of the button for the source.
    chosen: FocusHandle,
    url: Entity<TextField>,
    parent: Entity<TextField>,
    folder: Entity<TextField>,
    job: Option<Job>,
    error: Option<SharedString>,
    _events: Vec<Subscription>,
}

impl ClonePanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let (url, parent, folder) = {
            let core = model.read(cx).bridge().core().clone();
            let url = words(|cx| cx.t("repoDialog.url"));
            let parent = words(|cx| cx.t("repoDialog.parent"));
            let folder = words(|cx| cx.t("repoDialog.folder"));
            let mut field = |label: Words, value: String, hint: &'static str| {
                cx.new(|cx| {
                    let field = TextField::new(label, window, cx).placeholder(hint, window, cx);
                    field.set_text(value, window, cx);
                    field
                })
            };
            (
                field(url, String::new(), "https://github.com/owner/repo.git"),
                field(parent, core.clone_dir().unwrap_or_default(), ""),
                field(folder, String::new(), ""),
            )
        };
        let mut events = vec![
            cx.subscribe_in(&url, window, |this, url, event, window, cx| {
                if *event == FieldEvent::Change {
                    let name = folder_for(&url.read(cx).text(cx)).to_owned();
                    this.folder.update(cx, |folder, cx| folder.set_text(name, window, cx));
                }
            }),
            cx.subscribe(&model, |this, _, event, cx| this.hear(event, cx)),
        ];
        for field in [&url, &parent, &folder] {
            events.push(cx.subscribe_in(field, window, |this, _, event, _, cx| match event {
                FieldEvent::Submit => this.clone(cx),
                FieldEvent::Change => cx.notify(),
            }));
        }
        let mut this = Self {
            source: source(cx),
            repos: None,
            picks: None,
            chosen: cx.focus_handle(),
            url,
            parent,
            folder,
            job: None,
            error: None,
            _events: events,
        };
        this.look(window, cx);
        this
    }

    /// Shows what there is at the source.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.chosen.clone();
        let repos = self.source.map(|host| cx.new(|cx| AccountRepos::new(host, before, window, cx)));
        self.picks = repos.as_ref().map(|repos| {
            cx.subscribe_in(repos, window, |this, _, event, window, cx| match event {
                AccountEvent::Picked(url) => this.pick(url, window, cx),
                AccountEvent::Submit => this.clone(cx),
            })
        });
        self.repos = repos;
    }

    fn choose(&mut self, source: Option<Service>, window: &mut Window, cx: &mut Context<Self>) {
        if source == self.source || self.job.is_some() {
            return;
        }
        set_source(source, cx);
        (self.source, self.error) = (source, None);
        self.pick("", window, cx);
        self.look(window, cx);
        self.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn pick(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.url.update(cx, |field, cx| field.set_text(url.to_owned(), window, cx));
        let folder = folder_for(url).to_owned();
        self.folder.update(cx, |field, cx| field.set_text(folder, window, cx));
        cx.notify();
    }

    fn hear(&mut self, event: &Event, cx: &mut Context<Self>) {
        let Event::CloneProgress { id, line, percent } = event else { return };
        if let Some(job) = self.job.as_mut().filter(|job| job.id == *id) {
            job.line = Some(one_line(line));
            job.percent = *percent;
            cx.notify();
        }
    }

    fn texts(&self, cx: &App) -> Option<[String; 3]> {
        let text = |field: &Entity<TextField>| {
            Some(field.read(cx).text(cx).trim().to_owned()).filter(|text| !text.is_empty())
        };
        Some([text(&self.url)?, text(&self.parent)?, text(&self.folder)?])
    }

    fn set_job(&mut self, job: Option<Job>, cx: &mut Context<Self>) {
        for field in [&self.url, &self.parent, &self.folder] {
            field.update(cx, |field, cx| field.set_disabled(job.is_some(), cx));
        }
        if let Some(repos) = &self.repos {
            repos.update(cx, |repos, cx| repos.set_disabled(job.is_some(), cx));
        }
        self.job = job;
        cx.notify();
    }

    fn clone(&mut self, cx: &mut Context<Self>) {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let Some([url, parent, folder]) = self.texts(cx).filter(|_| self.job.is_none()) else { return };
        let id = format!("clone-{}", NUMBER.fetch_add(1, Ordering::Relaxed));
        self.set_job(Some(Job { id: id.clone(), line: None, percent: None }), cx);
        self.error = None;
        let model = AppModel::get(cx);
        let profile = model.read(cx).ticket();
        let name = folder.clone();
        let cloned = model.read(cx).clone_repo(id, url, parent, folder);
        // Goes on when the dialog is closed: the repository opens all the same.
        // In another profile it does not, but waits among the recent ones of
        // its own. How it ended is told in any case.
        cx.spawn(async move |this, cx| {
            let cloned = cloned.await;
            let _ = this.update(cx, |this, cx| this.set_job(None, cx));
            // Whether it is still the same profile, when another one comes.
            model.update(cx, |model, _| model.switched()).await;
            cx.update(|cx| match cloned {
                Ok(path) => {
                    tell(texts(cx).with("repoDialog.cloned", &[("name", &name)]), cx);
                    if profile.holds() {
                        model.update(cx, |model, cx| model.open(&path, cx));
                    }
                }
                Err(error) => {
                    let shown = this.update(cx, |this, cx| {
                        this.error = Some(error.clone().into());
                        cx.notify();
                    });
                    if shown.is_err() {
                        tell_error(error, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        let Some(job) = &self.job else { return };
        let core = AppModel::get(cx).read(cx).bridge().core().clone();
        if let Err(error) = core.cancel_clone(job.id.clone()) {
            tell_error(error, cx);
        }
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = actions::pick_folder(cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| match picked {
                Ok(Some(path)) => this.parent.update(cx, |field, cx| field.set_text(path, window, cx)),
                Ok(None) => {}
                Err(error) => tell_error(error, cx),
            });
        })
        .detach();
    }

    fn sources(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let all = std::iter::once(None).chain(Service::HOSTS.map(Some));
        let sources: Vec<_> = all
            .map(|source| {
                let (id, name) = source.map_or(("url", "URL"), |host| (host.id(), host.name()));
                let is_chosen = source == self.source;
                let mut press = Press::new(id, name);
                press.disabled = self.job.is_some();
                press.focus = is_chosen.then(|| self.chosen.clone());
                press.on_click =
                    Some(Box::new(cx.listener(move |this, _, window, cx| this.choose(source, window, cx))));
                let icon = if source.is_some() { IconName::Cloud } else { IconName::Globe };
                press
                    .element(1., tokens.radius_sm)
                    .aria_selected(is_chosen)
                    .w_full()
                    .gap(px(9.))
                    .px(px(11.))
                    .py(px(8.))
                    .rounded(tokens.radius_sm)
                    .text_size(tokens.text_md)
                    .map(|this| match is_chosen {
                        true => this.bg(tokens.wash_selected),
                        false => this.hover(|style| style.bg(tokens.wash_row)),
                    })
                    .child(Icon::new(icon).size(px(14.)).colour(tokens.fg_dim))
                    .child(name)
            })
            .collect();
        div()
            .id("sources")
            .role(gpui::Role::Navigation)
            .aria_label(cx.t("repoDialog.source"))
            .flex_none()
            .w(px(150.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .pr(px(12.))
            .border_r_1()
            .border_color(tokens.border)
            .children(sources)
    }

    fn progress(&self, cx: &App) -> Option<impl IntoElement> {
        let job = self.job.as_ref()?;
        let tokens = tokens(cx);
        let line = job.line.clone().unwrap_or_else(|| cx.t("repoDialog.cloning"));
        let part = f32::from(job.percent.unwrap_or(0)) / 100.;
        let bar = div()
            .w_full()
            .h(px(6.))
            .rounded(px(3.))
            .overflow_hidden()
            .bg(tokens.bg_raised)
            .child(div().h_full().w(gpui::relative(part)).bg(tokens.accent));
        Some(
            div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(bar).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(tokens.text_sm)
                    .text_color(tokens.fg_dim)
                    .children(job.percent.is_none().then(|| Spinner::new("working")))
                    .child(paragraph(line).min_w_0().truncate()),
            ),
        )
    }
}

impl Focusable for ClonePanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.source.is_none() {
            self.url.focus_handle(cx)
        } else {
            self.chosen.clone()
        }
    }
}

/// A field with its name above it.
pub(super) fn labelled(label: SharedString, field: impl IntoElement, cx: &App) -> gpui::Div {
    let tokens = tokens(cx);
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .text_size(tokens.text_md)
        .text_color(tokens.fg_dim)
        .child(label)
        .child(field)
}

impl Render for ClonePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_running = self.job.is_some();
        let browse = Button::new("browse", cx.t("common.browse"))
            .disabled(is_running)
            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx)));
        let parent =
            div().flex().gap(px(6.)).child(div().flex_1().min_w_0().child(self.parent.clone())).child(browse);
        let target = div()
            .flex_none()
            .flex()
            .gap(px(12.))
            .child(labelled(cx.t("repoDialog.parent"), parent, cx).flex_basis(gpui::relative(0.65)))
            .child(labelled(cx.t("repoDialog.folder"), self.folder.clone(), cx).flex_1());
        let error = self.error.clone().map(|error| div().flex_none().child(error_box(error, cx)));
        let button = if is_running {
            Button::new("cancel", cx.t("common.cancel"))
                .kind(ButtonKind::Danger)
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
        } else {
            Button::new("start", cx.t("repoDialog.cloneAction"))
                .kind(ButtonKind::Primary)
                .disabled(self.texts(cx).is_none())
                .on_click(cx.listener(|this, _, _, cx| this.clone(cx)))
        };
        let main = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex_1().min_h_0().map(|this| match &self.repos {
                Some(repos) => this.child(repos.clone()),
                None => this.child(labelled(cx.t("repoDialog.url"), self.url.clone(), cx)),
            }))
            .child(target)
            .children(error)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
                    .min_h(px(30.))
                    .children(self.progress(cx))
                    .child(button),
            );
        div().size_full().flex().gap(px(16.)).child(self.sources(cx)).child(main)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_the_one_git_would_pick() {
        for (url, folder) in [
            ("https://github.com/owner/repo.git", "repo"),
            ("https://github.com/owner/repo/", "repo"),
            ("git@host:repo.git ", "repo"),
            ("C:\\x\\bare.git\\", "bare"),
            ("", ""),
        ] {
            assert_eq!(folder_for(url), folder, "{url}");
        }
    }
}
