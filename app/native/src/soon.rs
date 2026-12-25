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
    /// A button of the mouse went down or up. Nobody is rapid with that.
    Click,
    /// Something Git, a file or a shell has said.
    News,
}

struct Soon {
    window: Option<Native>,
    last_key: Cell<Option<Instant>>,
    last_news: Cell<Option<Instant>>,
    /// How often the window was asked to paint, for tests.
    asked: Cell<u32>,
    _keys: Subscription,
}

impl Global for Soon {}

/// For the one window there is. Clicks come from `ui::watch_mouse`.
pub fn init(window: &Window, cx: &mut App) {
    let window = Native::of(window);
    let keys = cx.intercept_keystrokes(|_, _, cx| draw(After::Key, cx));
    cx.set_global(Soon {
        window,
        last_key: Cell::default(),
        last_news: Cell::default(),
        asked: Cell::default(),
        _keys: keys,
    });
}

/// Has the window drawn as soon as everything that waits now is done, if by then
/// there is something to draw. May be called from anywhere.
pub fn draw(after: After, cx: &App) {
    let Some(soon) = cx.try_global::<Soon>() else { return };
    let now = Instant::now();
    let last = match after {
        After::Key => soon.last_key.replace(Some(now)),
        After::Click => None,
        After::News => soon.last_news.replace(Some(now)),
    };
    if last.is_some_and(|last| is_rapid(now.duration_since(last))) {
        return;
    }
    soon.asked.set(soon.asked.get() + 1);
    if let Some(window) = soon.window {
        window.needs_paint();
    }
}

fn is_rapid(since_the_last: Duration) -> bool {
    since_the_last < RAPID
}

/// How often the window was asked to paint before its turn.
pub fn asked(cx: &App) -> u32 {
    cx.try_global::<Soon>().map_or(0, |soon| soon.asked.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_is_drawn_with_the_screen_and_an_answer_at_once() {
        assert!(is_rapid(Duration::from_millis(3)), "a busy shell");
        assert!(!is_rapid(Duration::from_millis(33)), "a key that is held repeats this fast");
    }
}
