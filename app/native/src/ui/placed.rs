use gpui::{
    point, prelude::*, px, AnyElement, App, Bounds, Display, Element, ElementId, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Point, Position, Size, Style, Window,
};

/// What floats stays this far from the edges of the window.
pub const MARGIN: Pixels = px(8.);

type Place = Box<dyn FnOnce(Size<Pixels>, Size<Pixels>) -> Point<Pixels>>;

/// Puts an element somewhere in the window. Where is asked for once its size
/// is known: `place` is told that and the size of the window.
pub fn placed(
    child: impl IntoElement,
    place: impl FnOnce(Size<Pixels>, Size<Pixels>) -> Point<Pixels> + 'static,
) -> Placed {
    Placed { child: child.into_any_element(), place: Some(Box::new(place)) }
}

/// Moves something up until its lower end is in the window, but its upper end
/// stays there in any case.
pub fn fit(top: Pixels, height: Pixels, window: Pixels) -> Pixels {
    top.min(window - MARGIN - height).max(MARGIN)
}

pub struct Placed {
    child: AnyElement,
    place: Option<Place>,
}

impl Element for Placed {
    type RequestLayoutState = LayoutId;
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
    ) -> (LayoutId, LayoutId) {
        let child = self.child.request_layout(window, cx);
        let style = Style { position: Position::Absolute, display: Display::Flex, ..Style::default() };
        (window.request_layout(style, [child], cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = window.layout_bounds(*child);
        let target = match self.place.take() {
            Some(place) => place(now.size, window.viewport_size()),
            None => now.origin,
        };
        let offset = point(target.x.round() - now.origin.x, target.y.round() - now.origin.y);
        window.with_element_offset(offset, |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_higher_than_the_window_begins_in_it() {
        assert_eq!(fit(px(100.), px(200.), px(700.)), px(100.));
        assert_eq!(fit(px(600.), px(200.), px(700.)), px(492.));
        assert_eq!(fit(px(600.), px(900.), px(700.)), MARGIN);
        assert_eq!(fit(px(2.), px(900.), px(700.)), MARGIN);
    }
}
