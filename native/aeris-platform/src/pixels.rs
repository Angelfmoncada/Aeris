//! Captured pixels: area-average downscaling, encoding, change detection between thumbnails and
//! the pixel-patch check that keeps point actions from landing on content that changed.

use aeris_protocol::{ImageFormat, Rect};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, GrayImage, ImageEncoder, RgbImage};

#[derive(Debug, thiserror::Error)]
pub enum PixelError {
    #[error("pixel buffer has {got} bytes, expected {expected}")]
    BadLength { got: usize, expected: usize },
    #[error("empty image")]
    Empty,
    #[error("encoding failed: {0}")]
    Encode(String),
}

/// Top-down BGRA pixels, tightly packed (stride = width * 4), as screen capture APIs return them.
#[derive(Debug, Clone, PartialEq)]
pub struct Bgra {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Bgra {
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Result<Self, PixelError> {
        let expected = width as usize * height as usize * 4;
        if width == 0 || height == 0 {
            return Err(PixelError::Empty);
        }
        if data.len() != expected {
            return Err(PixelError::BadLength {
                got: data.len(),
                expected,
            });
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Paint a rectangle (pixels of this image, clipped to it) with one BGRA color. Used to hide
    /// windows of excluded apps before pixels leave the host.
    pub fn fill_rect(&mut self, x: i64, y: i64, w: i64, h: i64, bgra: [u8; 4]) {
        let x0 = x.clamp(0, i64::from(self.width)) as usize;
        let y0 = y.clamp(0, i64::from(self.height)) as usize;
        let x1 = x.saturating_add(w).clamp(0, i64::from(self.width)) as usize;
        let y1 = y.saturating_add(h).clamp(0, i64::from(self.height)) as usize;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let stride = self.width as usize * 4;
        for row in y0..y1 {
            let line = &mut self.data[row * stride + x0 * 4..row * stride + x1 * 4];
            for px in line.as_chunks_mut::<4>().0 {
                *px = bgra;
            }
        }
    }

    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.width as usize + x) * 4;
        [
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        ]
    }
}

/// Output size that fits `max_edge` without upscaling (aspect ratio kept, at least 1x1).
pub fn fit_size(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let longest = width.max(height);
    if max_edge == 0 || longest <= max_edge {
        return (width.max(1), height.max(1));
    }
    let scale = f64::from(max_edge) / f64::from(longest);
    let w = (f64::from(width) * scale).round().max(1.0) as u32;
    let h = (f64::from(height) * scale).round().max(1.0) as u32;
    (w, h)
}

/// Source contributions (index, weight) for each output position of an area-average resample.
fn taps(src: usize, dst: usize) -> Vec<Vec<(usize, f32)>> {
    let ratio = src as f64 / dst as f64;
    (0..dst)
        .map(|o| {
            let start = o as f64 * ratio;
            let end = ((o + 1) as f64 * ratio).min(src as f64);
            let mut list = Vec::with_capacity(ratio.ceil() as usize + 1);
            let mut i = start.floor() as usize;
            while (i as f64) < end && i < src {
                let lo = start.max(i as f64);
                let hi = end.min((i + 1) as f64);
                if hi > lo {
                    list.push((i, ((hi - lo) / (end - start)) as f32));
                }
                i += 1;
            }
            list
        })
        .collect()
}

/// Area-average downscale (no upscaling) from BGRA to RGB. Every source pixel contributes, so thin
/// text and lines survive better than with point sampling.
pub fn downscale_to_rgb(src: &Bgra, width: u32, height: u32) -> RgbImage {
    let (sw, sh) = (src.width as usize, src.height as usize);
    let (dw, dh) = (
        (width as usize).clamp(1, sw),
        (height as usize).clamp(1, sh),
    );
    let mut out = RgbImage::new(dw as u32, dh as u32);
    if dw == sw && dh == sh {
        for (x, y, px) in out.enumerate_pixels_mut() {
            let [b, g, r, _] = src.pixel(x as usize, y as usize);
            *px = image::Rgb([r, g, b]);
        }
        return out;
    }
    let rows = taps(sh, dh);
    let cols = taps(sw, dw);
    let mut acc = vec![0f32; sw * 3];
    for (oy, row_taps) in rows.iter().enumerate() {
        acc.iter_mut().for_each(|v| *v = 0.0);
        for &(sy, wy) in row_taps {
            let line = &src.data[sy * sw * 4..(sy + 1) * sw * 4];
            for (x, px) in line.as_chunks::<4>().0.iter().enumerate() {
                let a = &mut acc[x * 3..x * 3 + 3];
                a[0] += f32::from(px[2]) * wy;
                a[1] += f32::from(px[1]) * wy;
                a[2] += f32::from(px[0]) * wy;
            }
        }
        for (ox, col_taps) in cols.iter().enumerate() {
            let mut rgb = [0f32; 3];
            for &(sx, wx) in col_taps {
                rgb[0] += acc[sx * 3] * wx;
                rgb[1] += acc[sx * 3 + 1] * wx;
                rgb[2] += acc[sx * 3 + 2] * wx;
            }
            let to_u8 = |v: f32| v.round().clamp(0.0, 255.0) as u8;
            out.put_pixel(
                ox as u32,
                oy as u32,
                image::Rgb([to_u8(rgb[0]), to_u8(rgb[1]), to_u8(rgb[2])]),
            );
        }
    }
    out
}

/// Rec. 601 luma.
pub fn luma(rgb: &RgbImage) -> GrayImage {
    let mut out = GrayImage::new(rgb.width(), rgb.height());
    for (px, dst) in rgb.pixels().zip(out.pixels_mut()) {
        let [r, g, b] = px.0;
        let y = (299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) + 500) / 1000;
        dst.0 = [y as u8];
    }
    out
}

/// Encode RGB pixels as JPEG (quality 1..=100) or PNG.
pub fn encode(rgb: &RgbImage, format: ImageFormat, quality: u8) -> Result<Vec<u8>, PixelError> {
    let mut buf = Vec::with_capacity(rgb.as_raw().len() / 8);
    let (w, h) = rgb.dimensions();
    match format {
        ImageFormat::Jpeg => JpegEncoder::new_with_quality(&mut buf, quality.clamp(1, 100))
            .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8),
        ImageFormat::Png => {
            PngEncoder::new(&mut buf).write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
        }
    }
    .map_err(|e| PixelError::Encode(e.to_string()))?;
    Ok(buf)
}

/// Per-pixel luma difference that counts as "changed" (absorbs dithering and subpixel jitter).
pub const PIXEL_DELTA: u8 = 24;

/// Fraction of pixels whose luma changed by more than [`PIXEL_DELTA`]. Sizes must match.
pub fn change_fraction(a: &GrayImage, b: &GrayImage) -> Option<f64> {
    if a.dimensions() != b.dimensions() || a.as_raw().is_empty() {
        return None;
    }
    let changed = a
        .as_raw()
        .iter()
        .zip(b.as_raw())
        .filter(|(x, y)| x.abs_diff(**y) > PIXEL_DELTA)
        .count();
    Some(changed as f64 / a.as_raw().len() as f64)
}

/// Changed areas between two thumbnails as rects in the thumbnail's own pixels, on a coarse grid
/// (merged horizontally per grid row). At most `limit` rects.
pub fn dirty_cells(a: &GrayImage, b: &GrayImage, grid: u32, limit: usize) -> Vec<Rect> {
    if a.dimensions() != b.dimensions() || grid == 0 {
        return Vec::new();
    }
    let (w, h) = a.dimensions();
    let cw = w.div_ceil(grid).max(1);
    let ch = h.div_ceil(grid).max(1);
    let mut out = Vec::new();
    for gy in 0..h.div_ceil(ch) {
        let mut run: Option<(u32, u32)> = None;
        for gx in 0..=w.div_ceil(cw) {
            let changed = gx < w.div_ceil(cw) && {
                let (x0, y0) = (gx * cw, gy * ch);
                (y0..(y0 + ch).min(h)).any(|y| {
                    (x0..(x0 + cw).min(w)).any(|x| {
                        a.get_pixel(x, y).0[0].abs_diff(b.get_pixel(x, y).0[0]) > PIXEL_DELTA
                    })
                })
            };
            run = match (run, changed) {
                (None, true) => Some((gx, gx)),
                (Some((s, _)), true) => Some((s, gx)),
                (Some((s, e)), false) => {
                    let x = s * cw;
                    let right = ((e + 1) * cw).min(w);
                    let y = gy * ch;
                    out.push(Rect::new(
                        f64::from(x),
                        f64::from(y),
                        f64::from(right - x),
                        f64::from((y + ch).min(h) - y),
                    ));
                    if out.len() >= limit {
                        return out;
                    }
                    None
                }
                (None, false) => None,
            };
        }
    }
    out
}

/// Result of comparing the pixels around a point target with a fresh capture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatchCheck {
    /// Mean absolute luma difference (0..255).
    pub mean_diff: f64,
    /// Fraction of pixels that changed by more than [`PIXEL_DELTA`].
    pub changed_fraction: f64,
}

impl PatchCheck {
    /// Thresholds tolerate caret blinks and hover tints but catch a different control, a moved
    /// layout or a dialog on top.
    pub fn is_stale(&self) -> bool {
        self.changed_fraction > 0.15 || self.mean_diff > 20.0
    }
}

/// A square patch of the frame around `center` (frame pixels), clipped to the frame.
pub fn patch_bounds(
    frame_w: u32,
    frame_h: u32,
    center: (f64, f64),
    radius: u32,
) -> Option<(u32, u32, u32, u32)> {
    let r = f64::from(radius);
    let x0 = (center.0 - r).floor().max(0.0);
    let y0 = (center.1 - r).floor().max(0.0);
    let x1 = (center.0 + r).ceil().min(f64::from(frame_w));
    let y1 = (center.1 + r).ceil().min(f64::from(frame_h));
    (x1 > x0 && y1 > y0).then_some((x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// Compare the reference frame's luma inside `bounds` with a fresh patch of the same size.
pub fn compare_patch(
    reference: &GrayImage,
    bounds: (u32, u32, u32, u32),
    fresh: &GrayImage,
) -> Option<PatchCheck> {
    let (x0, y0, w, h) = bounds;
    if fresh.dimensions() != (w, h)
        || x0 + w > reference.width()
        || y0 + h > reference.height()
        || w == 0
        || h == 0
    {
        return None;
    }
    let mut total = 0u64;
    let mut changed = 0u64;
    for y in 0..h {
        for x in 0..w {
            let d = reference.get_pixel(x0 + x, y0 + y).0[0].abs_diff(fresh.get_pixel(x, y).0[0]);
            total += u64::from(d);
            if d > PIXEL_DELTA {
                changed += 1;
            }
        }
    }
    let n = f64::from(w) * f64::from(h);
    Some(PatchCheck {
        mean_diff: total as f64 / n,
        changed_fraction: changed as f64 / n,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, bgra: [u8; 4]) -> Bgra {
        Bgra::new(w, h, bgra.repeat((w * h) as usize)).expect("valid")
    }

    #[test]
    fn rejects_bad_buffers() {
        assert!(matches!(
            Bgra::new(2, 2, vec![0; 15]),
            Err(PixelError::BadLength { .. })
        ));
        assert!(matches!(Bgra::new(0, 2, vec![]), Err(PixelError::Empty)));
    }

    #[test]
    fn fill_rect_clips_to_the_image() {
        let mut img = solid(4, 3, [9, 9, 9, 255]);
        img.fill_rect(2, -5, 10, 7, [1, 2, 3, 4]);
        assert_eq!(img.pixel(1, 0), [9, 9, 9, 255]);
        assert_eq!(img.pixel(2, 0), [1, 2, 3, 4]);
        assert_eq!(img.pixel(3, 1), [1, 2, 3, 4]);
        assert_eq!(img.pixel(3, 2), [9, 9, 9, 255]);
        img.fill_rect(10, 10, 5, 5, [0; 4]);
        img.fill_rect(0, 0, 0, 3, [0; 4]);
        assert_eq!(img.pixel(0, 0), [9, 9, 9, 255]);
    }

    #[test]
    fn fits_without_upscaling() {
        assert_eq!(fit_size(3840, 2160, 1568), (1568, 882));
        assert_eq!(fit_size(800, 600, 1568), (800, 600));
        assert_eq!(fit_size(1080, 1920, 960), (540, 960));
        assert_eq!(fit_size(5000, 1, 100), (100, 1));
    }

    #[test]
    fn area_average_preserves_color_and_mean() {
        let img = downscale_to_rgb(&solid(97, 53, [10, 20, 30, 255]), 31, 17);
        assert_eq!(img.dimensions(), (31, 17));
        assert!(img.pixels().all(|p| p.0 == [30, 20, 10]));
        // checkerboard averages to mid grey
        let mut data = Vec::new();
        for y in 0..64u32 {
            for x in 0..64u32 {
                let v = if (x + y) % 2 == 0 { 255 } else { 0 };
                data.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let grey = downscale_to_rgb(&Bgra::new(64, 64, data).expect("valid"), 16, 16);
        assert!(grey.pixels().all(|p| (127..=128).contains(&p.0[0])));
    }

    #[test]
    fn same_size_only_swizzles() {
        let img = downscale_to_rgb(&solid(3, 2, [1, 2, 3, 4]), 3, 2);
        assert!(img.pixels().all(|p| p.0 == [3, 2, 1]));
    }

    #[test]
    fn encodes_jpeg_and_png() {
        let img = downscale_to_rgb(&solid(64, 32, [200, 100, 50, 255]), 32, 16);
        let jpeg = encode(&img, ImageFormat::Jpeg, 70).expect("jpeg");
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        let png = encode(&img, ImageFormat::Png, 0).expect("png");
        assert_eq!(&png[..4], b"\x89PNG");
        let back = image::load_from_memory(&png).expect("decodes").to_rgb8();
        assert_eq!(back, img);
    }

    #[test]
    fn detects_changes_and_dirty_cells() {
        let a = GrayImage::from_pixel(40, 20, image::Luma([100]));
        let mut b = a.clone();
        assert_eq!(change_fraction(&a, &b), Some(0.0));
        for y in 0..5 {
            for x in 30..40 {
                b.put_pixel(x, y, image::Luma([200]));
            }
        }
        assert_eq!(change_fraction(&a, &b), Some(50.0 / 800.0));
        let cells = dirty_cells(&a, &b, 4, 16);
        assert_eq!(cells, vec![Rect::new(30.0, 0.0, 10.0, 5.0)]);
        assert!(change_fraction(&a, &GrayImage::new(1, 1)).is_none());
    }

    #[test]
    fn patch_bounds_clip_to_the_frame() {
        assert_eq!(
            patch_bounds(100, 100, (98.0, 50.0), 8),
            Some((90, 42, 10, 16))
        );
        assert_eq!(patch_bounds(100, 100, (0.0, 0.0), 8), Some((0, 0, 8, 8)));
        assert!(patch_bounds(100, 100, (150.0, 150.0), 8).is_none());
    }

    #[test]
    fn patch_check_flags_real_changes_only() {
        let reference = GrayImage::from_pixel(200, 200, image::Luma([50]));
        let bounds = patch_bounds(200, 200, (100.0, 100.0), 24).expect("inside");
        assert_eq!(bounds, (76, 76, 48, 48));
        let tinted = GrayImage::from_pixel(48, 48, image::Luma([61])); // hover tint
        let check = compare_patch(&reference, bounds, &tinted).expect("comparable");
        assert!(!check.is_stale(), "{check:?}");
        let mut caret = tinted.clone();
        for y in 0..48 {
            caret.put_pixel(20, y, image::Luma([255])); // a caret blink: one column
        }
        assert!(
            !compare_patch(&reference, bounds, &caret)
                .expect("ok")
                .is_stale()
        );
        let dialog = GrayImage::from_pixel(48, 48, image::Luma([240]));
        assert!(
            compare_patch(&reference, bounds, &dialog)
                .expect("ok")
                .is_stale()
        );
        let mut half = GrayImage::from_pixel(48, 48, image::Luma([50]));
        for y in 0..48 {
            for x in 0..12 {
                half.put_pixel(x, y, image::Luma([200])); // a panel slid over a quarter of the patch
            }
        }
        assert!(
            compare_patch(&reference, bounds, &half)
                .expect("ok")
                .is_stale()
        );
        assert!(compare_patch(&reference, bounds, &GrayImage::new(3, 3)).is_none());
    }
}
