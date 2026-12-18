//! The GDI fallback: `BitBlt` for screen regions and `PrintWindow` for single windows. It serves
//! whatever the hardware backends cannot (no GPU, the secure desktop, a rotated monitor, a capture
//! thread that does not answer...), with the same sizes and coordinates.
//!
//! - A window capture covers the window's visible frame (DWM extended frame bounds), as Windows
//!   Graphics Capture does: the invisible resize borders are cropped away.
//! - The window's rects are read before and after the pixels; a window that moved or resized
//!   meanwhile is captured again, once, then refused as stale.

use aeris_platform::{Bgra, ErrorKind, PlatformError};
use aeris_protocol::Rect;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use super::capture::{Canvas, PixelRect, WINDOW_ATTEMPTS, check_size, frame_bounds};
use super::util::{DpiScope, os_error};

/// PW_RENDERFULLCONTENT: ask DWM for the composed content (works for GPU-rendered apps).
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);

/// The screen DC and a memory DC compatible with it; both released on drop.
struct Dcs {
    screen: HDC,
    mem: HDC,
}

impl Dcs {
    fn new() -> Result<Self, PlatformError> {
        // SAFETY: GetDC(None) returns the screen DC; it is released in Drop (or right below).
        let screen = unsafe { GetDC(None) };
        if screen.is_invalid() {
            return Err(PlatformError::os("GetDC failed"));
        }
        // SAFETY: `screen` is a valid DC.
        let mem = unsafe { CreateCompatibleDC(Some(screen)) };
        if mem.is_invalid() {
            // SAFETY: releases the screen DC obtained above.
            unsafe { ReleaseDC(None, screen) };
            return Err(PlatformError::os("CreateCompatibleDC failed"));
        }
        Ok(Self { screen, mem })
    }
}

impl Drop for Dcs {
    fn drop(&mut self) {
        // SAFETY: releases the two DCs `new` obtained; nothing is selected into `mem` any more.
        unsafe {
            let _ = DeleteDC(self.mem);
            ReleaseDC(None, self.screen);
        }
    }
}

/// A top-down 32-bit DIB section; deleted on drop.
struct Dib {
    bitmap: HBITMAP,
    bits: *mut u8,
}

impl Dib {
    fn new(dc: HDC, width: i32, height: i32) -> Result<Self, PlatformError> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // negative: top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: `info` describes a 32-bpp top-down DIB; `bits` receives the pixel pointer.
        let bitmap =
            unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
                .map_err(|e| os_error("CreateDIBSection", &e))?;
        let dib = Self {
            bitmap,
            bits: bits.cast(),
        };
        if dib.bits.is_null() {
            return Err(PlatformError::os("CreateDIBSection returned no pixels"));
        }
        Ok(dib)
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        // SAFETY: deletes the bitmap `new` created; it is no longer selected into any DC.
        let _ = unsafe { DeleteObject(self.bitmap.into()) };
    }
}

/// A memory DC with a top-down 32-bit DIB selected; everything is released on drop.
struct DibCanvas {
    /// What the memory DC held before the DIB; put back first on drop.
    previous: HGDIOBJ,
    // Field order matters: the DIB is deleted before its DCs are released.
    dib: Dib,
    dcs: Dcs,
    width: i32,
    height: i32,
}

impl DibCanvas {
    fn new(width: i32, height: i32) -> Result<Self, PlatformError> {
        check_size(width, height)?;
        let dcs = Dcs::new()?;
        let dib = Dib::new(dcs.mem, width, height)?;
        // SAFETY: selects our DIB into our memory DC; Drop selects the previous object back.
        let previous = unsafe { SelectObject(dcs.mem, dib.bitmap.into()) };
        if previous.is_invalid() {
            // NULL or HGDI_ERROR: nothing was selected; `dib` and `dcs` clean up on return.
            return Err(PlatformError::os("SelectObject failed"));
        }
        Ok(Self {
            previous,
            dib,
            dcs,
            width,
            height,
        })
    }

    /// The pixels of `area` (DIB coordinates), opaque.
    fn pixels(&self, area: PixelRect) -> Result<Bgra, PlatformError> {
        let whole = PixelRect {
            x: 0,
            y: 0,
            w: self.width,
            h: self.height,
        };
        if area.intersect(&whole) != Some(area) {
            return Err(PlatformError::os(
                "the area lies outside the captured pixels",
            ));
        }
        let stride = self.width as usize * 4;
        // SAFETY: `bits` points to the DIB section of exactly width*height 32-bit pixels, owned by
        // `dib`, which is alive while `self` is.
        let all =
            unsafe { std::slice::from_raw_parts(self.dib.bits, stride * self.height as usize) };
        let (start, len) = (area.x as usize * 4, area.w as usize * 4);
        let mut canvas = Canvas::black(area.w as u32, area.h as u32);
        let rows = all.chunks_exact(stride).skip(area.y as usize);
        for (y, row) in (0..area.h as u32).zip(rows) {
            canvas.put_row(0, y, &row[start..start + len]);
        }
        canvas.into_bgra()
    }
}

impl Drop for DibCanvas {
    fn drop(&mut self) {
        // SAFETY: puts back the object our DIB replaced in our own memory DC; the fields then drop
        // the DIB and release the DCs.
        unsafe { SelectObject(self.dcs.mem, self.previous) };
    }
}

/// Pixels of a region of the virtual desktop (physical pixels), with GDI.
pub(super) fn gdi_region(region: Rect) -> Result<Bgra, PlatformError> {
    let _dpi = DpiScope::per_monitor();
    let (x, y) = (region.x.round() as i32, region.y.round() as i32);
    let (w, h) = (region.w.round() as i32, region.h.round() as i32);
    let canvas = DibCanvas::new(w, h)?;
    // SAFETY: both DCs are valid; the destination bitmap is w x h.
    unsafe {
        BitBlt(
            canvas.dcs.mem,
            0,
            0,
            w,
            h,
            Some(canvas.dcs.screen),
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        )
    }
    .map_err(|e| os_error("BitBlt", &e))?;
    canvas.pixels(PixelRect { x: 0, y: 0, w, h })
}

/// The window rect (`GetWindowRect`) and the visible frame inside it: the DWM extended frame
/// bounds, or the window rect itself when DWM reports none.
fn window_rects(hwnd: HWND) -> Result<(PixelRect, PixelRect), PlatformError> {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out pointer.
    unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(|e| os_error("GetWindowRect", &e))?;
    let outer = PixelRect::from_win(rect);
    let frame = frame_bounds(hwnd)
        .and_then(|f| f.intersect(&outer))
        .unwrap_or(outer);
    Ok((outer, frame))
}

/// The whole window drawn by PrintWindow, cropped to its visible frame.
fn print_window(hwnd: HWND, outer: PixelRect, frame: PixelRect) -> Result<Bgra, PlatformError> {
    let canvas = DibCanvas::new(outer.w, outer.h)?;
    // SAFETY: a window handle and our memory DC, whose bitmap has the window rect's size.
    let ok = unsafe { PrintWindow(hwnd, canvas.dcs.mem, PW_RENDERFULLCONTENT) };
    if !ok.as_bool() {
        return Err(PlatformError::os("PrintWindow failed"));
    }
    canvas.pixels(frame.relative_to(&outer))
}

/// Pixels of one window only, even when other windows cover it, with PrintWindow; and the screen
/// rect they cover: the window's visible frame.
pub(super) fn gdi_window(hwnd: HWND) -> Result<(Bgra, Rect), PlatformError> {
    let _dpi = DpiScope::per_monitor();
    for _ in 0..WINDOW_ATTEMPTS {
        let before = window_rects(hwnd)?;
        let pixels = print_window(hwnd, before.0, before.1)?;
        if window_rects(hwnd)? == before {
            return Ok((pixels, before.1.to_rect()));
        }
    }
    Err(PlatformError::new(
        ErrorKind::Stale,
        "the window moved or resized while it was captured",
    ))
}
