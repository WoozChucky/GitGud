//! How much of a long text is laid out in one picture. The rest comes with the
//! next ones: a window that shows a part of a text for a moment still answers,
//! and one that works for a second does not.
//!
//! What something costs is a guess in microseconds, not a measured time, so that
//! the same text always looks the same.

use gpui::{App, Global};

/// For what is in view. An ordinary text fills a large window with less.
const IN_VIEW: u32 = 8_000;
/// For what is not, but whose height is good to know.
pub(super) const AHEAD: u32 = 3_000;
/// So many bytes of texts are read before a picture, which takes about 5 ms.
const READ: usize = 48 * 1024;

struct Pace {
    /// Of all since the start.
    picture: u64,
    /// What is left for this one.
    in_view: u32,
    ahead: u32,
    read: usize,
}

impl Default for Pace {
    fn default() -> Self {
        Self { picture: 0, in_view: IN_VIEW, ahead: AHEAD, read: READ }
    }
}

impl Global for Pace {}

/// Belongs before every picture.
pub(crate) fn begin(cx: &mut App) {
    let pace = cx.default_global::<Pace>();
    *pace = Pace { picture: pace.picture + 1, ..Pace::default() };
}

pub(super) fn picture(cx: &mut App) -> u64 {
    cx.default_global::<Pace>().picture
}

/// Whether there is time for something in view. For the first one there always
/// is, or it would never come.
pub(super) fn in_view(cost: u32, cx: &mut App) -> bool {
    let left = &mut cx.default_global::<Pace>().in_view;
    *left == IN_VIEW && take(left, cost.min(IN_VIEW)) || take(left, cost)
}

/// Whether there is time for something else. What costs more than [`AHEAD`] has
/// to wait until it is in view.
pub(super) fn ahead(cost: u32, cx: &mut App) -> bool {
    take(&mut cx.default_global::<Pace>().ahead, cost)
}

/// Whether there is time to read a text so long at once.
pub(super) fn reads(length: usize, cx: &mut App) -> bool {
    let left = &mut cx.default_global::<Pace>().read;
    let rest = left.checked_sub(length);
    *left = rest.unwrap_or(*left);
    rest.is_some()
}

fn take(left: &mut u32, cost: u32) -> bool {
    let rest = left.checked_sub(cost.max(1));
    *left = rest.unwrap_or(*left);
    rest.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn there_is_always_time_for_the_first_one_in_view(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            begin(cx);
            assert!(in_view(IN_VIEW * 2, cx) && !in_view(1, cx));
            assert!(!ahead(AHEAD + 1, cx) && ahead(AHEAD, cx) && !ahead(0, cx));
            begin(cx);
            assert!(in_view(1, cx) && !in_view(IN_VIEW, cx) && in_view(IN_VIEW - 1, cx));
            assert!(reads(READ, cx) && !reads(1, cx));
        });
    }
}
