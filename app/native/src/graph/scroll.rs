//! Where the list of commits is scrolled to. In `f64`, because in the `f32` of
//! GPUI a million rows down everything would be two pixels off.

use std::time::Instant;

use gpui::ScrollDelta;

/// The wheel moves the list at once and lets it run out: after this time a
/// third of the way is left.
const EASE: f64 = 0.04;
/// How long the first frame of a movement is taken to be.
const FRAME: f64 = 1. / 120.;
/// What browsers scroll for one line of the wheel. Windows says three lines for
/// a notch, unless the user has changed that.
const LINE: f64 = 100. / 3.;

/// The grip never gets smaller, however long the list is.
const LEAST_THUMB: f64 = 24.;

/// Pixels of the list above the view, and where that is going.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scroll {
    top: f64,
    target: f64,
    last: Option<Instant>,
}

/// What there is to scroll.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Extent {
    pub content: f64,
    pub height: f64,
}

impl Extent {
    pub fn max(self) -> f64 {
        (self.content - self.height).max(0.)
    }

    /// Whether there is anything to scroll, and so a scrollbar.
    pub fn is_scrolled(self) -> bool {
        self.content > self.height + 0.5 && self.height > 0.
    }

    fn thumb(self) -> f64 {
        (self.height * self.height / self.content).max(LEAST_THUMB).min(self.height)
    }

    /// Top and height of the grip of the scrollbar.
    pub fn grip(self, top: f64) -> (f64, f64) {
        let thumb = self.thumb();
        let part = if self.max() > 0. { top / self.max() } else { 0. };
        ((self.height - thumb) * part, thumb)
    }

    /// Where the list is when the top of the grip is at `y`.
    pub fn at_grip(self, y: f64) -> f64 {
        let way = self.height - self.thumb();
        if way > 0. {
            (y / way).clamp(0., 1.) * self.max()
        } else {
            0.
        }
    }
}

impl Scroll {
    pub fn top(&self) -> f64 {
        self.top
    }

    /// Where it will be when it stands still.
    pub fn target(&self) -> f64 {
        self.target
    }

    pub fn is_moving(&self) -> bool {
        self.top != self.target
    }

    /// Is there at once.
    pub fn jump(&mut self, to: f64, extent: Extent) {
        self.target = to.clamp(0., extent.max());
        (self.top, self.last) = (self.target, None);
    }

    /// Goes there in the next frames.
    pub fn glide(&mut self, by: f64, extent: Extent) {
        self.target = (self.target + by).clamp(0., extent.max());
    }

    /// What is above the view got higher or lower by this. The same rows stay.
    pub fn shift(&mut self, by: f64) {
        self.top = (self.top + by).max(0.);
        self.target = (self.target + by).max(0.);
    }

    /// Before a frame is drawn.
    pub fn step(&mut self, now: Instant, extent: Extent) {
        let max = extent.max();
        (self.top, self.target) = (self.top.clamp(0., max), self.target.clamp(0., max));
        if !self.is_moving() {
            self.last = None;
            return;
        }
        let passed = self.last.map_or(FRAME, |last| now.saturating_duration_since(last).as_secs_f64());
        self.last = Some(now);
        self.top += (self.target - self.top) * (1. - (-passed / EASE).exp());
        if (self.target - self.top).abs() < 0.5 {
            (self.top, self.last) = (self.target, None);
        }
    }

    /// The least movement that shows all of a row; true if there is one.
    pub fn show(&mut self, row: f64, row_height: f64, extent: Extent) -> bool {
        let to = if row < self.target {
            row
        } else if row + row_height > self.target + extent.height {
            row + row_height - extent.height
        } else {
            return false;
        };
        self.jump(to, extent);
        true
    }
}

/// How far the wheel or a touchpad wants to go, to the right and down. The
/// second value says whether that is exact, as under a finger, and must not be
/// smoothed.
pub fn wheel(delta: ScrollDelta, extent: Extent, row_height: f64) -> ((f64, f64), bool) {
    match delta {
        ScrollDelta::Pixels(by) => ((-f64::from(by.x), -f64::from(by.y)), true),
        ScrollDelta::Lines(by) => {
            // The setting of Windows for a whole page is an enormous number.
            let page = extent.height - row_height;
            let one = |lines: f32| (-f64::from(lines) * LINE).clamp(-page.max(0.), page.max(0.));
            ((one(by.x), one(by.y)), false)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::{point, px};

    use super::*;

    const ROW: f64 = 28.;

    fn extent(rows: f64) -> Extent {
        Extent { content: rows * ROW, height: 700. }
    }

    #[test]
    fn a_million_rows_down_every_pixel_counts() {
        let extent = extent(1_000_000.);
        let mut scroll = Scroll::default();
        scroll.jump(f64::MAX, extent);
        assert_eq!(scroll.top(), 27_999_300.);
        scroll.jump(scroll.top() - 0.25, extent);
        assert_eq!(scroll.top(), 27_999_299.75);
        assert!(!scroll.show(999_990. * ROW, ROW, extent), "it is there already");
        assert!(scroll.show(999_999. * ROW, ROW, extent));
        assert_eq!(scroll.top(), 27_999_300.);
        assert!(scroll.show(500_000. * ROW, ROW, extent));
        assert_eq!(scroll.top(), 14_000_000.);
    }

    #[test]
    fn the_wheel_moves_smoothly_and_arrives() {
        let extent = extent(1000.);
        let (mut scroll, mut now) = (Scroll::default(), Instant::now());
        let ((_, down), exact) = wheel(ScrollDelta::Lines(point(0., -3.)), extent, ROW);
        assert!((down - 100.).abs() < 0.001 && !exact);
        scroll.glide(down, extent);
        scroll.step(now, extent);
        let first = scroll.top();
        assert!(first > 10. && first < 30., "something is seen at once: {first}");
        scroll.glide(down, extent);
        let mut frames = 1;
        while scroll.is_moving() {
            let before = scroll.top();
            now += Duration::from_millis(8);
            scroll.step(now, extent);
            assert!(scroll.top() > before && scroll.top() <= 200.);
            frames += 1;
        }
        assert!((scroll.top() - 200.).abs() < 0.001, "both notches count");
        assert!((15..50).contains(&frames), "{frames}");
        // After a pause it does not matter how long that was.
        now += Duration::from_secs(60);
        scroll.glide(100., extent);
        scroll.step(now, extent);
        assert!(scroll.top() < 230.);
    }

    #[test]
    fn a_touchpad_and_a_page_have_their_own_measure() {
        let extent = extent(1000.);
        let by = ScrollDelta::Pixels(point(px(3.), px(-7.5)));
        assert_eq!(wheel(by, extent, ROW), ((-3., 7.5), true));
        let page = ScrollDelta::Lines(point(0., -(u32::MAX as f32)));
        assert_eq!(wheel(page, extent, ROW), ((0., 672.), false));
    }

    #[test]
    fn a_shorter_list_does_not_end_above_the_view() {
        let mut scroll = Scroll::default();
        scroll.jump(5000., extent(1000.));
        scroll.step(Instant::now(), extent(30.));
        assert_eq!((scroll.top(), scroll.is_moving()), (140., false));
        scroll.step(Instant::now(), extent(3.));
        assert_eq!(scroll.top(), 0.);
    }

    #[test]
    fn the_grip_and_the_list_say_the_same() {
        for rows in [30., 1000., 1_000_000.] {
            let extent = extent(rows);
            assert!(extent.is_scrolled());
            for part in [0., 0.3, 1.] {
                let (top, height) = extent.grip(extent.max() * part);
                assert!(height >= LEAST_THUMB && top + height <= extent.height + 0.001);
                assert!((extent.at_grip(top) - extent.max() * part).abs() < 0.01 * extent.max().max(1.));
            }
            assert_eq!(extent.at_grip(-50.), 0.);
            assert_eq!(extent.at_grip(5000.), extent.max());
        }
        assert!(!extent(25.).is_scrolled());
    }
}
