use gpui::{
    accesskit, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    ParentElement, Pixels, Role, StyleRefinement, Styled, Window,
};

/// Something that screen readers tell when it appears or gets another name,
/// wherever the user is. GPUI has no way to say so, and a role is not enough:
/// Windows is told only of elements that are marked.
pub struct Live<E> {
    element: E,
    live: accesskit::Live,
}

impl<E> Live<E> {
    /// Told once the screen reader is done with what it says.
    pub fn polite(element: E) -> Self {
        Self { element, live: accesskit::Live::Polite }
    }

    /// Told at once, for what went wrong.
    pub fn assertive(element: E) -> Self {
        Self { element, live: accesskit::Live::Assertive }
    }

    /// Not told, although it is in something that is.
    pub fn quiet(element: E) -> Self {
        Self { element, live: accesskit::Live::Off }
    }
}

#[cfg(test)]
impl<E: Element> Live<E> {
    /// What the accessibility tree is given.
    pub fn told(&self) -> Option<accesskit::Live> {
        let mut node = accesskit::Node::new(self.a11y_role()?);
        self.write_a11y_info(&mut node);
        node.live()
    }
}

impl<E: ParentElement> ParentElement for Live<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.element.extend(elements);
    }
}

impl<E: Styled> Styled for Live<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}

impl<E: Element> Element for Live<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.element.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.element.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element.prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element.paint(id, inspector, bounds, layout, prepaint, window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        self.element.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.element.write_a11y_info(node);
        node.set_live(self.live);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(prepaint, builder);
    }
}
