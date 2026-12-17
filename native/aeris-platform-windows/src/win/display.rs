//! Monitors: bounds in physical pixels, work areas and scale factors.

use aeris_platform::PlatformError;
use aeris_protocol::Display;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows_core::BOOL;

use super::util::{DpiScope, from_wide, rect_from};

unsafe extern "system" fn collect(
    monitor: HMONITOR,
    _dc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: `data` is the address of the Vec passed by `monitors()`, alive for the whole
    // synchronous EnumDisplayMonitors call.
    let list = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
    list.push(monitor);
    BOOL(1)
}

pub(crate) struct Monitor {
    pub handle: HMONITOR,
    pub display: Display,
}

/// Monitors sorted left-to-right, top-to-bottom; ids `d0`, `d1`... follow that order.
pub(crate) fn monitors() -> Result<Vec<Monitor>, PlatformError> {
    let _dpi = DpiScope::per_monitor();
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only pushes into `handles`, which outlives the call.
    let ok = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut handles as *mut _ as isize),
        )
    };
    if !ok.as_bool() {
        return Err(PlatformError::os("EnumDisplayMonitors failed"));
    }
    let mut out = Vec::new();
    for handle in handles {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `info` is a MONITORINFOEXW with cbSize set, as GetMonitorInfoW requires.
        let ok = unsafe {
            GetMonitorInfoW(handle, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO)
        };
        if !ok.as_bool() {
            continue;
        }
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        // SAFETY: valid monitor handle and out pointers to locals.
        let scale =
            match unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } {
                Ok(()) => f64::from(dpi_x) / 96.0,
                Err(_) => 1.0,
            };
        out.push(Monitor {
            handle,
            display: Display {
                id: String::new(),
                name: Some(from_wide(&info.szDevice)),
                bounds: rect_from(info.monitorInfo.rcMonitor),
                work_area: Some(rect_from(info.monitorInfo.rcWork)),
                scale,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            },
        });
    }
    out.sort_by(|a, b| {
        let (ra, rb) = (a.display.bounds, b.display.bounds);
        ra.x.total_cmp(&rb.x).then(ra.y.total_cmp(&rb.y))
    });
    for (i, m) in out.iter_mut().enumerate() {
        m.display.id = format!("d{i}");
    }
    if out.is_empty() {
        return Err(PlatformError::os("no displays found"));
    }
    Ok(out)
}

pub(crate) fn displays() -> Result<Vec<Display>, PlatformError> {
    Ok(monitors()?.into_iter().map(|m| m.display).collect())
}
