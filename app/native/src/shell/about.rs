//! What this program is, and where to say something about it.

use gpui::{div, prelude::*, px, App, Context, FocusHandle, Window};
use gpui_base::{SelectableText, TestSupportExt as _};
use gud_ui_core::links;

use super::parts::simple_dialog;
use crate::app::{actions as act, AppModel};
use crate::overlay::actions;
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{Button, ButtonKind, Icon, IconName, Logo, Press};

struct About {
    close: FocusHandle,
}

pub fn open(window: &mut Window, cx: &mut App) {
    simple_dialog(cx.t("about.title"), |close| About { close }, |modal| modal.gap(px(16.)), window, cx);
}

/// A form on GitHub that is filled in already, for the user to check.
fn report(cx: &mut App) {
    let about = AppModel::get(cx).read(cx).about().cloned();
    let about = about.as_ref().map(|about| (about.version, about.system.as_str()));
    let url = links::bug_report(about, &gud_app::problems::recent_problems());
    act::open_web(Some(url), cx);
}

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let about = AppModel::get(cx).read(cx).about().cloned();
        let name = match &about {
            Some(about) => format!("GitGud {}", about.version),
            None => "GitGud".to_owned(),
        };
        let system = about.map(|about| about.system.clone()).unwrap_or_default();
        // For a report of a problem.
        let copied = |id, text: String, at| {
            SelectableText::new(id, text).document_order(at).selection_color(tokens.accent_selection)
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_none().rounded(tokens.radius_lg).bg(tokens.bg).child(Logo))
            .child(
                div()
                    .id("version")
                    .test_support()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(copied("name", name, 0)),
                    )
                    .child(
                        div()
                            .text_size(tokens.text_md)
                            .text_color(tokens.fg_dim)
                            .child(copied("system", system, 1)),
                    ),
            );
        let report_form = format!("{}/issues/new", links::PROJECT);
        let feature = links::FEATURE_REQUEST.split('?').next().unwrap_or_default().to_owned();
        let rows = [
            ("problem", IconName::Bug, cx.t("about.problem"), cx.t("about.problemHint"), report_form, ""),
            (
                "feature",
                IconName::Idea,
                cx.t("about.feature"),
                cx.t("about.featureHint"),
                feature,
                links::FEATURE_REQUEST,
            ),
            (
                "website",
                IconName::Globe,
                cx.t("about.website"),
                cx.t("about.websiteHint"),
                links::WEBSITE.to_owned(),
                links::WEBSITE,
            ),
            (
                "source",
                IconName::Code,
                cx.t("about.source"),
                cx.t("about.sourceHint"),
                links::PROJECT.to_owned(),
                links::PROJECT,
            ),
        ];
        let rows = rows.map(|(id, icon, label, hint, title, url)| {
            let mut press = Press::new(id, label.clone());
            press.tooltip = Some(title.into());
            press.on_click = Some(Box::new(move |_, _, cx| match url {
                "" => report(cx),
                url => act::open_web(Some(url.to_owned()), cx),
            }));
            let text = div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(div().font_weight(gpui::FontWeight::BOLD).child(label))
                .child(div().text_size(tokens.text_md).text_color(tokens.fg_dim).child(hint));
            press
                .element(1., tokens.radius_sm)
                .w_full()
                .gap(px(12.))
                .px(px(12.))
                .py(px(9.))
                .bg(tokens.btn_bg)
                .border_1()
                .border_color(tokens.border)
                .rounded(tokens.radius_sm)
                .hover(|style| style.bg(tokens.btn_bg_hover).border_color(tokens.accent))
                .child(Icon::new(icon).size(px(18.)).colour(tokens.accent))
                .child(text)
        });
        let close = Button::new("close", cx.t("common.close"))
            .kind(ButtonKind::Ghost)
            .track_focus(&self.close)
            .on_click(super::parts::close_top);
        let foot = actions()
            .items_center()
            .justify_between()
            .child(div().text_color(tokens.fg_dim).child(cx.t("about.license")))
            .child(close);
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(head)
            .child(div().flex().flex_col().gap(px(6.)).children(rows))
            .child(foot)
    }
}
