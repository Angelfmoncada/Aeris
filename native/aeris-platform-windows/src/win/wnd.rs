//! Top-level windows: enumeration, identity, activation and window commands.

use aeris_platform::{ErrorKind, PlatformError};
use aeris_protocol::{AppIdentity, Point, Rect, WindowCommand, WindowInfo};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW, SW_MAXIMIZE,
    SW_MINIMIZE, SW_RESTORE, SetForegroundWindow, ShowWindow, WM_CLOSE, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW, WindowFromPoint,
};
use windows_core::BOOL;

use super::display::Monitor;
use super::process::{is_elevated, process_info};
use super::util::{DpiScope, hwnd_id, parse_hwnd, rect_from};
use crate::roles::truncate_chars;

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the address of the Vec owned by `top_level()` during the synchronous call.
    let list = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
    list.push(hwnd);
    BOOL(1)
}

fn top_level() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes into `list`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize)) };
    list
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: DWMWA_CLOAKED writes a u32 into `cloaked`.
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    ok.is_ok() && cloaked != 0
}

/// Windows a user would see in the task switcher.
fn is_app_window(hwnd: HWND) -> bool {
    // SAFETY: read-only queries on a window handle from EnumWindows (invalid handles just fail).
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return false;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let owned = GetWindow(hwnd, GW_OWNER)
            .map(|o| !o.is_invalid())
            .unwrap_or(false);
        if ex & WS_EX_APPWINDOW.0 != 0 {
            return true;
        }
        if ex & WS_EX_TOOLWINDOW.0 != 0 || owned {
            return false;
        }
        GetWindowTextLengthW(hwnd) > 0
    }
}

fn title(hwnd: HWND) -> Option<String> {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is a valid output buffer.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if n <= 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buf[..n as usize]);
    Some(truncate_chars(&text, 200))
}

fn bounds(hwnd: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: DWMWA_EXTENDED_FRAME_BOUNDS writes a RECT (visible frame, without the shadow).
    let dwm = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if dwm.is_err() {
        // SAFETY: `rect` is a valid out pointer.
        unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    }
    Some(rect_from(rect))
}

pub(crate) fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out pointer.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub(crate) fn exists(hwnd: HWND) -> bool {
    // SAFETY: IsWindow accepts any value.
    unsafe { IsWindow(Some(hwnd)).as_bool() }
}

pub(crate) fn info(
    hwnd: HWND,
    monitors: &[Monitor],
    own_integrity: Option<u32>,
) -> Option<WindowInfo> {
    if !exists(hwnd) {
        return None;
    }
    let pid = pid_of(hwnd);
    let process = process_info(pid);
    // SAFETY: read-only queries on a live window.
    let (foreground, minimized, monitor) = unsafe {
        (
            GetForegroundWindow(),
            IsIconic(hwnd).as_bool(),
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
        )
    };
    Some(WindowInfo {
        window_id: hwnd_id(hwnd),
        app: AppIdentity {
            pid,
            process_start: process.start.clone(),
            process_name: if process.name.is_empty() {
                format!("pid{pid}")
            } else {
                process.name.clone()
            },
            exe_path: process.exe_path.as_deref().map(|p| truncate_chars(p, 1024)),
        },
        title: title(hwnd),
        bounds: bounds(hwnd)?,
        display_id: monitors
            .iter()
            .find(|m| m.handle == monitor)
            .map(|m| m.display.id.clone()),
        focused: Some(foreground == hwnd),
        minimized: Some(minimized),
        elevated: is_elevated(process.integrity, own_integrity),
    })
}

/// App windows, front to back (EnumWindows returns them in z-order).
pub(crate) fn list(monitors: &[Monitor], own_integrity: Option<u32>) -> Vec<WindowInfo> {
    let _dpi = DpiScope::per_monitor();
    top_level()
        .into_iter()
        .filter(|h| is_app_window(*h))
        .filter_map(|h| info(h, monitors, own_integrity))
        .collect()
}

pub(crate) fn foreground_hwnd() -> Option<HWND> {
    // SAFETY: no arguments.
    let hwnd = unsafe { GetForegroundWindow() };
    (!hwnd.is_invalid()).then_some(hwnd)
}

/// Top-level window under a physical point.
pub(crate) fn root_at(p: Point) -> Option<HWND> {
    let _dpi = DpiScope::per_monitor();
    let pt = POINT {
        x: p.x.round() as i32,
        y: p.y.round() as i32,
    };
    // SAFETY: plain queries.
    let hwnd = unsafe { WindowFromPoint(pt) };
    if hwnd.is_invalid() {
        return None;
    }
    // SAFETY: valid window from WindowFromPoint.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    Some(if root.is_invalid() { hwnd } else { root })
}

pub(crate) fn resolve(window_id: &str) -> Result<HWND, PlatformError> {
    parse_hwnd(window_id).filter(|h| exists(*h)).ok_or_else(|| {
        PlatformError::new(
            ErrorKind::Stale,
            format!("window {window_id} no longer exists"),
        )
    })
}

pub(crate) fn activate(hwnd: HWND) -> Result<(), PlatformError> {
    // SAFETY: window commands on a live window; failures are reported, never forced.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    for _ in 0..20 {
        if foreground_hwnd() == Some(hwnd) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err(PlatformError::unsupported(
        "Windows did not let Aeris bring the window to the front",
    ))
}

pub(crate) fn command(hwnd: HWND, command: WindowCommand) -> Result<(), PlatformError> {
    // SAFETY: standard window-manager requests on a live window.
    unsafe {
        match command {
            WindowCommand::Minimize => {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
            WindowCommand::Maximize => {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            }
            WindowCommand::Restore => {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            WindowCommand::Close => {
                PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))
                    .map_err(|e| PlatformError::os(format!("close: {}", e.message())))?;
            }
        }
    }
    Ok(())
}
