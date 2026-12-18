//! Displays: the Quartz display list (global points and pixel scale) plus the names and work
//! areas only AppKit knows (read on the main thread, cached, optional).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use aeris_platform::PlatformError;
use aeris_protocol::{Display, Rect};
use objc2::rc::Retained;
use objc2_app_kit::NSScreen;
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode, CGError,
    CGGetActiveDisplayList, CGMainDisplayID,
};
use objc2_foundation::{NSNumber, NSString};

use super::main_thread::on_main;
use crate::coords::{display_id, display_order, flip_y};

const MAX_DISPLAYS: usize = 32;
/// How long AppKit details are trusted while the display layout stays the same.
const EXTRAS_TTL: Duration = Duration::from_secs(10);
const MAIN_THREAD_WAIT: Duration = Duration::from_millis(400);

/// One active display in Quartz terms.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CgDisplay {
    pub id: CGDirectDisplayID,
    /// Global points.
    pub bounds: Rect,
    /// Pixels per point.
    pub scale: f64,
    pub main: bool,
}

pub(crate) fn cg_rect(r: objc2_core_foundation::CGRect) -> Rect {
    Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height)
}

fn scale_of(id: CGDirectDisplayID) -> f64 {
    let mode = CGDisplayCopyDisplayMode(id);
    let points = CGDisplayMode::width(mode.as_deref());
    let pixels = CGDisplayMode::pixel_width(mode.as_deref());
    if points > 0 && pixels > 0 {
        pixels as f64 / points as f64
    } else {
        1.0
    }
}

/// Active displays in protocol order (index `i` is display "d{i}").
pub(crate) fn active() -> Result<Vec<CgDisplay>, PlatformError> {
    let mut ids = [0 as CGDirectDisplayID; MAX_DISPLAYS];
    let mut count = 0u32;
    // SAFETY: `ids` has room for MAX_DISPLAYS entries and `count` is a valid out pointer.
    let status =
        unsafe { CGGetActiveDisplayList(MAX_DISPLAYS as u32, ids.as_mut_ptr(), &mut count) };
    if status != CGError::Success {
        return Err(PlatformError::os(format!(
            "CGGetActiveDisplayList failed ({})",
            status.0
        )));
    }
    let main = CGMainDisplayID();
    let list: Vec<CgDisplay> = ids
        .iter()
        .take((count as usize).min(MAX_DISPLAYS))
        .map(|id| CgDisplay {
            id: *id,
            bounds: cg_rect(CGDisplayBounds(*id)),
            scale: scale_of(*id),
            main: *id == main,
        })
        .collect();
    if list.is_empty() {
        return Err(PlatformError::os("no displays found"));
    }
    let bounds: Vec<Rect> = list.iter().map(|d| d.bounds).collect();
    Ok(display_order(&bounds)
        .into_iter()
        .filter_map(|i| list.get(i).cloned())
        .collect())
}

/// Name and work area (global points) of each display AppKit knows, by display id.
type Extras = HashMap<CGDirectDisplayID, (Option<String>, Rect)>;

fn screen_number(screen: &NSScreen) -> Option<CGDirectDisplayID> {
    let description = screen.deviceDescription();
    let key = NSString::from_str("NSScreenNumber");
    let value = description.objectForKey(&key)?;
    let number: Retained<NSNumber> = value.downcast().ok()?;
    Some(number.unsignedIntValue())
}

fn read_extras(mtm: objc2::MainThreadMarker) -> Extras {
    let screens = NSScreen::screens(mtm);
    let Some(primary) = screens.firstObject() else {
        return Extras::new();
    };
    let main_height = primary.frame().size.height;
    screens
        .to_vec()
        .iter()
        .filter_map(|screen| {
            let id = screen_number(screen)?;
            let name = Some(screen.localizedName().to_string()).filter(|n| !n.trim().is_empty());
            let visible = flip_y(cg_rect(screen.visibleFrame()), main_height);
            Some((id, (name, visible)))
        })
        .collect()
}

type Signature = Vec<(CGDirectDisplayID, i64, i64, i64, i64)>;

fn signature(displays: &[CgDisplay]) -> Signature {
    displays
        .iter()
        .map(|d| {
            let b = d.bounds;
            (
                d.id,
                b.x.round() as i64,
                b.y.round() as i64,
                b.w.round() as i64,
                b.h.round() as i64,
            )
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct Displays {
    extras: Mutex<Option<(Instant, Signature, Extras)>>,
}

impl Displays {
    fn extras(&self, displays: &[CgDisplay]) -> Extras {
        let sig = signature(displays);
        if let Ok(cache) = self.extras.lock()
            && let Some((at, cached_sig, extras)) = cache.as_ref()
            && *cached_sig == sig
            && at.elapsed() < EXTRAS_TTL
        {
            return extras.clone();
        }
        // Without a main event loop the extras stay empty (and are retried after the TTL).
        let extras = on_main(MAIN_THREAD_WAIT, read_extras).unwrap_or_else(|e| {
            tracing::debug!("display names and work areas unavailable: {e}");
            Extras::new()
        });
        if let Ok(mut cache) = self.extras.lock() {
            *cache = Some((Instant::now(), sig, extras.clone()));
        }
        extras
    }

    pub(crate) fn list(&self) -> Result<Vec<Display>, PlatformError> {
        let displays = active()?;
        let extras = self.extras(&displays);
        Ok(displays
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let (name, work_area) = extras
                    .get(&d.id)
                    .map_or((None, None), |(n, w)| (n.clone(), Some(*w)));
                Display {
                    id: display_id(i),
                    name,
                    bounds: d.bounds,
                    work_area,
                    scale: d.scale,
                    primary: d.main,
                }
            })
            .collect())
    }
}

/// Display layout as ids, rounded bounds and scale (percent), to notice changes.
pub(crate) type Fingerprint = Vec<(CGDirectDisplayID, i64, i64, i64, i64, i64)>;

/// A fingerprint of the display layout, to notice changes (ids, bounds and scales).
pub(crate) fn layout_fingerprint() -> Option<Fingerprint> {
    let displays = active().ok()?;
    Some(
        displays
            .iter()
            .zip(signature(&displays))
            .map(|(d, (id, x, y, w, h))| (id, x, y, w, h, (d.scale * 100.0).round() as i64))
            .collect(),
    )
}
