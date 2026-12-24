use std::cell::Cell;
use std::rc::Rc;

use gpui::{canvas, div, prelude::*, Bounds, Pixels};

/// Knows where something was drawn, for a menu that opens below it.
#[derive(Clone, Default)]
pub struct Anchor(Rc<Cell<Bounds<Pixels>>>);

impl Anchor {
    /// Goes around what opens the menu.
    pub fn around(&self, child: impl IntoElement) -> impl IntoElement {
        let seen = self.0.clone();
        let look = canvas(move |here, _, _| seen.set(here), |_, (), _, _| ()).absolute().inset_0();
        div().relative().flex_none().flex().child(look).child(child)
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.get()
    }
}
