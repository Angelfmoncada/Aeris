//! Coordinate spaces and ids. Aeris works in macOS global points (origin at the top-left corner of
//! the main display, y down), the space of CGEvent, the window list and accessibility. AppKit
//! (NSScreen) uses Cocoa points instead (origin at the bottom-left corner of the main display,
//! y up). Captures are planned here: one part per display, resampled to the largest scale.
//! Portable so it is unit-tested everywhere.

use aeris_protocol::Rect;

/// Largest capture Aeris composes (pixels), far above any real desktop.
pub(crate) const MAX_CAPTURE_PIXELS: f64 = 120_000_000.0;

/// Global rect for a Cocoa rect (and back: the flip is its own inverse).
pub(crate) fn flip_y(rect: Rect, main_height: f64) -> Rect {
    Rect::new(rect.x, main_height - (rect.y + rect.h), rect.w, rect.h)
}

/// Display order of the protocol: by x, then by y (ids "d0", "d1", ...).
pub(crate) fn display_order(bounds: &[Rect]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..bounds.len()).collect();
    order.sort_by(|a, b| {
        let (ra, rb) = (bounds[*a], bounds[*b]);
        ra.x.total_cmp(&rb.x).then(ra.y.total_cmp(&rb.y))
    });
    order
}

pub(crate) fn display_id(index: usize) -> String {
    format!("d{index}")
}

pub(crate) fn window_id(number: u32) -> String {
    format!("w{number}")
}

/// The window number of a "w{n}" id (0 is never a window).
pub(crate) fn parse_window_id(id: &str) -> Option<u32> {
    let digits = id.strip_prefix('w')?;
    if digits.is_empty() || digits.len() > 10 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|n| *n != 0)
}

/// One display's share of a capture.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CapturePart {
    /// Index of the display in the list given to [`plan_capture`].
    pub display: usize,
    /// Source rect in the display's own points (origin at its top-left corner).
    pub source: Rect,
    /// Where the part lands in the output image, in output pixels.
    pub dest: Rect,
    /// Pixel size to ask the display for (its own scale).
    pub pixels: (usize, usize),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CapturePlan {
    pub width: usize,
    pub height: usize,
    /// Output pixels per point.
    pub scale: f64,
    pub parts: Vec<CapturePart>,
}

fn pixels(points: f64, scale: f64) -> usize {
    (points * scale).round().max(1.0) as usize
}

/// How to capture `region` (global points) from displays given as (bounds, scale). `None` when
/// the region is empty, touches no display, or is absurdly large.
pub(crate) fn plan_capture(region: Rect, displays: &[(Rect, f64)]) -> Option<CapturePlan> {
    if region.is_empty() || !region.w.is_finite() || !region.h.is_finite() {
        return None;
    }
    let hits: Vec<(usize, Rect, f64)> = displays
        .iter()
        .enumerate()
        .filter_map(|(i, (bounds, scale))| {
            let scale = if scale.is_finite() && *scale > 0.0 {
                *scale
            } else {
                1.0
            };
            region.intersect(bounds).map(|part| (i, part, scale))
        })
        .collect();
    let scale = hits.iter().map(|(_, _, s)| *s).fold(0.0_f64, f64::max);
    if hits.is_empty() || region.w * region.h * scale * scale > MAX_CAPTURE_PIXELS {
        return None;
    }
    let parts = hits
        .into_iter()
        .map(|(display, part, own_scale)| {
            let bounds = displays[display].0;
            CapturePart {
                display,
                source: Rect::new(part.x - bounds.x, part.y - bounds.y, part.w, part.h),
                dest: Rect::new(
                    ((part.x - region.x) * scale).round(),
                    ((part.y - region.y) * scale).round(),
                    (part.w * scale).round(),
                    (part.h * scale).round(),
                ),
                pixels: (pixels(part.w, own_scale), pixels(part.h, own_scale)),
            }
        })
        .collect();
    Some(CapturePlan {
        width: pixels(region.w, scale),
        height: pixels(region.h, scale),
        scale,
        parts,
    })
}

/// The display (index) holding most of `rect`.
pub(crate) fn best_display(rect: Rect, displays: &[Rect]) -> Option<usize> {
    displays
        .iter()
        .enumerate()
        .filter_map(|(i, d)| rect.intersect(d).map(|r| (i, r.w * r.h)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
        .or_else(|| {
            let c = rect.center();
            displays.iter().position(|d| d.contains(c))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flips_between_cocoa_and_global_points() {
        // A 1440x900 main display; a window 100 pt tall whose top is 50 pt below the top edge.
        let cocoa = Rect::new(10.0, 750.0, 300.0, 100.0);
        let global = flip_y(cocoa, 900.0);
        assert_eq!(global, Rect::new(10.0, 50.0, 300.0, 100.0));
        assert_eq!(flip_y(global, 900.0), cocoa);
        // A display above the main one has negative global y.
        let above = flip_y(Rect::new(0.0, 900.0, 1920.0, 1080.0), 900.0);
        assert_eq!(above.y, -1080.0);
    }

    #[test]
    fn orders_displays_by_x_then_y() {
        let bounds = [
            Rect::new(1440.0, 0.0, 1920.0, 1080.0),
            Rect::new(0.0, 0.0, 1440.0, 900.0),
            Rect::new(0.0, -1080.0, 1920.0, 1080.0),
        ];
        assert_eq!(display_order(&bounds), vec![2, 1, 0]);
        assert_eq!(display_id(2), "d2");
    }

    #[test]
    fn window_ids_round_trip_and_reject_junk() {
        assert_eq!(window_id(4321), "w4321");
        assert_eq!(parse_window_id("w4321"), Some(4321));
        for bad in [
            "",
            "w",
            "w0",
            "w-1",
            "w+1",
            "wabc",
            "x12",
            "w12 ",
            "w99999999999",
        ] {
            assert_eq!(parse_window_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn plans_a_retina_capture_in_display_points() {
        let displays = [(Rect::new(0.0, 0.0, 1512.0, 982.0), 2.0)];
        let plan = plan_capture(Rect::new(100.0, 50.0, 400.0, 300.0), &displays);
        let plan = plan.expect("a plan");
        assert_eq!((plan.width, plan.height), (800, 600));
        assert_eq!(plan.scale, 2.0);
        assert_eq!(plan.parts.len(), 1);
        let part = &plan.parts[0];
        assert_eq!(part.source, Rect::new(100.0, 50.0, 400.0, 300.0));
        assert_eq!(part.dest, Rect::new(0.0, 0.0, 800.0, 600.0));
        assert_eq!(part.pixels, (800, 600));
    }

    #[test]
    fn plans_across_displays_at_the_largest_scale() {
        let displays = [
            (Rect::new(0.0, 0.0, 1512.0, 982.0), 2.0),
            (Rect::new(1512.0, 0.0, 1920.0, 1080.0), 1.0),
        ];
        let region = Rect::new(1412.0, 100.0, 200.0, 100.0);
        let plan = plan_capture(region, &displays).expect("a plan");
        assert_eq!((plan.width, plan.height), (400, 200));
        assert_eq!(plan.parts.len(), 2);
        assert_eq!(plan.parts[0].dest, Rect::new(0.0, 0.0, 200.0, 200.0));
        assert_eq!(plan.parts[0].pixels, (200, 200));
        assert_eq!(plan.parts[1].source, Rect::new(0.0, 100.0, 100.0, 100.0));
        assert_eq!(plan.parts[1].dest, Rect::new(200.0, 0.0, 200.0, 200.0));
        assert_eq!(plan.parts[1].pixels, (100, 100));
    }

    #[test]
    fn refuses_empty_offscreen_or_huge_regions() {
        let displays = [(Rect::new(0.0, 0.0, 1440.0, 900.0), 2.0)];
        assert!(plan_capture(Rect::new(0.0, 0.0, 0.0, 10.0), &displays).is_none());
        assert!(plan_capture(Rect::new(5000.0, 0.0, 10.0, 10.0), &displays).is_none());
        assert!(plan_capture(Rect::new(0.0, 0.0, 1e6, 1e6), &displays).is_none());
        assert!(plan_capture(Rect::new(0.0, 0.0, f64::NAN, 1.0), &displays).is_none());
    }

    #[test]
    fn picks_the_display_with_most_of_a_window() {
        let displays = [
            Rect::new(0.0, 0.0, 1440.0, 900.0),
            Rect::new(1440.0, 0.0, 1920.0, 1080.0),
        ];
        assert_eq!(
            best_display(Rect::new(1300.0, 10.0, 400.0, 300.0), &displays),
            Some(1)
        );
        assert_eq!(
            best_display(Rect::new(10.0, 10.0, 100.0, 100.0), &displays),
            Some(0)
        );
        assert_eq!(
            best_display(Rect::new(-500.0, -500.0, 10.0, 10.0), &displays),
            None
        );
    }
}
