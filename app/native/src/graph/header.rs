//! The names of the columns.

use gpui::{div, prelude::*, px, Context, IntoElement, Pixels, Window};
use gud_graph::geometry::Columns;

use super::{Frame, GraphView};
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::spaced;

/// Its height with the line below it, as it comes out in a browser: that rounds
/// the parts of a letter above and below its line to whole pixels.
pub fn height(window: &Window) -> Pixels {
    let scale = window.scale_factor();
    let letters = (11. * scale * 1.079).round() + (11. * scale * 0.251).round();
    px(letters / scale + 12. + scale.floor().max(1.) / scale)
}

pub struct Header {
    saved: Option<Columns>,
}

impl Header {
    pub fn new(_: &mut Context<GraphView>) -> Self {
        Self { saved: None }
    }

    /// The widths the user has chosen.
    pub fn saved(&self) -> Option<Columns> {
        self.saved
    }
}

impl GraphView {
    pub(super) fn header(
        &mut self,
        frame: &Frame,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tokens = tokens(cx);
        let Columns { refs, band } = frame.columns();
        let cell = |label, cx: &Context<Self>| {
            div().h_full().flex().items_center().px(px(8.)).child(spaced(label, cx))
        };
        div()
            .id("columns")
            .relative()
            .flex()
            .w(width)
            .h(height(window))
            .bg(tokens.bg_alt)
            .border_b_1()
            .border_color(tokens.border)
            .text_color(tokens.fg_dim)
            .overflow_hidden()
            .child(cell(cx.t("tabs.commits.colBranchTag"), cx).flex_none().w(px(refs as f32)))
            .child(
                cell(cx.t("tabs.commits.colGraph"), cx)
                    .flex_none()
                    .w(px(band as f32))
                    .border_l_1()
                    .border_color(tokens.border),
            )
            .child(
                cell(cx.t("tabs.commits.colMessage"), cx)
                    .flex_1()
                    .min_w_0()
                    .border_l_1()
                    .border_color(tokens.border),
            )
    }
}
