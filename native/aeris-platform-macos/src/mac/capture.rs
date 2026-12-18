//! Screen capture through ScreenCaptureKit (macOS 14+). A region is captured display by display
//! (each at its own pixel scale) and composed into one sRGB BGRA image; Aeris's own app is
//! excluded from every filter, so its windows never appear even where `sharingType` is ignored.

use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::Duration;

use aeris_platform::{Bgra, ErrorKind, PlatformError};
use aeris_protocol::Rect;
use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGInterpolationQuality, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCRunningApplication, SCScreenshotManager,
    SCShareableContent, SCStreamConfiguration, SCWindow,
};

use super::display::{self, cg_rect};
use super::perm::require_screen_recording;
use super::process::own_pid;
use super::windows;
use crate::coords::{MAX_CAPTURE_PIXELS, plan_capture, window_id};

const CONTENT_TIMEOUT: Duration = Duration::from_secs(5);
const SHOT_TIMEOUT: Duration = Duration::from_secs(5);
/// kCVPixelFormatType_32BGRA ('BGRA').
const PIXEL_FORMAT_BGRA: u32 = 0x4247_5241;
/// SCStreamErrorUserDeclined: the person has not allowed screen recording.
const SC_USER_DECLINED: isize = -3801;
const BYTES_PER_PIXEL: usize = 4;

fn screenshot_error(error: Option<&NSError>, what: &str) -> PlatformError {
    match error {
        Some(e) if e.code() == SC_USER_DECLINED => PlatformError::new(
            ErrorKind::PermissionDenied,
            "macOS has not allowed Aeris to record the screen (System Settings > Privacy & \
             Security > Screen & System Audio Recording)",
        ),
        Some(e) => PlatformError::os(format!("{what}: {}", e.localizedDescription())),
        None => PlatformError::os(format!("{what}: no result")),
    }
}

/// The shareable content handed from ScreenCaptureKit's queue to the waiting thread.
struct Content(Retained<SCShareableContent>);

// SAFETY: the completion handler moves its only new reference to the waiting thread and keeps
// none; the content object is an immutable snapshot and is only used there afterwards.
unsafe impl Send for Content {}

/// What can be captured right now (on-screen windows only when `onscreen_only`).
fn shareable_content(onscreen_only: bool) -> Result<Retained<SCShareableContent>, PlatformError> {
    let (tx, rx) = mpsc::sync_channel::<Result<Content, PlatformError>>(1);
    let handler = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: both pointers are null or live objects for the duration of the handler;
            // retaining the content keeps it alive after the handler returns.
            let (content, error) = unsafe { (Retained::retain(content), error.as_ref()) };
            let result = match content {
                Some(content) => Ok(Content(content)),
                None => Err(screenshot_error(error, "listing what can be captured")),
            };
            let _ = tx.try_send(result);
        },
    );
    // SAFETY: the handler has the signature ScreenCaptureKit expects and is called once.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true,
            onscreen_only,
            &handler,
        );
    }
    match rx.recv_timeout(CONTENT_TIMEOUT) {
        Ok(result) => result.map(|c| c.0),
        Err(_) => Err(PlatformError::new(
            ErrorKind::Timeout,
            "ScreenCaptureKit did not list the screen content in time",
        )),
    }
}

/// One screenshot of `filter` as configured.
fn screenshot(
    filter: &SCContentFilter,
    config: &SCStreamConfiguration,
) -> Result<CFRetained<CGImage>, PlatformError> {
    let (tx, rx) = mpsc::sync_channel::<Result<CFRetained<CGImage>, PlatformError>>(1);
    let handler = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
        // SAFETY: both pointers are null or live objects for the duration of the handler;
        // retaining the image keeps it alive after the handler returns.
        let (image, error) = unsafe {
            (
                NonNull::new(image).map(|p| CFRetained::retain(p)),
                error.as_ref(),
            )
        };
        let result = image.ok_or_else(|| screenshot_error(error, "the screenshot failed"));
        let _ = tx.try_send(result);
    });
    // SAFETY: filter and configuration are complete; the handler has the expected signature and
    // is called once, on a ScreenCaptureKit queue.
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            filter,
            config,
            Some(&handler),
        );
    }
    rx.recv_timeout(SHOT_TIMEOUT).map_err(|_| {
        PlatformError::new(ErrorKind::Timeout, "the screenshot did not arrive in time")
    })?
}

/// Aeris's own app as ScreenCaptureKit lists it (empty when it has no windows).
fn own_apps(content: &SCShareableContent) -> Retained<NSArray<SCRunningApplication>> {
    let own = i64::from(own_pid());
    // SAFETY: reading the immutable application list of a shareable-content snapshot.
    let apps: Vec<Retained<SCRunningApplication>> = unsafe { content.applications() }
        .to_vec()
        .into_iter()
        // SAFETY: reading the pid of a listed application.
        .filter(|app| i64::from(unsafe { app.processID() }) == own)
        .collect();
    NSArray::from_retained_slice(&apps)
}

fn configuration(width: usize, height: usize) -> Retained<SCStreamConfiguration> {
    // SAFETY: a new configuration object, set up before it is used.
    unsafe {
        let config = SCStreamConfiguration::new();
        config.setWidth(width);
        config.setHeight(height);
        config.setPixelFormat(PIXEL_FORMAT_BGRA);
        config.setShowsCursor(false);
        config
    }
}

fn cg(r: Rect) -> CGRect {
    CGRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.w, r.h))
}

fn color_space() -> Result<CFRetained<CGColorSpace>, PlatformError> {
    // SAFETY: an immutable CFString constant exported by CoreGraphics.
    let srgb = unsafe { kCGColorSpaceSRGB };
    CGColorSpace::with_name(Some(srgb))
        .or_else(CGColorSpace::new_device_rgb)
        .ok_or_else(|| PlatformError::os("macOS could not create a color space"))
}

/// Draw images into one `width` x `height` BGRA image; each lands at its rect (output pixels,
/// origin top-left).
fn compose(
    width: usize,
    height: usize,
    parts: &[(CFRetained<CGImage>, Rect)],
) -> Result<Bgra, PlatformError> {
    let too_big = (width as f64) * (height as f64) > MAX_CAPTURE_PIXELS;
    let w = u32::try_from(width).ok().filter(|w| *w > 0 && !too_big);
    let h = u32::try_from(height).ok().filter(|h| *h > 0);
    let (Some(w), Some(h)) = (w, h) else {
        return Err(PlatformError::os(format!(
            "invalid capture size {width}x{height}"
        )));
    };
    let row = width * BYTES_PER_PIXEL;
    let mut data = vec![0u8; row * height];
    {
        let space = color_space()?;
        let info = CGImageAlphaInfo::NoneSkipFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        // SAFETY: `data` holds `height` rows of `row` bytes and outlives the context, which is
        // dropped at the end of this block.
        let context = unsafe {
            CGBitmapContextCreate(
                data.as_mut_ptr().cast(),
                width,
                height,
                8,
                row,
                Some(&space),
                info,
            )
        }
        .ok_or_else(|| PlatformError::os("macOS could not create a drawing surface"))?;
        CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::High);
        for (image, dest) in parts {
            // CoreGraphics puts the origin at the bottom-left corner.
            let flipped = Rect::new(dest.x, height as f64 - dest.y - dest.h, dest.w, dest.h);
            CGContext::draw_image(Some(&context), cg(flipped), Some(image));
        }
    }
    let (pixels, _) = data.as_chunks_mut::<BYTES_PER_PIXEL>();
    for pixel in pixels {
        pixel[3] = u8::MAX;
    }
    Bgra::new(w, h, data).map_err(|e| PlatformError::os(e.to_string()))
}

/// Pixels of a region of the desktop (global points); the image has the largest pixel scale of
/// the displays it touches, so it may be larger than the region in points.
pub(crate) fn capture_region(region: Rect) -> Result<Bgra, PlatformError> {
    require_screen_recording()?;
    let displays = display::active()?;
    let specs: Vec<(Rect, f64)> = displays.iter().map(|d| (d.bounds, d.scale)).collect();
    let plan = plan_capture(region, &specs).ok_or_else(|| {
        PlatformError::os(format!(
            "invalid capture region {}x{} at ({}, {})",
            region.w, region.h, region.x, region.y
        ))
    })?;
    let content = shareable_content(true)?;
    let excluded = own_apps(&content);
    let no_windows: Retained<NSArray<SCWindow>> = NSArray::new();
    // SAFETY: reading the immutable display list of a shareable-content snapshot.
    let sc_displays = unsafe { content.displays() }.to_vec();
    let mut shots = Vec::with_capacity(plan.parts.len());
    for part in &plan.parts {
        let id = displays
            .get(part.display)
            .map(|d| d.id)
            .ok_or_else(|| PlatformError::os("the display list changed during capture"))?;
        let sc_display = sc_displays
            .iter()
            // SAFETY: reading the id of a listed display.
            .find(|d| unsafe { d.displayID() } == id)
            .ok_or_else(|| PlatformError::os(format!("display {id} cannot be captured")))?;
        // SAFETY: a display filter over a listed display, excluding Aeris's own app.
        let filter = unsafe {
            SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(
                SCContentFilter::alloc(),
                sc_display,
                &excluded,
                &no_windows,
            )
        };
        let config = configuration(part.pixels.0, part.pixels.1);
        // SAFETY: the source rect is in the display's own points (origin at its top-left).
        unsafe { config.setSourceRect(cg(part.source)) };
        shots.push((screenshot(&filter, &config)?, part.dest));
    }
    compose(plan.width, plan.height, &shots)
}

/// Pixels of one window only (even when covered), and its frame in global points.
pub(crate) fn capture_window(number: u32) -> Result<(Bgra, Rect), PlatformError> {
    require_screen_recording()?;
    let content = shareable_content(false)?;
    // SAFETY: reading the immutable window list of a shareable-content snapshot.
    let window = unsafe { content.windows() }
        .to_vec()
        .into_iter()
        // SAFETY: reading the id of a listed window.
        .find(|w| unsafe { w.windowID() } == number)
        .ok_or_else(|| {
            PlatformError::new(
                ErrorKind::Stale,
                format!("window {} cannot be captured now", window_id(number)),
            )
        })?;
    // SAFETY: reading the owner of a listed window.
    let owner = unsafe { window.owningApplication() }
        // SAFETY: reading the pid of a listed application.
        .map(|app| unsafe { app.processID() });
    if owner.and_then(|pid| u32::try_from(pid).ok()) == Some(own_pid()) {
        return Err(PlatformError::new(
            ErrorKind::Denied,
            "Aeris never captures its own windows",
        ));
    }
    // SAFETY: a single-window filter over a listed window.
    let filter = unsafe {
        SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window)
    };
    // SAFETY: plain reads of the filter's geometry (macOS 14+).
    let (scale, content_rect) =
        unsafe { (f64::from(filter.pointPixelScale()), filter.contentRect()) };
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let width = (content_rect.size.width * scale).round().max(1.0) as usize;
    let height = (content_rect.size.height * scale).round().max(1.0) as usize;
    let config = configuration(width, height);
    // SAFETY: plain configuration setters on a new configuration object.
    unsafe {
        config.setIgnoreShadowsSingleWindow(true);
        config.setCaptureResolution(SCCaptureResolutionType::Best);
    }
    let image = screenshot(&filter, &config)?;
    let (w, h) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
    let pixels = compose(w, h, &[(image, Rect::new(0.0, 0.0, w as f64, h as f64))])?;
    let bounds = windows::by_number(number)
        .map(|w| w.bounds)
        // SAFETY: reading the frame of a listed window.
        .unwrap_or_else(|| cg_rect(unsafe { window.frame() }));
    Ok((pixels, bounds))
}
