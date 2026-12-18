//! Pointing overlays, the pure part: one overlay window per monitor, which monitor an indication
//! (`ui.point`) belongs to, and how long an overlay stays expanded.
//!
//! `UiPoint` coordinates are physical pixels of the virtual screen on Windows and global points
//! (logical) on macOS, where a monitor's physical origin and size are its global points times its
//! own scale factor.

use std::time::{Duration, Instant};

use aeris_protocol::{Point, Rect, UiPoint};

pub const LABEL_PREFIX: &str = "overlay-";
pub const MIN_TTL_MS: u32 = 100;
pub const MAX_TTL_MS: u32 = 60_000;
/// Timers may fire this early without the overlay being kept.
const TIMER_SLACK: Duration = Duration::from_millis(20);

pub fn label(index: usize) -> String {
    format!("{LABEL_PREFIX}{index}")
}

/// Index of an overlay label (`overlay-<n>`, `n` without sign or leading zeros).
pub fn index_of(label: &str) -> Option<usize> {
    let digits = label.strip_prefix(LABEL_PREFIX)?;
    let canonical = !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'));
    if canonical { digits.parse().ok() } else { None }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointSpace {
    /// Physical pixels of the virtual screen (Windows).
    Physical,
    /// Global points (macOS).
    Logical,
}

pub const POINT_SPACE: PointSpace = if cfg!(target_os = "macos") {
    PointSpace::Logical
} else {
    PointSpace::Physical
};

/// A monitor as the windowing layer reports it: physical origin and size, and its scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

impl MonitorGeometry {
    /// The monitor's area in the coordinate space of `UiPoint`.
    pub fn area(&self, space: PointSpace) -> Rect {
        let divisor = match space {
            PointSpace::Physical => 1.0,
            PointSpace::Logical if self.scale.is_finite() && self.scale > 0.0 => self.scale,
            PointSpace::Logical => 1.0,
        };
        Rect::new(
            f64::from(self.x) / divisor,
            f64::from(self.y) / divisor,
            f64::from(self.width) / divisor,
            f64::from(self.height) / divisor,
        )
    }
}

/// The point an indication refers to: its explicit point, else the center of its rectangle.
pub fn anchor(point: &UiPoint) -> Option<Point> {
    let anchor = match (point.point, point.rect) {
        (Some(p), _) => p,
        (None, Some(rect)) => rect.center(),
        (None, None) => return None,
    };
    (anchor.x.is_finite() && anchor.y.is_finite()).then_some(anchor)
}

/// Which monitor shows an indication: the one containing its anchor; failing that the one
/// overlapping most of its rectangle; failing that the one nearest to the anchor.
pub fn route(
    monitors: &[MonitorGeometry],
    anchor: Point,
    rect: Option<Rect>,
    space: PointSpace,
) -> Option<usize> {
    let areas: Vec<Rect> = monitors.iter().map(|m| m.area(space)).collect();
    if let Some(index) = areas.iter().position(|area| area.contains(anchor)) {
        return Some(index);
    }
    let overlapping = rect.and_then(|rect| {
        areas
            .iter()
            .enumerate()
            .filter_map(|(i, area)| area.intersect(&rect).map(|common| (i, common.w * common.h)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    });
    overlapping.or_else(|| {
        areas
            .iter()
            .enumerate()
            .map(|(i, area)| (i, distance_squared(area, anchor)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    })
}

fn distance_squared(area: &Rect, p: Point) -> f64 {
    let dx = (area.x - p.x).max(0.0).max(p.x - (area.x + area.w));
    let dy = (area.y - p.y).max(0.0).max(p.y - (area.y + area.h));
    dx * dx + dy * dy
}

pub fn clamp_ttl(ttl_ms: u32) -> Duration {
    Duration::from_millis(u64::from(ttl_ms.clamp(MIN_TTL_MS, MAX_TTL_MS)))
}

/// When an expanded overlay may collapse again: after the longest pending indication ends.
#[derive(Debug, Default, Clone)]
pub struct HideSchedule {
    deadline: Option<Instant>,
    generation: u64,
}

impl HideSchedule {
    /// A new indication lasting `ttl`. Returns the timer generation and when it should fire.
    pub fn extend(&mut self, now: Instant, ttl: Duration) -> (u64, Duration) {
        let candidate = now + ttl;
        let deadline = match self.deadline {
            Some(current) if current > candidate => current,
            _ => candidate,
        };
        self.deadline = Some(deadline);
        self.generation += 1;
        (self.generation, deadline.saturating_duration_since(now))
    }

    /// A timer fired: true when it is the latest one and the deadline has passed.
    pub fn expire(&mut self, generation: u64, now: Instant) -> bool {
        if generation != self.generation {
            return false;
        }
        match self.deadline {
            Some(deadline) if now + TIMER_SLACK >= deadline => {
                self.deadline = None;
                true
            }
            _ => false,
        }
    }

    /// `ui.clear`: nothing is pending any more and older timers are void.
    pub fn clear(&mut self) {
        self.deadline = None;
        self.generation += 1;
    }
}

#[cfg(test)]
mod tests {
    use aeris_protocol::PointStyle;

    use super::*;

    fn monitor(x: i32, y: i32, width: u32, height: u32, scale: f64) -> MonitorGeometry {
        MonitorGeometry {
            x,
            y,
            width,
            height,
            scale,
        }
    }

    /// Primary 1920×1080 at 100 %, a 4K monitor at 150 % to its right and one at 125 % on the left.
    fn layout() -> Vec<MonitorGeometry> {
        vec![
            monitor(0, 0, 1920, 1080, 1.0),
            monitor(1920, 0, 3840, 2160, 1.5),
            monitor(-2560, 0, 2560, 1440, 1.25),
        ]
    }

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn labels_round_trip() {
        assert_eq!(label(3), "overlay-3");
        assert_eq!(index_of("overlay-0"), Some(0));
        assert_eq!(index_of("overlay-12"), Some(12));
        for bad in [
            "overlay-",
            "overlay-01",
            "overlay--1",
            "overlay-1a",
            "main",
            "overlay-+1",
        ] {
            assert_eq!(index_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn physical_points_go_to_the_monitor_containing_them() {
        let monitors = layout();
        let route_at = |x, y| route(&monitors, at(x, y), None, PointSpace::Physical);
        assert_eq!(route_at(10.0, 10.0), Some(0));
        assert_eq!(route_at(1919.9, 500.0), Some(0));
        assert_eq!(
            route_at(1920.0, 500.0),
            Some(1),
            "edges belong to the next monitor"
        );
        assert_eq!(route_at(5759.0, 2159.0), Some(1));
        assert_eq!(route_at(-1.0, 0.0), Some(2));
        assert_eq!(route_at(-2560.0, 1439.0), Some(2));
    }

    #[test]
    fn logical_points_use_each_monitors_own_scale() {
        // macOS reports physical origin = global points × the monitor's own scale. Layout in
        // points: 1920×1080 @1x at 0; 2560×1440 @1.5x at x=1920; 1440×900 @2x at x=-1440.
        let monitors = vec![
            monitor(0, 0, 1920, 1080, 1.0),
            monitor(2880, 0, 3840, 2160, 1.5),
            monitor(-2880, 0, 2880, 1800, 2.0),
        ];
        let route_at = |x, y| route(&monitors, at(x, y), None, PointSpace::Logical);
        assert_eq!(route_at(1919.0, 100.0), Some(0));
        assert_eq!(route_at(1920.0, 100.0), Some(1));
        assert_eq!(route_at(4479.0, 1439.0), Some(1));
        assert_eq!(route_at(-1.0, 50.0), Some(2));
        assert_eq!(route_at(-1440.0, 899.0), Some(2));
    }

    #[test]
    fn points_outside_every_monitor_use_overlap_then_distance() {
        let monitors = layout();
        // Below the primary monitor: nearest is the primary.
        assert_eq!(
            route(&monitors, at(900.0, 1500.0), None, PointSpace::Physical),
            Some(0)
        );
        // Centered in the gap just below the primary monitor but lying mostly over monitor 1.
        let rect = Rect::new(1000.0, 1090.0, 1600.0, 20.0);
        assert_eq!(
            route(&monitors, rect.center(), Some(rect), PointSpace::Physical),
            Some(1),
            "the largest overlap wins"
        );
        assert_eq!(
            route(&monitors, rect.center(), None, PointSpace::Physical),
            Some(0),
            "without a rectangle the nearest monitor wins"
        );
        assert_eq!(route(&[], at(0.0, 0.0), None, PointSpace::Physical), None);
    }

    #[test]
    fn anchors_prefer_the_point_then_the_rectangle_center() {
        let mut point = UiPoint {
            task_id: None,
            rect: Some(Rect::new(100.0, 100.0, 50.0, 20.0)),
            point: None,
            label: None,
            style: PointStyle::Highlight,
            ttl_ms: 1000,
        };
        assert_eq!(anchor(&point), Some(at(125.0, 110.0)));
        point.point = Some(at(7.0, 8.0));
        assert_eq!(anchor(&point), Some(at(7.0, 8.0)));
        point.point = Some(at(f64::NAN, 8.0));
        assert_eq!(anchor(&point), None);
        point.point = None;
        point.rect = None;
        assert_eq!(anchor(&point), None);
    }

    #[test]
    fn ttl_is_clamped_to_the_protocol_range() {
        assert_eq!(clamp_ttl(0), Duration::from_millis(100));
        assert_eq!(clamp_ttl(1500), Duration::from_millis(1500));
        assert_eq!(clamp_ttl(u32::MAX), Duration::from_millis(60_000));
    }

    #[test]
    fn the_longest_pending_indication_decides() {
        let start = Instant::now();
        let mut schedule = HideSchedule::default();
        let (first, delay) = schedule.extend(start, Duration::from_millis(5000));
        assert_eq!(delay, Duration::from_millis(5000));
        let (second, delay) = schedule.extend(
            start + Duration::from_millis(1000),
            Duration::from_millis(500),
        );
        assert_eq!(
            delay,
            Duration::from_millis(4000),
            "keeps the later deadline"
        );
        assert!(
            !schedule.expire(first, start + Duration::from_millis(5000)),
            "superseded"
        );
        assert!(
            !schedule.expire(second, start + Duration::from_millis(3000)),
            "too early"
        );
        assert!(schedule.expire(second, start + Duration::from_millis(5000)));
        assert!(
            !schedule.expire(second, start + Duration::from_millis(6000)),
            "once"
        );
    }

    #[test]
    fn clearing_voids_pending_timers() {
        let start = Instant::now();
        let mut schedule = HideSchedule::default();
        let (generation, _) = schedule.extend(start, Duration::from_millis(100));
        schedule.clear();
        assert!(!schedule.expire(generation, start + Duration::from_secs(1)));
    }
}
