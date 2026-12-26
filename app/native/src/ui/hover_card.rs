use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    canvas, deferred, div, point, prelude::*, px, AnyElement, App, Bounds, ElementId, Pixels, Task, Window,
};

use super::placed::{fit, placed, MARGIN};
use crate::overlay::layer;
use crate::theme::tokens;

const DELAY: Duration = Duration::from_millis(300);

type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// A card with details beside a row, a moment after the mouse came to it.
/// The mouse cannot reach it, and it goes when the row is pressed or scrolled.
pub struct HoverCard {
    id: ElementId,
    build: Build,
    width: Pixels,
    always: bool,
}

#[derive(Default)]
struct Hovering {
    timer: Option<Task<()>>,
    shown: bool,
}

impl Hovering {
    fn wait(&mut self, cx: &mut Context<Self>) {
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DELAY).await;
            // Its row may be gone.
            let _ = this.update(cx, |this, cx| {
                this.shown = true;
                cx.notify();
            });
        }));
    }

    fn hide(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        if std::mem::take(&mut self.shown) {
            cx.notify();
        }
    }
}

impl HoverCard {
    /// `id` is that of the row or one that belongs to it. What `build` makes
    /// stands in a column.
    pub fn new(
        id: impl Into<ElementId>,
        build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self { id: id.into(), build: Rc::new(build), width: px(320.), always: false }
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// Without a mouse, for the gallery.
    pub fn always(mut self) -> Self {
        self.always = true;
        self
    }

    /// Gives the card to its row.
    pub fn on<E>(self, row: E, window: &mut Window, cx: &mut App) -> E
    where
        E: StatefulInteractiveElement + ParentElement + Styled,
    {
        let key = ElementId::from((self.id, "card"));
        let state = window.use_keyed_state(key, cx, |_, _| Hovering::default());
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measure = {
            let bounds = bounds.clone();
            canvas(move |here, _, _| bounds.set(here), |_, (), _, _| ()).absolute().inset_0()
        };
        let shown = self.always || state.read(cx).shown;
        let card = shown.then(|| {
            let content = (self.build)(window, cx);
            card(content, self.width, bounds, cx)
        });
        let hide = |state: &gpui::Entity<Hovering>| {
            let state = state.clone();
            move |cx: &mut App| state.update(cx, Hovering::hide)
        };
        let (left, pressed, scrolled) = (hide(&state), hide(&state), hide(&state));
        row.relative()
            .on_hover(move |over, _, cx| match over {
                true => state.update(cx, Hovering::wait),
                false => left(cx),
            })
            .on_any_mouse_down(move |_, _, cx| pressed(cx))
            .on_scroll(move |_, _, cx| scrolled(cx))
            .child(measure)
            .children(card)
    }
}

fn card(content: AnyElement, width: Pixels, row: Rc<Cell<Bounds<Pixels>>>, cx: &App) -> impl IntoElement {
    let tokens = tokens(cx);
    let card = super::text(cx)
        .w(width)
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(12.))
        .py(px(10.))
        .bg(tokens.bg_alt)
        .border_1()
        .border_color(tokens.border)
        .rounded(tokens.radius_md)
        .shadow(tokens.shadow_menu.boxes())
        .text_size(tokens.text_sm)
        .child(content);
    let beside = move |size: gpui::Size<Pixels>, window: gpui::Size<Pixels>| {
        let row = row.get();
        let right = row.right() + MARGIN;
        let left = if right + size.width > window.width - MARGIN {
            (row.left() - MARGIN - size.width).max(MARGIN)
        } else {
            right
        };
        point(left, fit(row.top(), size.height, window.height))
    };
    deferred(div().absolute().top_0().left_0().child(placed(card, beside))).with_priority(layer::HOVER_CARD)
}
