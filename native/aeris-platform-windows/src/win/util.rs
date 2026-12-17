//! Small helpers shared by the Windows modules.

use aeris_platform::PlatformError;
use aeris_protocol::Rect;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};

/// NUL-terminated UTF-16.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 buffer (up to the first NUL) -> String.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn hwnd_id(hwnd: HWND) -> String {
    format!("w{}", hwnd.0 as usize)
}

pub fn parse_hwnd(window_id: &str) -> Option<HWND> {
    let n: usize = window_id.strip_prefix('w')?.parse().ok()?;
    (n != 0).then_some(HWND(n as *mut core::ffi::c_void))
}

pub fn rect_from(r: RECT) -> Rect {
    Rect::new(
        f64::from(r.left),
        f64::from(r.top),
        f64::from(r.right - r.left),
        f64::from(r.bottom - r.top),
    )
}

pub fn os_error(context: &str, error: &windows_core::Error) -> PlatformError {
    PlatformError::os(format!("{context}: {}", error.message()))
}

pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Per-monitor-v2 DPI awareness for the current thread while alive, so every coordinate is in
/// physical pixels whatever the process default is.
pub struct DpiScope(DPI_AWARENESS_CONTEXT);

impl DpiScope {
    pub fn per_monitor() -> Self {
        // SAFETY: changes only the calling thread's DPI context; restored on drop.
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        Self(previous)
    }
}

impl Drop for DpiScope {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: restores the context returned by the matching SetThreadDpiAwarenessContext.
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_ids_roundtrip() {
        let hwnd = HWND(0x1234 as *mut core::ffi::c_void);
        assert_eq!(hwnd_id(hwnd), "w4660");
        assert_eq!(parse_hwnd("w4660"), Some(hwnd));
        assert_eq!(parse_hwnd("w0"), None);
        assert_eq!(parse_hwnd("x12"), None);
        assert_eq!(from_wide(&wide("héllo")), "héllo");
    }
}
