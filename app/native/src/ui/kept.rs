//! Views that are not drawn again while nothing in them changes.

use gpui::{div, prelude::*, AnyElement, Entity, Render, StyleRefinement, Window};

/// A view whose last picture is used again when nothing in it has changed. GPUI
/// takes over what can be seen then, but not what a screen reader is told, so
/// for one that listens everything is drawn anew.
pub fn kept<V: Render>(view: &Entity<V>, place: StyleRefinement, window: &Window) -> AnyElement {
    let view = view.clone();
    if !window.is_a11y_active() {
        return view.cached(place).into_any_element();
    }
    // Its size does not depend on what is in it here either.
    let mut around = div();
    *around.style() = place;
    around.relative().child(div().absolute().inset_0().child(view)).into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{px, size, Context, IntoElement, TestAppContext, VisualTestContext};

    use super::*;

    struct Counted(Rc<Cell<usize>>);

    impl Render for Counted {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            div().size_full()
        }
    }

    struct Around(Entity<Counted>);

    impl Render for Around {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(kept(&self.0, StyleRefinement::default().size_full(), window))
        }
    }

    #[gpui::test]
    fn only_for_a_screen_reader_it_is_drawn_again(cx: &mut TestAppContext) {
        let drawn = Rc::new(Cell::new(0));
        let count = drawn.clone();
        let window = cx.open_window(size(px(100.), px(100.)), |_, cx| Around(cx.new(|_| Counted(count))));
        let again = |cx: &mut TestAppContext| {
            let before = drawn.get();
            window.update(cx, |_, _, cx| cx.notify()).unwrap();
            cx.run_until_parked();
            drawn.get() - before
        };
        again(cx);
        assert_eq!(again(cx), 0);
        VisualTestContext::from_window(window.into(), cx).simulate_accessibility_activation();
        assert_eq!(again(cx), 1);
    }
}
