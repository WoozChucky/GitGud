//! With which width something measures itself.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{px, AvailableSpace, Bounds, Pixels, Size};

/// The widths the room for something was measured with, until it is drawn. Its
/// bounds then end where a pixel of the screen does, which can be a little
/// beside. Whoever asks with their width what was measured with the other gets
/// other heights, or guesses that never become better.
#[derive(Clone, Default)]
pub struct Widths(Rc<RefCell<Vec<Pixels>>>);

impl Widths {
    /// For [`gpui::Window::request_measured_layout`].
    pub fn asked(&self, known: Size<Option<Pixels>>, available: Size<AvailableSpace>) -> Pixels {
        let width = known.width.unwrap_or(match available.width {
            AvailableSpace::Definite(width) => width,
            AvailableSpace::MinContent => px(0.),
            AvailableSpace::MaxContent => px(720.),
        });
        self.0.borrow_mut().push(width);
        width
    }

    /// The one that these bounds come from.
    pub fn of(&self, bounds: Bounds<Pixels>) -> Pixels {
        let beside = |width: &Pixels| (*width - bounds.size.width).abs();
        let nearest = self.0.borrow().iter().copied().min_by_key(beside);
        nearest.filter(|width| beside(width) <= px(1.)).unwrap_or(bounds.size.width)
    }
}
