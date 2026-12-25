//! Shows an answer in the next picture of the screen instead of the one after.
//!
//! GPUI draws when the screen has just shown a picture. What a key changes
//! waits for that, up to a whole refresh, and is then shown with the picture
//! after it: 17 to 33 ms at 60 Hz. But GPUI also draws whenever Windows asks the
//! window to paint itself, which Windows does as soon as no message waits any
//! more. So after a key, a click, or an answer that comes on its own, the window
//! tells Windows that it needs painting, and the picture is ready 2 ms later.
//!
//! When nothing has changed GPUI draws nothing then either.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::{App, Global, Subscription, Window};

use crate::window::Native;

/// What comes faster than this one after the other, such as the output of a
/// busy shell, answers nobody. It is drawn as always, once for each refresh:
/// more would only cost, and move less evenly.
const RAPID: Duration = Duration::from_millis(25);

/// What there may be something to show for. The answer of a shell follows its key
/// closely, and is not rapid because of that.
#[derive(Clone, Copy)]
pub enum After {
    Key,
    /// A button of the mouse went down or up, or a key that is no letter up, which
    /// is when Space and Enter press a button. Nobody is rapid with that.
    Click,
    /// Something Git, a file or a shell has said.
    News,
}

struct Soon {
    /// Whether Windows was asked to have the window painted.
    paint: Box<dyn Fn() -> bool>,
    last_key: Cell<Option<Instant>>,
    last_news: Cell<Option<Instant>>,
    /// How often it was, for tests.
    asked: Cell<u32>,
    _keys: Subscription,
}

impl Global for Soon {}

/// For the one window there is. Clicks come from `ui::watch_mouse`, keys that go
/// up from the frame, and text of an input method from what it is written in.
pub fn init(window: &Window, cx: &mut App) {
    let window = Native::of(window);
    let paint = move || window.is_some_and(Native::needs_paint);
    let keys = cx.intercept_keystrokes(|_, _, cx| draw(After::Key, cx));
    cx.set_global(Soon {
        paint: Box::new(paint),
        last_key: Cell::default(),
        last_news: Cell::default(),
        asked: Cell::default(),
        _keys: keys,
    });
}

/// Has the window drawn as soon as everything that waits now is done, if by then
/// there is something to draw. May be called from anywhere.
pub fn draw(after: After, cx: &App) {
    draw_at(Instant::now(), after, cx);
}

fn draw_at(now: Instant, after: After, cx: &App) {
    let Some(soon) = cx.try_global::<Soon>() else { return };
    let last = match after {
        After::Key => soon.last_key.replace(Some(now)),
        After::Click => None,
        After::News => soon.last_news.replace(Some(now)),
    };
    if last.is_some_and(|last| now.duration_since(last) < RAPID) {
        return;
    }
    if (soon.paint)() {
        soon.asked.set(soon.asked.get() + 1);
    }
}

/// A window of a test is none of Windows. This stands for it, and says whether
/// it can be painted.
#[doc(hidden)]
pub fn paint_with(paint: impl Fn() -> bool + 'static, cx: &mut App) {
    cx.global_mut::<Soon>().paint = Box::new(paint);
}

/// How often Windows was asked to have the window painted before its turn.
pub fn asked(cx: &App) -> u32 {
    cx.try_global::<Soon>().map_or(0, |soon| soon.asked.get())
}

#[cfg(test)]
mod tests {
    use gpui_kit::{px, size, Context, Empty, IntoElement, Render, TestAppContext};

    use super::*;

    struct Nothing;

    impl Render for Nothing {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    #[gpui_kit::test]
    fn a_flood_is_drawn_with_the_screen_and_an_answer_at_once(cx: &mut TestAppContext) {
        cx.open_window(size(px(9.), px(9.)), |window, cx| {
            init(window, cx);
            Nothing
        });
        let start = Instant::now();
        let is_asked = |milliseconds, after, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let before = asked(cx);
                draw_at(start + Duration::from_millis(milliseconds), after, cx);
                asked(cx) > before
            })
        };
        assert!(!is_asked(0, After::Key, cx), "there is no window to ask for");
        cx.update(|cx| paint_with(|| true, cx));

        assert!(is_asked(100, After::Key, cx));
        assert!(!is_asked(110, After::Key, cx), "nobody types like that");
        assert!(!is_asked(130, After::Key, cx), "and it goes on");
        assert!(is_asked(163, After::Key, cx), "a key that is held repeats this fast");
        // Each has a clock of its own.
        assert!(is_asked(164, After::News, cx), "what the shell says to that key");
        assert!(!is_asked(167, After::News, cx), "a busy shell");
        assert!(is_asked(168, After::Click, cx));
        assert!(is_asked(169, After::Click, cx), "down and up belong together");
        assert!(is_asked(200, After::News, cx), "a click is no news");
        assert!(is_asked(201, After::Key, cx), "and no key");
    }
}
