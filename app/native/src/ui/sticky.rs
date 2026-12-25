//! Something that stays in view while what belongs to it is, as with `position:
//! sticky` on a web page.

use gpui::{
    point, px, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Style, Window,
};

use super::in_sight;

/// The head lies above the body. Scrolled out at the top it stays there, so far
/// below the edge, until the end of the body takes it along. It covers the body
/// then, and needs a ground of its own.
pub struct Sticky {
    head: AnyElement,
    body: AnyElement,
    top: Pixels,
}

impl Sticky {
    pub fn new(head: impl IntoElement, body: impl IntoElement) -> Self {
        Self { head: head.into_any_element(), body: body.into_any_element(), top: px(0.) }
    }

    /// Below the edge there is something else that stays, such as the heading
    /// of a section.
    pub fn top(mut self, top: Pixels) -> Self {
        self.top = top;
        self
    }
}

impl Element for Sticky {
    type RequestLayoutState = [LayoutId; 2];
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let parts = [self.head.request_layout(window, cx), self.body.request_layout(window, cx)];
        let mut style = Style { display: gpui::Display::Flex, ..Style::default() };
        style.flex_direction = gpui::FlexDirection::Column;
        style.size.width = gpui::relative(1.).into();
        (window.request_layout(style, parts, cx), parts)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        parts: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let [head, body] = parts.map(|part| window.layout_bounds(part));
        let edge = window.content_mask().bounds.top() + self.top;
        let down = (edge - head.top()).min(bounds.bottom() - head.bottom()).max(px(0.));
        // The head comes last, so that the mouse meets it first.
        self.body.prepaint(window, cx);
        in_sight::covers(body, head.size.height, cx);
        window.with_element_offset(point(px(0.), down), |window| self.head.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.body.paint(window, cx);
        self.head.paint(window, cx);
    }
}
