//! Windows as Quartz lists them (front to back, global points): app windows, the frontmost one,
//! the window under a point. Titles need the Screen Recording permission (else they are absent).

use aeris_protocol::{Point, Rect, WindowInfo};
use objc2_app_kit::NSWorkspace;
use objc2_core_foundation::CFString;
use objc2_core_graphics::{
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowAlpha,
    kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowName, kCGWindowNumber,
    kCGWindowOwnerName, kCGWindowOwnerPID,
};

use super::cf::{Dict, array_items, cfstr};
use super::display::CgDisplay;
use super::process;
use crate::coords::{best_display, display_id, window_id};

/// Layer of normal app windows (kCGNormalWindowLevel).
const NORMAL_LAYER: i64 = 0;
/// Layer of the menu bar (kCGMainMenuWindowLevel).
const MAIN_MENU_LAYER: i64 = 24;
/// Cursor, screen saver and assistive overlays (and above) are never click targets.
const OVERLAY_LAYER: i64 = 1000;
/// Owner name Quartz gives the window server's own windows.
const WINDOW_SERVER: &str = "Window Server";
/// Smallest app window worth listing (points).
const MIN_SIDE: f64 = 40.0;

/// One entry of the Quartz window list.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CgWindow {
    pub number: u32,
    pub pid: u32,
    pub owner: Option<String>,
    pub title: Option<String>,
    pub bounds: Rect,
    pub layer: i64,
    pub alpha: f64,
    pub onscreen: bool,
}

struct Keys {
    number: &'static CFString,
    pid: &'static CFString,
    owner: &'static CFString,
    name: &'static CFString,
    bounds: &'static CFString,
    layer: &'static CFString,
    alpha: &'static CFString,
    onscreen: &'static CFString,
}

fn keys() -> Keys {
    // SAFETY: immutable CFString constants exported by CoreGraphics.
    unsafe {
        Keys {
            number: kCGWindowNumber,
            pid: kCGWindowOwnerPID,
            owner: kCGWindowOwnerName,
            name: kCGWindowName,
            bounds: kCGWindowBounds,
            layer: kCGWindowLayer,
            alpha: kCGWindowAlpha,
            onscreen: kCGWindowIsOnscreen,
        }
    }
}

fn bounds_of(dict: &Dict) -> Option<Rect> {
    let x = dict.f64(&cfstr("X"))?;
    let y = dict.f64(&cfstr("Y"))?;
    let w = dict.f64(&cfstr("Width"))?;
    let h = dict.f64(&cfstr("Height"))?;
    Some(Rect::new(x, y, w, h))
}

fn entry(dict: &Dict, keys: &Keys) -> Option<CgWindow> {
    Some(CgWindow {
        number: u32::try_from(dict.i64(keys.number)?).ok()?,
        pid: u32::try_from(dict.i64(keys.pid)?).ok()?,
        owner: dict.string(keys.owner),
        title: dict.string(keys.name).filter(|t| !t.trim().is_empty()),
        bounds: bounds_of(&dict.dict(keys.bounds)?)?,
        layer: dict.i64(keys.layer).unwrap_or(NORMAL_LAYER),
        alpha: dict.f64(keys.alpha).unwrap_or(1.0),
        onscreen: dict.bool(keys.onscreen).unwrap_or(false),
    })
}

fn list(option: CGWindowListOption, relative_to: u32) -> Vec<CgWindow> {
    let Some(array) = CGWindowListCopyWindowInfo(option, relative_to) else {
        return Vec::new();
    };
    let keys = keys();
    array_items(&array)
        .into_iter()
        .filter_map(Dict::from_value)
        .filter_map(|d| entry(&d, &keys))
        .collect()
}

/// Every on-screen window (all layers), front to back.
pub(crate) fn onscreen() -> Vec<CgWindow> {
    list(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    )
}

/// Every on-screen window including the desktop (wallpaper and icons), front to back: what a
/// click can land on.
pub(crate) fn onscreen_with_desktop() -> Vec<CgWindow> {
    list(CGWindowListOption::OptionOnScreenOnly, kCGNullWindowID)
}

/// One window by number, on screen or not.
pub(crate) fn by_number(number: u32) -> Option<CgWindow> {
    list(CGWindowListOption::OptionIncludingWindow, number)
        .into_iter()
        .find(|w| w.number == number)
}

/// A normal, visible app window.
pub(crate) fn is_app_window(w: &CgWindow) -> bool {
    w.layer == NORMAL_LAYER
        && w.alpha > 0.0
        && w.bounds.w >= MIN_SIDE
        && w.bounds.h >= MIN_SIDE
        && w.owner.as_deref() != Some(WINDOW_SERVER)
}

/// The app whose menus and windows are active.
pub(crate) fn frontmost_app() -> Option<(u32, Option<String>)> {
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let pid = u32::try_from(app.processIdentifier()).ok()?;
    let name = app.localizedName().map(|n| n.to_string());
    Some((pid, name))
}

/// The menu bar is drawn by the window server but belongs to the frontmost app: it shows that
/// app's menus and clicks on it go to that app. Other window-server windows are left as they are
/// (another user, so the host refuses them).
pub(crate) fn attribute(mut w: CgWindow) -> CgWindow {
    if w.owner.as_deref() == Some(WINDOW_SERVER)
        && w.layer == MAIN_MENU_LAYER
        && let Some((pid, name)) = frontmost_app()
    {
        w.pid = pid;
        w.owner = name;
        w.title = Some("Menu bar".to_string());
    }
    w
}

/// First app window of the frontmost app, front to back.
pub(crate) fn focused_number(windows: &[CgWindow]) -> Option<u32> {
    let (pid, _) = frontmost_app()?;
    windows
        .iter()
        .find(|w| w.pid == pid && is_app_window(w))
        .map(|w| w.number)
}

/// The window that receives a click at `p`: skips invisible windows, cursor and overlay layers,
/// window-server decorations and Aeris windows that let clicks through.
pub(crate) fn hit<'a>(
    windows: &'a [CgWindow],
    p: Point,
    click_through: &dyn Fn(&CgWindow) -> bool,
) -> Option<&'a CgWindow> {
    windows.iter().find(|w| {
        w.bounds.contains(p)
            && w.alpha > 0.0
            && w.layer < OVERLAY_LAYER
            && (w.owner.as_deref() != Some(WINDOW_SERVER) || w.layer == MAIN_MENU_LAYER)
            && !click_through(w)
    })
}

pub(crate) fn info(w: &CgWindow, displays: &[CgDisplay], focused: Option<u32>) -> WindowInfo {
    let bounds: Vec<Rect> = displays.iter().map(|d| d.bounds).collect();
    WindowInfo {
        window_id: window_id(w.number),
        app: process::identity(w.pid, w.owner.as_deref()),
        title: w.title.clone(),
        bounds: w.bounds,
        display_id: best_display(w.bounds, &bounds).map(display_id),
        focused: Some(focused == Some(w.number)),
        minimized: w.onscreen.then_some(false),
        elevated: process::elevated(w.pid),
    }
}
