use std::cell::Cell;
use std::rc::{Rc, Weak};

use gpui::{canvas, div, prelude::*, Bounds, Pixels};

/// Knows where something was drawn, for a menu that opens below it.
#[derive(Clone, Default)]
pub struct Anchor(Rc<Cell<Bounds<Pixels>>>);

impl Anchor {
    /// Goes around what opens the menu.
    pub fn around(&self, child: impl IntoElement) -> impl IntoElement {
        div().relative().flex_none().flex().child(self.within()).child(child)
    }

    /// Goes into an element that is `relative` or `absolute`, to know where that is.
    pub fn within(&self) -> impl IntoElement + use<> {
        let seen = self.0.clone();
        canvas(move |here, _, _| seen.set(here), |_, (), _, _| ()).absolute().inset_0()
    }

    /// For somebody who does not keep it.
    pub(super) fn weak(&self) -> Weak<Cell<Bounds<Pixels>>> {
        Rc::downgrade(&self.0)
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.get()
    }
}
