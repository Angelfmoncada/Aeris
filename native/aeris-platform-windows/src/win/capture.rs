//! Screen and window capture with GDI. Windows marked WDA_EXCLUDEFROMCAPTURE (Aeris's own) are
//! left out by the OS. Protected content stays black: Aeris does not work around it.

use aeris_platform::{Bgra, PlatformError};
use aeris_protocol::Rect;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use super::util::{DpiScope, os_error, rect_from};

/// PW_RENDERFULLCONTENT: ask DWM for the composed content (works for GPU-rendered apps).
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);

/// A memory DC with a top-down 32-bit DIB selected; everything is released on drop.
struct DibCanvas {
    screen: HDC,
    mem: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl DibCanvas {
    fn new(width: i32, height: i32) -> Result<Self, PlatformError> {
        if width <= 0 || height <= 0 || width > 16_384 || height > 16_384 {
            return Err(PlatformError::os(format!(
                "invalid capture size {width}x{height}"
            )));
        }
        // SAFETY: GetDC(None) returns the screen DC; it is released in Drop.
        let screen = unsafe { GetDC(None) };
        if screen.is_invalid() {
            return Err(PlatformError::os("GetDC failed"));
        }
        // SAFETY: `screen` is a valid DC.
        let mem = unsafe { CreateCompatibleDC(Some(screen)) };
        if mem.is_invalid() {
            // SAFETY: releasing the DC obtained above.
            unsafe { ReleaseDC(None, screen) };
            return Err(PlatformError::os("CreateCompatibleDC failed"));
        }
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
            match unsafe { CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            {
                Ok(b) if !bits.is_null() => b,
                Ok(b) => {
                    // SAFETY: cleaning up objects created above.
                    unsafe {
                        let _ = DeleteObject(b.into());
                        let _ = DeleteDC(mem);
                        ReleaseDC(None, screen);
                    }
                    return Err(PlatformError::os("CreateDIBSection returned no pixels"));
                }
                Err(e) => {
                    // SAFETY: cleaning up objects created above.
                    unsafe {
                        let _ = DeleteDC(mem);
                        ReleaseDC(None, screen);
                    }
                    return Err(os_error("CreateDIBSection", &e));
                }
            };
        // SAFETY: selecting our bitmap into our memory DC; the previous object is restored in Drop.
        let previous = unsafe { SelectObject(mem, bitmap.into()) };
        Ok(Self {
            screen,
            mem,
            bitmap,
            previous,
            bits: bits.cast(),
            width,
            height,
        })
    }

    fn pixels(&self) -> Result<Bgra, PlatformError> {
        let len = self.width as usize * self.height as usize * 4;
        // SAFETY: `bits` points to the DIB section of exactly width*height 32-bit pixels, owned by
        // `bitmap`, which is alive while `self` is.
        let mut data = unsafe { std::slice::from_raw_parts(self.bits, len) }.to_vec();
        for px in data.as_chunks_mut::<4>().0 {
            px[3] = 255; // GDI leaves alpha undefined
        }
        Bgra::new(self.width as u32, self.height as u32, data)
            .map_err(|e| PlatformError::os(e.to_string()))
    }
}

impl Drop for DibCanvas {
    fn drop(&mut self) {
        // SAFETY: undoing exactly what `new` did, in reverse order, on handles we own.
        unsafe {
            SelectObject(self.mem, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.mem);
            ReleaseDC(None, self.screen);
        }
    }
}

/// Pixels of a region of the virtual desktop (physical pixels).
pub(crate) fn capture_region(region: Rect) -> Result<Bgra, PlatformError> {
    let _dpi = DpiScope::per_monitor();
    let (x, y) = (region.x.round() as i32, region.y.round() as i32);
    let (w, h) = (region.w.round() as i32, region.h.round() as i32);
    let canvas = DibCanvas::new(w, h)?;
    // SAFETY: both DCs are valid; the destination bitmap is w x h.
    unsafe {
        BitBlt(
            canvas.mem,
            0,
            0,
            w,
            h,
            Some(canvas.screen),
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        )
    }
    .map_err(|e| os_error("BitBlt", &e))?;
    canvas.pixels()
}

/// Pixels of one window only, even when other windows cover it.
pub(crate) fn capture_window(hwnd: HWND) -> Result<(Bgra, Rect), PlatformError> {
    let _dpi = DpiScope::per_monitor();
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out pointer.
    unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(|e| os_error("GetWindowRect", &e))?;
    let bounds = rect_from(rect);
    let canvas = DibCanvas::new(bounds.w as i32, bounds.h as i32)?;
    // SAFETY: valid window and memory DC sized to the window rect.
    let ok = unsafe { PrintWindow(hwnd, canvas.mem, PW_RENDERFULLCONTENT) };
    if !ok.as_bool() {
        return Err(PlatformError::os("PrintWindow failed"));
    }
    Ok((canvas.pixels()?, bounds))
}
