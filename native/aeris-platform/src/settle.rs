//! Waiting for the screen to settle after an action: compares small grayscale thumbnails.

use aeris_protocol::SettleResult;
use image::GrayImage;

use crate::pixels::change_fraction;

/// Fraction of thumbnail pixels that must change to count as motion (a blinking caret does not).
pub const MOTION_FRACTION: f64 = 0.001;

/// Longest edge of settle/stream thumbnails, in pixels.
pub const THUMB_EDGE: u32 = 192;

#[derive(Debug)]
pub struct SettleTracker {
    baseline: GrayImage,
    last: GrayImage,
    started_ms: f64,
    last_motion_ms: f64,
    quiet_ms: f64,
    timeout_ms: f64,
    max_change: f64,
    last_change: f64,
}

impl SettleTracker {
    /// `baseline`: the screen before the action; `first`: the screen now.
    pub fn new(
        baseline: GrayImage,
        first: GrayImage,
        now_ms: f64,
        quiet_ms: u32,
        timeout_ms: u32,
    ) -> Self {
        let change = change_fraction(&baseline, &first).unwrap_or(1.0);
        Self {
            baseline,
            last: first,
            started_ms: now_ms,
            last_motion_ms: now_ms,
            quiet_ms: f64::from(quiet_ms),
            timeout_ms: f64::from(timeout_ms),
            max_change: change,
            last_change: change,
        }
    }

    /// Feed the next thumbnail. Returns the result once the screen is quiet or time is up.
    pub fn observe(&mut self, now_ms: f64, thumb: GrayImage) -> Option<SettleResult> {
        let motion = change_fraction(&self.last, &thumb).unwrap_or(1.0);
        if motion > MOTION_FRACTION {
            self.last_motion_ms = now_ms;
        }
        self.last_change = change_fraction(&self.baseline, &thumb).unwrap_or(1.0);
        self.max_change = self.max_change.max(self.last_change);
        self.last = thumb;
        self.poll(now_ms)
    }

    /// Result if the deadline or the quiet period has been reached.
    pub fn poll(&self, now_ms: f64) -> Option<SettleResult> {
        let waited = now_ms - self.started_ms;
        let quiet = now_ms - self.last_motion_ms >= self.quiet_ms;
        if quiet || waited >= self.timeout_ms {
            return Some(SettleResult {
                changed: self.max_change > MOTION_FRACTION,
                settled: quiet,
                waited_ms: waited.max(0.0),
                change: Some((self.last_change * 10_000.0).round() / 10_000.0),
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(v: u8) -> GrayImage {
        GrayImage::from_pixel(100, 50, image::Luma([v]))
    }

    #[test]
    fn unchanged_screen_settles_after_quiet_period() {
        let mut t = SettleTracker::new(img(10), img(10), 0.0, 300, 2000);
        assert!(t.observe(100.0, img(10)).is_none());
        let r = t.observe(300.0, img(10)).expect("quiet");
        assert!(!r.changed && r.settled);
        assert_eq!(r.waited_ms, 300.0);
    }

    #[test]
    fn change_then_quiet_reports_changed_and_settled() {
        let mut t = SettleTracker::new(img(10), img(10), 0.0, 300, 2000);
        assert!(t.observe(100.0, img(200)).is_none()); // dialog opens
        assert!(t.observe(300.0, img(200)).is_none()); // still within quiet period of the change
        let r = t.observe(400.0, img(200)).expect("quiet again");
        assert!(r.changed && r.settled);
        assert_eq!(r.change, Some(1.0));
    }

    #[test]
    fn constant_motion_times_out_unsettled() {
        let mut t = SettleTracker::new(img(0), img(0), 0.0, 300, 1000);
        let mut result = None;
        for (i, ms) in (100..=1000).step_by(100).enumerate() {
            result = t.observe(f64::from(ms), img(if i % 2 == 0 { 100 } else { 200 }));
            if result.is_some() {
                break;
            }
        }
        let r = result.expect("timed out");
        assert!(r.changed && !r.settled);
    }
}
