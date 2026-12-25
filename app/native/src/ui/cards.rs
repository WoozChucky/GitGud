//! What stands on the cards beside the rows of issues and pull requests.

use gpui::{
    canvas, div, linear_color_stop, linear_gradient, prelude::*, px, relative, AnyElement, App, ElementId,
    Entity, Role, SharedString, Window,
};
use gpui_base::TestSupportExt as _;
use gud_integrations::time::epoch;
use gud_integrations::{Label, UserRef};

use super::{one_line, Avatar, Chip, Markdown};
use crate::dates;
use crate::texts::Translate as _;
use crate::theme::tokens;

/// The first line: what it is about, and its number or key.
pub fn card_head(title: &str, number: Option<SharedString>, cx: &App) -> impl IntoElement {
    let tokens = tokens(cx);
    div()
        .flex()
        .items_baseline()
        .gap(px(6.))
        .font_weight(tokens.semibold)
        .child(div().flex_1().min_w_0().truncate().child(one_line(title)))
        .children(number.map(|number| div().flex_none().text_color(tokens.fg_faint).child(number)))
}

pub fn card_user(user: Option<&UserRef>, cx: &App) -> impl IntoElement {
    let name = user.map(|user| one_line(&user.login)).filter(|name| !name.is_empty());
    let nobody = UserRef { login: String::new(), avatar_url: None };
    card_line(cx).child(Avatar::of_user(user.unwrap_or(&nobody), 20.)).child(
        div()
            .min_w_0()
            .truncate()
            .text_color(tokens(cx).fg_soft)
            .child(name.unwrap_or_else(|| cx.t("tooltip.unassigned"))),
    )
}

pub fn card_value(label: SharedString, value: impl IntoElement, cx: &App) -> impl IntoElement {
    let tokens = tokens(cx);
    card_line(cx)
        .child(div().flex_none().min_w(px(56.)).text_color(tokens.fg_faint).child(label))
        .child(div().min_w_0().truncate().text_color(tokens.fg_soft).child(value))
}

/// None without labels.
pub fn card_labels(labels: &[Label], cx: &App) -> Option<impl IntoElement> {
    let tokens = tokens(cx);
    (!labels.is_empty()).then(|| {
        let label = div().flex_none().min_w(px(56.)).text_color(tokens.fg_faint);
        card_line(cx)
            .items_start()
            .child(label.child(cx.t("tooltip.labels")))
            .child(div().min_w_0().flex().flex_wrap().gap(px(4.)).children(label_chips(labels)))
    })
}

/// A server can send any number; nobody looks at more.
pub fn label_chips(labels: &[Label]) -> Vec<Chip> {
    const MOST: usize = 50;
    labels.iter().take(MOST).map(|label| Chip::label(&label.name, Some(&label.color))).collect()
}

fn card_line(cx: &App) -> gpui::Div {
    div().flex().items_center().gap(px(6.)).min_w_0().text_color(tokens(cx).fg_dim)
}

/// The time a server has sent, such as `2h ago`. What is no time is shown as it
/// is.
pub fn time_ago(time: &str, cx: &App) -> SharedString {
    epoch(time).map_or_else(|| one_line(time), |seconds| dates::when(seconds, cx))
}

/// The same with its day, as there is room for it on a card.
pub fn day_and_time_ago(time: &str, cx: &App) -> SharedString {
    let Some(seconds) = epoch(time) else { return one_line(time) };
    let (day, ago) = (dates::date(seconds), dates::when(seconds, cx));
    // Long ago is the date anyway.
    if ago.starts_with(&day) {
        ago
    } else {
        format!("{day} ({ago})").into()
    }
}

/// What an issue or a pull request is about, at a glance. A long description
/// fades out at the end. For a [`super::HoverCard`] with [`Self::WIDTH`].
#[derive(IntoElement)]
pub struct DetailCard {
    pub title: SharedString,
    pub number: SharedString,
    /// What is told about it at the right, with what each is.
    pub facts: Vec<(SharedString, AnyElement)>,
    /// None when nothing was written.
    pub body: Option<Entity<Markdown>>,
}

impl DetailCard {
    pub const WIDTH: gpui::Pixels = px(560.);

    /// `text` as the body of a card with this id.
    pub fn body(id: SharedString, text: &str, window: &mut Window, cx: &mut App) -> Option<Entity<Markdown>> {
        let make = |text, cx: &mut Context<Markdown>| {
            let size = tokens(cx).text_md;
            Markdown::new(text, gud_markdown::Breaks::Kept, cx).sized(size, 1.55, cx).still()
        };
        (!text.trim().is_empty())
            .then(|| Markdown::kept((ElementId::from(id), "body"), text, window, cx, make))
    }
}

impl RenderOnce for DetailCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const FADE: gpui::Pixels = px(56.);
        let tokens = tokens(cx);
        let most = px(420.).min(window.viewport_size().height - px(140.));
        let ground = tokens.bg_alt;
        let body = match self.body {
            Some(body) => {
                let text = body.clone();
                let fade = canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        if text.read(cx).height() <= most {
                            return;
                        }
                        let from = linear_color_stop(ground.opacity(0.), 0.);
                        let fade = linear_gradient(180., from, linear_color_stop(ground, 1.));
                        window.paint_quad(gpui::fill(bounds, fade));
                    },
                );
                let fade = fade.absolute().left_0().right_0().bottom_0().h(FADE);
                div().relative().max_h(most).overflow_hidden().child(body).child(fade)
            }
            None => div().text_color(tokens.fg_dim).child(cx.t("tabs.issues.noDescription")),
        };
        let facts = self.facts.into_iter().map(|(label, value)| {
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().text_size(tokens.text_sm).text_color(tokens.fg_faint).child(capital(&label)))
                .child(div().min_w_0().flex().flex_wrap().gap(px(4.)).text_color(tokens.fg_soft).child(value))
        });
        let title = div()
            .flex()
            .gap(px(4.))
            .text_size(px(15.))
            .font_weight(tokens.semibold)
            .line_height(relative(1.4))
            .child(div().flex_none().text_color(tokens.fg_dim).child(self.number))
            .child(div().flex_1().min_w_0().line_clamp(4).child(one_line(&self.title)));
        div()
            .id("detail-card")
            .test_support()
            .role(Role::Tooltip)
            .aria_label(one_line(&self.title))
            .flex()
            .flex_col()
            .gap(px(12.))
            // The card has less room at its edges for others.
            .px(px(6.))
            .py(px(6.))
            .text_size(tokens.text_md)
            .child(title)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(20.))
                    .child(div().flex_1().min_w_0().child(body))
                    .child(div().flex_none().w(px(150.)).flex().flex_col().gap(px(10.)).children(facts)),
            )
    }
}

/// With its first letter large.
pub fn capital(text: &str) -> SharedString {
    let mut letters = text.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect::<String>().into()
}
