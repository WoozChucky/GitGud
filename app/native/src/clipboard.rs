//! Puts text on the clipboard and knows whether it got there. GPUI does it
//! without saying, and another program can have the clipboard open at any time.
//!
//! It goes through GPUI all the same: a test has a clipboard of its own there,
//! and never touches that of whoever runs it.

use std::time::Duration;

use gpui::{App, ClipboardItem};

use crate::app::tell_error;
use crate::texts::Translate as _;

/// Others have it open for a moment only.
const TRIES: usize = 5;
const AGAIN: Duration = Duration::from_millis(20);

/// Afterwards `then` runs, but not from inside of what is being updated now. Or
/// the user is told that nothing was copied.
pub fn copy(text: impl Into<String>, cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    let text = text.into();
    if put(&text, cx) {
        return cx.defer(then);
    }
    let mut before = copies(cx);
    cx.spawn(async move |cx| {
        for _ in 0..TRIES {
            cx.background_executor().timer(AGAIN).await;
            // What was copied somewhere else since then is newer.
            if cx.update(|cx| copies(cx)) != before {
                break;
            }
            if cx.update(|cx| put(&text, cx)) {
                return cx.update(then);
            }
            before = cx.update(|cx| copies(cx));
        }
        cx.update(|cx| tell_error(cx.t("toasts.copyRefused"), cx));
    })
    .detach();
}

/// Another number whenever something was copied, whoever did it.
fn copies(_cx: &App) -> u32 {
    #[cfg(test)]
    return _cx.try_global::<Copies>().map_or(0, |copies| copies.0);
    // SAFETY: it only reads a number, and needs no open clipboard.
    #[cfg(not(test))]
    unsafe {
        windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
    }
}

/// For tests: so many tries come to nothing.
#[cfg(test)]
pub struct Busy(pub usize);

#[cfg(test)]
impl gpui::Global for Busy {}

/// For tests, in place of the number that Windows has.
#[cfg(test)]
struct Copies(u32);

#[cfg(test)]
impl gpui::Global for Copies {}

/// GPUI gives up without saying so, therefore this looks whether it is there.
fn put(text: &str, cx: &mut App) -> bool {
    #[cfg(test)]
    if cx.has_global::<Busy>() && cx.global::<Busy>().0 > 0 {
        cx.global_mut::<Busy>().0 -= 1;
        return false;
    }
    // GPUI writes the line ends of Windows and reads them like this.
    let text = text.replace("\r\n", "\n");
    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    let there = cx.read_from_clipboard().and_then(|item| item.text());
    // Windows ends a text at its first zero.
    there.is_some_and(|there| there.split('\0').next() == text.split('\0').next())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{div, prelude::*, Context, FocusHandle, Focusable, Window};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::TestAppContext;

    use super::*;

    struct Nothing(FocusHandle);

    impl Render for Nothing {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    impl Focusable for Nothing {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.0.clone()
        }
    }

    #[gpui_kit::test]
    fn it_is_tried_a_few_times_and_then_told(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::texts::init(Some("en"), cx);
        });
        let window = cx.open_window(gpui::size(gpui::px(800.), gpui::px(600.)), |window, cx| {
            let content = cx.new(|cx| Nothing(cx.focus_handle()));
            crate::frame::Frame::root(content, window, cx)
        });
        let refused = "Nothing was copied, because another program is using the clipboard. Try it again.";
        let mut copies = |busy| {
            let is_there = Rc::new(Cell::new(false));
            let then = is_there.clone();
            cx.update(|cx| {
                cx.set_global(Busy(busy));
                copy("text", cx, move |_| then.set(true));
            });
            for _ in 0..=TRIES {
                cx.run_until_parked();
                cx.executor().advance_clock(AGAIN);
            }
            cx.run_until_parked();
            let is_told = cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                !window.find_all_by_label(refused).is_empty()
            });
            (is_there.get(), is_told.unwrap())
        };
        assert_eq!(copies(0), (true, false));
        assert_eq!(copies(TRIES), (true, false), "the last try counts");
        assert_eq!(copies(TRIES + 1), (false, true));
    }

    #[gpui_kit::test]
    fn what_was_copied_elsewhere_meanwhile_stays(cx: &mut TestAppContext) {
        let read = |cx: &mut TestAppContext| cx.read_from_clipboard().and_then(|item| item.text());
        cx.update(|cx| {
            crate::ui::init(cx);
            crate::texts::init(Some("en"), cx);
            cx.set_global(Busy(2));
            copy("ours", cx, |_| ());
        });
        cx.executor().advance_clock(AGAIN);
        cx.run_until_parked(); // the second one that comes to nothing
        cx.update(|cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("theirs".into()));
            cx.set_global(Copies(1));
        });
        for _ in 0..TRIES {
            cx.executor().advance_clock(AGAIN);
            cx.run_until_parked();
        }
        assert_eq!(read(cx).as_deref(), Some("theirs"));
    }

    #[gpui_kit::test]
    fn what_is_there_is_told_from_what_is_not(cx: &mut TestAppContext) {
        cx.update(|cx| {
            assert!(put("a\0b", cx) && put("a\r\nb", cx));
            assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some("a\nb"));
        });
    }
}
