//! Keeps a failure inside one part of the window, as far as GPUI lets it.
//!
//! GPUI counts the updates that are running, and does what they ask for, such
//! as drawing, once the count is back at zero. A panic that leaves an update on
//! its way breaks the count for ever: the window would stay as it is and answer
//! nothing. So only what panics outside of any further update can be caught.
//! That is most of what `render` does. It is never what makes a view, because
//! `cx.new` is an update itself.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, prelude::*, App, Context, Empty, Entity, FocusHandle, Focusable, SharedString, Subscription, Task,
    Window,
};
use gud_app::problems::note;

use crate::alive;
use crate::app::AppModel;
use crate::fail;
use crate::problems::exit;
use crate::texts::Translate as _;
use crate::ui::{EmptyState, IconName};

type Make<V> = Rc<dyn Fn(&mut Window, &mut Context<V>) -> V>;

/// Shows a view, and in its place what went wrong when `render` fails. What
/// fails while the view is made, or its elements are laid out or painted, still
/// ends the program: GPUI cannot go on from there.
pub struct Guard<V> {
    make: Make<V>,
    view: Entity<V>,
    failure: Option<SharedString>,
    _changes: Subscription,
}

impl<V: Render> Guard<V> {
    /// `make` also runs when the user wants to try again. A panic in it is not
    /// caught.
    pub fn new(
        make: impl Fn(&mut Window, &mut Context<V>) -> V + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let make: Make<V> = Rc::new(make);
        cx.new(|cx| {
            let view = cx.new(|cx| make(window, cx));
            let changes = cx.observe(&view, |_, _, cx| cx.notify());
            Self { make, view, failure: None, _changes: changes }
        })
    }

    /// The one that is shown. After a failure another one takes its place.
    pub fn view(&self) -> &Entity<V> {
        &self.view
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let make = self.make.clone();
        self.view = cx.new(|cx| make(window, cx));
        self._changes = cx.observe(&self.view, |_, _, cx| cx.notify());
        self.failure = None;
        cx.notify();
    }
}

impl<V: Focusable> Focusable for Guard<V> {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.focus_handle(cx)
    }
}

/// What was said when it panicked. The place is in the list of problems.
fn reason(panic: &(dyn std::any::Any + Send)) -> SharedString {
    let text = panic.downcast_ref::<String>().cloned();
    text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned())).unwrap_or_default().into()
}

/// Whether GPUI still does what it is asked for, which a moment later shows.
fn still_works(cx: &mut App) -> Task<bool> {
    let works = Rc::new(Cell::new(false));
    let of = works.clone();
    cx.defer(move |_| of.set(true));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        works.get()
    })
}

/// The view may have panicked inside of an update of its own. An end that the
/// user sees is better than a window that is frozen.
fn end_if_stuck(cx: &mut App) {
    let works = still_works(cx);
    cx.spawn(async move |cx| {
        if !works.await {
            let reason = "the window cannot go on after a panic";
            note(reason);
            alive::failed(reason);
            cx.update(|cx| AppModel::get(cx).read(cx).bridge().core().shutdown());
            std::process::exit(exit::STUCK);
        }
    })
    .detach();
}

impl<V: Render> Render for Guard<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.failure.is_none() {
            // Caught inside of the update, so that the view is given back.
            let drawn = self.view.update(cx, |view, cx| {
                catch_unwind(AssertUnwindSafe(|| {
                    if fail::at("stuck") {
                        cx.new(|_| -> Empty { fail::panics() });
                    }
                    view.render(window, cx).into_any_element()
                }))
            });
            match drawn {
                Ok(element) => return element,
                Err(panic) => {
                    self.failure = Some(reason(&*panic));
                    end_if_stuck(cx);
                }
            }
        }
        let retry = cx.listener(|this, _, window, cx| this.retry(window, cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .child(
                EmptyState::new(IconName::Cross, cx.t("empty.panelFailed"))
                    .hint(self.failure.clone().unwrap_or_default())
                    .action("retry", cx.t("common.retry"), retry),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;

    use super::*;

    struct Part {
        breaks: Rc<Cell<bool>>,
    }

    impl Render for Part {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            assert!(!self.breaks.get(), "it broke");
            Empty
        }
    }

    #[gpui_kit::test]
    fn a_part_that_fails_can_be_made_again(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::texts::init(Some("en"), cx);
        });
        let breaks = Rc::new(Cell::new(false));
        let of = breaks.clone();
        let window = cx.add_window(|window, cx| {
            let guard = Guard::new(move |_, _| Part { breaks: of.clone() }, window, cx);
            Holder(guard)
        });
        let guard = window.read_with(cx, |holder, _| holder.0.clone()).unwrap();
        let failure = |cx: &mut TestAppContext| guard.read_with(cx, |guard, _| guard.failure.clone());
        cx.run_until_parked();
        assert_eq!(failure(cx), None);

        breaks.set(true);
        let view = guard.read_with(cx, |guard, _| guard.view.clone());
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(failure(cx).as_deref(), Some("it broke"));
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked(); // which would end this process

        breaks.set(false);
        window.update(cx, |_, window, cx| guard.update(cx, |guard, cx| guard.retry(window, cx))).unwrap();
        cx.run_until_parked();
        assert_eq!(failure(cx), None);
        assert_ne!(guard.read_with(cx, |guard, _| guard.view.entity_id()), view.entity_id());
    }

    /// The reason for the rules above. Should a new GPUI recover from this,
    /// making a view can be guarded too.
    #[gpui_kit::test]
    fn only_a_panic_outside_of_an_update_can_be_survived(cx: &mut TestAppContext) {
        let after = |cx: &mut TestAppContext, act: &dyn Fn(&mut App)| {
            let works = cx.update(|cx| {
                assert!(catch_unwind(AssertUnwindSafe(|| act(cx))).is_err());
                still_works(cx)
            });
            cx.executor().advance_clock(Duration::from_secs(2));
            cx.foreground_executor().block_test(works)
        };
        assert!(after(cx, &|_| panic!("in no update")));
        assert!(!after(cx, &|cx| drop(cx.new(|_| -> Empty { panic!("while it is made") }))));
    }

    struct Holder(Entity<Guard<Part>>);

    impl Render for Holder {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }
}
