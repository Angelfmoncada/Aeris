//! Where the assistant window goes (physical pixels): a saved position while it is still on a
//! screen, else the bottom-right corner of the primary work area; and where it moves when the
//! UI switches between its compact and expanded sizes so it stays on screen.

/// Distance from the work-area edges, in logical pixels.
pub const MARGIN_LOGICAL: f64 = 24.0;
/// How much of the window must be on a screen for a saved position to be reused.
const MIN_VISIBLE: i64 = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PxRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl PxRect {
    fn left(&self) -> i64 {
        i64::from(self.x)
    }
    fn top(&self) -> i64 {
        i64::from(self.y)
    }
    fn right(&self) -> i64 {
        self.left() + i64::from(self.width)
    }
    fn bottom(&self) -> i64 {
        self.top() + i64::from(self.height)
    }
}

fn to_i32(value: i64) -> i32 {
    i32::try_from(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX))).unwrap_or_default()
}

/// The margin in physical pixels for a monitor scale.
pub fn margin_px(scale: f64) -> i32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    to_i32((MARGIN_LOGICAL * scale).round() as i64)
}

/// Bottom-right corner of `work_area` for a window of `size`, `margin` away from both edges.
pub fn default_position(work_area: PxRect, size: (u32, u32), margin: i32) -> (i32, i32) {
    let x = work_area.right() - i64::from(size.0) - i64::from(margin);
    let y = work_area.bottom() - i64::from(size.1) - i64::from(margin);
    (
        to_i32(x.max(work_area.left())),
        to_i32(y.max(work_area.top())),
    )
}

/// True when at least 48×48 px of the window would be on one of `screens`.
pub fn is_on_screen(position: (i32, i32), size: (u32, u32), screens: &[PxRect]) -> bool {
    let window = PxRect {
        x: position.0,
        y: position.1,
        width: size.0,
        height: size.1,
    };
    screens.iter().any(|screen| {
        let width = window.right().min(screen.right()) - window.left().max(screen.left());
        let height = window.bottom().min(screen.bottom()) - window.top().max(screen.top());
        width >= MIN_VISIBLE && height >= MIN_VISIBLE
    })
}

/// New top-left after the window changed size. A window resting on the bottom of the work area
/// grows upwards (its bottom edge stays); any window is then pushed back inside the work area.
pub fn fit_after_resize(
    position: (i32, i32),
    old_size: (u32, u32),
    new_size: (u32, u32),
    work_area: PxRect,
    margin: i32,
) -> (i32, i32) {
    let old_bottom = i64::from(position.1) + i64::from(old_size.1);
    let rests_on_bottom = (work_area.bottom() - old_bottom).abs() <= 2 * i64::from(margin.max(0));
    let top = if rests_on_bottom {
        old_bottom - i64::from(new_size.1)
    } else {
        i64::from(position.1)
    };
    (
        fit_axis(
            i64::from(position.0),
            new_size.0,
            work_area.left(),
            work_area.right(),
        ),
        fit_axis(top, new_size.1, work_area.top(), work_area.bottom()),
    )
}

fn fit_axis(start: i64, length: u32, area_start: i64, area_end: i64) -> i32 {
    let end = start + i64::from(length);
    let start = if end > area_end {
        area_end - i64::from(length)
    } else {
        start
    };
    to_i32(start.max(area_start))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: PxRect = PxRect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };

    #[test]
    fn default_is_the_bottom_right_corner_with_margin() {
        assert_eq!(default_position(WORK, (380, 132), 24), (1516, 884));
        let scaled = PxRect {
            x: 2560,
            y: 0,
            width: 3840,
            height: 2100,
        };
        assert_eq!(margin_px(1.5), 36);
        assert_eq!(
            default_position(scaled, (570, 198), margin_px(1.5)),
            (2560 + 3840 - 570 - 36, 2100 - 198 - 36)
        );
        let tiny = PxRect {
            x: 10,
            y: 10,
            width: 100,
            height: 100,
        };
        assert_eq!(default_position(tiny, (380, 132), 24), (10, 10));
    }

    #[test]
    fn saved_positions_must_still_be_visible() {
        let screens = [WORK];
        assert!(is_on_screen((1500, 800), (380, 132), &screens));
        assert!(is_on_screen((1920 - 48, 1040 - 48), (380, 132), &screens));
        assert!(!is_on_screen((1920 - 47, 500), (380, 132), &screens));
        assert!(
            !is_on_screen((-3000, 200), (380, 132), &screens),
            "monitor unplugged"
        );
        assert!(!is_on_screen((0, 0), (380, 132), &[]));
    }

    #[test]
    fn expanding_at_the_bottom_grows_upwards() {
        let (x, y) = default_position(WORK, (380, 132), 24);
        assert_eq!(
            fit_after_resize((x, y), (380, 132), (380, 460), WORK, 24),
            (x, 1040 - 24 - 460)
        );
        // And back: the bottom edge stays where it was.
        assert_eq!(
            fit_after_resize((x, 1040 - 24 - 460), (380, 460), (380, 132), WORK, 24),
            (x, y)
        );
    }

    #[test]
    fn expanding_elsewhere_keeps_the_top_unless_it_would_overflow() {
        assert_eq!(
            fit_after_resize((100, 100), (380, 132), (380, 460), WORK, 24),
            (100, 100)
        );
        assert_eq!(
            fit_after_resize((100, 700), (380, 132), (380, 460), WORK, 24),
            (100, 1040 - 460)
        );
        assert_eq!(
            fit_after_resize((1700, 100), (380, 132), (380, 460), WORK, 24),
            (1920 - 380, 100)
        );
    }
}
