//! Clones a repository from its address.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, SharedString, Subscription, Window,
};
use gud_app::Event;

use crate::app::{actions, tell, tell_error, AppModel};
use crate::texts::{error_text, texts, words, Translate as _, Words};
use crate::theme::tokens;
use crate::ui::{Button, ButtonKind, FieldEvent, Icon, IconName, Live, Spinner, TextField};

/// Picking from the repositories of an account comes with the accounts.
const HOSTS: [&str; 5] = ["GitHub", "GitLab", "Bitbucket", "Azure DevOps", "Codeberg"];

/// The folder Git itself would pick: the last part of the address.
fn folder_for(url: &str) -> &str {
    let url = url.trim().trim_end_matches(['/', '\\']);
    let last = url.rsplit(['/', '\\', ':']).next().unwrap_or_default();
    last.strip_suffix(".git").filter(|name| !name.is_empty()).unwrap_or(last)
}

struct Job {
    id: String,
    line: Option<SharedString>,
    percent: Option<u8>,
}

pub struct ClonePanel {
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
        Self { url, parent, folder, job: None, error: None, _events: events }
    }

    fn hear(&mut self, event: &Event, cx: &mut Context<Self>) {
        let Event::CloneProgress { id, line, percent } = event else { return };
        if let Some(job) = self.job.as_mut().filter(|job| job.id == *id) {
            job.line = Some(line.clone().into());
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
                        this.error = Some(error_text(&error, cx));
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

    fn sources(&self, cx: &App) -> impl IntoElement {
        let tokens = tokens(cx);
        let source = |icon: IconName, name: &'static str, is_there: bool| {
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .px(px(11.))
                .py(px(8.))
                .rounded(tokens.radius_sm)
                .text_size(tokens.text_md)
                .map(|this| if is_there { this.bg(tokens.wash_selected) } else { this.opacity(0.45) })
                .child(Icon::new(icon).size(px(14.)).colour(tokens.fg_dim))
                .child(name)
        };
        div()
            .flex_none()
            .w(px(150.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .pr(px(12.))
            .border_r_1()
            .border_color(tokens.border)
            .child(source(IconName::Globe, "URL", true))
            .children(HOSTS.map(|host| source(IconName::Cloud, host, false)))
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
                    .child(div().min_w_0().truncate().child(line)),
            ),
        )
    }
}

impl Focusable for ClonePanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.url.focus_handle(cx)
    }
}

/// A field with its name above it.
fn labelled(label: SharedString, field: impl IntoElement, cx: &App) -> gpui::Div {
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
        let tokens = tokens(cx);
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
        let error = self.error.clone().map(|error| {
            let text = div()
                .id("error")
                .role(gpui::Role::Alert)
                .aria_label(error.clone())
                .flex_none()
                .max_h(px(140.))
                .overflow_y_scroll()
                .px(px(10.))
                .py(px(8.))
                .border_1()
                .border_color(tokens.line_danger)
                .rounded(tokens.radius_sm)
                .bg(tokens.wash_diff_del)
                .text_size(tokens.text_md)
                .text_color(tokens.red)
                .child(error);
            Live::assertive(text)
        });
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
            .child(div().flex_1().min_h_0().child(labelled(cx.t("repoDialog.url"), self.url.clone(), cx)))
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
