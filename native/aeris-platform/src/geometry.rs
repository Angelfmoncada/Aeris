//! Coordinate spaces. Physical pixels of the virtual desktop are the host's canonical space; the
//! wire uses points normalized to a specific frame; injection APIs may need their own scales.

use aeris_protocol::{Display, NormPoint, Point, Rect};

/// Where a frame came from and how its pixels map to the desktop.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameGeometry {
    /// Captured region in physical virtual-desktop pixels.
    pub region: Rect,
    /// Frame size in pixels (after scaling).
    pub width: u32,
    pub height: u32,
}

impl FrameGeometry {
    /// Frame pixels per physical pixel.
    pub fn scale(&self) -> f64 {
        if self.region.w <= 0.0 {
            return 1.0;
        }
        f64::from(self.width) / self.region.w
    }

    /// Normalized frame point -> physical pixel inside the captured region.
    pub fn to_physical(&self, p: NormPoint) -> Point {
        let r = self.region;
        let x = r.x + p.x.clamp(0.0, 1.0) * r.w;
        let y = r.y + p.y.clamp(0.0, 1.0) * r.h;
        // A normalized 1.0 would land one pixel past the region; keep it on the last pixel.
        Point {
            x: x.min(r.x + r.w - 1.0).floor(),
            y: y.min(r.y + r.h - 1.0).floor(),
        }
    }

    /// Physical pixel -> frame pixel (may be outside the frame).
    pub fn to_frame(&self, p: Point) -> (f64, f64) {
        let r = self.region;
        if r.w <= 0.0 || r.h <= 0.0 {
            return (0.0, 0.0);
        }
        (
            (p.x - r.x) / r.w * f64::from(self.width),
            (p.y - r.y) / r.h * f64::from(self.height),
        )
    }
}

/// Bounding box of all displays (the virtual desktop).
pub fn virtual_desktop(displays: &[Display]) -> Option<Rect> {
    let mut iter = displays.iter().map(|d| d.bounds);
    let first = iter.next()?;
    let (mut x1, mut y1) = (first.x, first.y);
    let (mut x2, mut y2) = (first.x + first.w, first.y + first.h);
    for b in iter {
        x1 = x1.min(b.x);
        y1 = y1.min(b.y);
        x2 = x2.max(b.x + b.w);
        y2 = y2.max(b.y + b.h);
    }
    Some(Rect::new(x1, y1, x2 - x1, y2 - y1))
}

/// The display that contains a physical point.
pub fn display_at(displays: &[Display], p: Point) -> Option<&Display> {
    displays.iter().find(|d| d.bounds.contains(p))
}

/// Physical point -> absolute input coordinates (0..=65535 across the virtual desktop), as used by
/// absolute mouse injection on Windows.
pub fn to_absolute_input(p: Point, desktop: Rect) -> (i32, i32) {
    fn axis(v: f64, origin: f64, size: f64) -> i32 {
        if size <= 1.0 {
            return 0;
        }
        let n = ((v - origin) * 65535.0 / (size - 1.0)).round();
        n.clamp(0.0, 65535.0) as i32
    }
    (
        axis(p.x, desktop.x, desktop.w),
        axis(p.y, desktop.y, desktop.h),
    )
}

/// A rect grown by `margin` on every side.
pub fn inflate(r: Rect, margin: f64) -> Rect {
    Rect::new(
        r.x - margin,
        r.y - margin,
        r.w + 2.0 * margin,
        r.h + 2.0 * margin,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(id: &str, x: f64, y: f64, w: f64, h: f64) -> Display {
        Display {
            id: id.into(),
            name: None,
            bounds: Rect::new(x, y, w, h),
            work_area: None,
            scale: 1.0,
            primary: x == 0.0 && y == 0.0,
        }
    }

    #[test]
    fn normalized_points_map_into_the_region() {
        let g = FrameGeometry {
            region: Rect::new(-1920.0, 0.0, 1920.0, 1080.0),
            width: 960,
            height: 540,
        };
        assert_eq!(g.scale(), 0.5);
        assert_eq!(
            g.to_physical(NormPoint { x: 0.0, y: 0.0 }),
            Point { x: -1920.0, y: 0.0 }
        );
        assert_eq!(
            g.to_physical(NormPoint { x: 0.5, y: 0.5 }),
            Point {
                x: -960.0,
                y: 540.0
            }
        );
        assert_eq!(
            g.to_physical(NormPoint { x: 1.0, y: 1.0 }),
            Point { x: -1.0, y: 1079.0 }
        );
        let (fx, fy) = g.to_frame(Point {
            x: -960.0,
            y: 540.0,
        });
        assert_eq!((fx, fy), (480.0, 270.0));
    }

    #[test]
    fn virtual_desktop_spans_all_displays() {
        let displays = [
            display("d1", 0.0, 0.0, 2560.0, 1440.0),
            display("d2", -1920.0, 200.0, 1920.0, 1080.0),
        ];
        let vd = virtual_desktop(&displays).expect("displays");
        assert_eq!(vd, Rect::new(-1920.0, 0.0, 4480.0, 1440.0));
        assert_eq!(
            display_at(&displays, Point { x: -10.0, y: 300.0 }).map(|d| d.id.as_str()),
            Some("d2")
        );
        assert!(display_at(&displays, Point { x: -10.0, y: 100.0 }).is_none()); // gap above d2
        assert!(virtual_desktop(&[]).is_none());
    }

    #[test]
    fn absolute_input_covers_the_desktop() {
        let vd = Rect::new(-1920.0, 0.0, 4480.0, 1440.0);
        assert_eq!(to_absolute_input(Point { x: -1920.0, y: 0.0 }, vd), (0, 0));
        assert_eq!(
            to_absolute_input(
                Point {
                    x: 2559.0,
                    y: 1439.0
                },
                vd
            ),
            (65535, 65535)
        );
        let (x, _) = to_absolute_input(Point { x: 0.0, y: 0.0 }, vd);
        assert_eq!(x, (1920.0_f64 * 65535.0 / 4479.0).round() as i32);
        assert_eq!(
            to_absolute_input(
                Point {
                    x: 99999.0,
                    y: -5.0
                },
                vd
            ),
            (65535, 0)
        );
    }
}
