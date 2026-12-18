//! Screen and window capture.
//!
//! - Regions come from Desktop Duplication (`capture_dxgi`) and single windows from Windows
//!   Graphics Capture (`capture_wgc`), both on one capture thread that owns every GPU object.
//! - GDI `BitBlt` and `PrintWindow` (`capture_gdi`) serve whatever those cannot: no GPU, the
//!   secure desktop, a rotated monitor, a thread that does not answer...
//! - The switch is invisible to callers: same sizes and coordinates, opaque BGRA pixels. A window
//!   capture covers the window's visible frame (DWM extended frame bounds) on every path.
//! - A region capture from Desktop Duplication first waits until the compositor has presented
//!   what was drawn before the request (`DwmFlush`, twice), so its frame is not older than the
//!   request, as with GDI.
//! - Windows marked WDA_EXCLUDEFROMCAPTURE (Aeris's own) are left out by the OS on every path,
//!   and `capture_window` refuses them outright, as it refuses minimized windows. Protected
//!   content stays black: Aeris does not work around it.
//! - Nothing captures in the background: duplications, kept frames and readback textures are
//!   released after [`IDLE_RELEASE`] without a request, devices after [`DEVICE_RELEASE`], and
//!   window sessions are one-shot.

use std::sync::{Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use aeris_platform::{Bgra, ErrorKind, PlatformError};
use aeris_protocol::Rect;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmFlush, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowDisplayAffinity, IsIconic, WDA_EXCLUDEFROMCAPTURE,
};

use super::capture_dxgi::Screens;
use super::capture_gdi::{gdi_region, gdi_window};
use super::capture_wgc;
use super::d3d::HwError;
use super::display;
use super::util::{DpiScope, os_error};

/// Largest capture edge in pixels: the limit the GDI path has always had.
const MAX_EDGE: i32 = 16_384;
/// Largest capture in pixels, whatever its shape: 256 MiB of BGRA.
const MAX_PIXELS: i64 = 64 * 1024 * 1024;
/// Window captures taken in all when the window keeps moving or resizing while it is read.
pub(super) const WINDOW_ATTEMPTS: usize = 2;
/// `DwmFlush` calls before a region is read from Desktop Duplication (see `settle_composition`).
const COMPOSITION_FLUSHES: usize = 2;
/// Duplications, kept frames and readback textures (everything that holds screen pixels) are
/// released after this long without a capture request, so nothing keeps watching the screen in
/// the background (invariant 8).
pub(super) const IDLE_RELEASE: Duration = Duration::from_secs(5);
/// Devices hold no pixels but take about 150 ms to create, so they stay this long.
pub(super) const DEVICE_RELEASE: Duration = Duration::from_secs(60);
/// How long a caller waits for the capture thread before GDI serves the request instead.
const CALL_TIMEOUT: Duration = Duration::from_secs(3);
/// After the capture thread fails to start or to answer, GDI serves every request this long.
const RESTART_COOLDOWN: Duration = Duration::from_secs(30);
/// How long dropping a [`Capturer`] waits for its thread to end and release what it holds.
const DROP_WAIT: Duration = Duration::from_secs(1);

// ------------------------------------------------------------------------------ pixel geometry

/// A capture of `w` x `h` pixels is possible: both edges in 1..=MAX_EDGE and at most
/// [`MAX_PIXELS`] in all.
pub(super) fn check_size(w: i32, h: i32) -> Result<(), PlatformError> {
    if w <= 0 || h <= 0 || w > MAX_EDGE || h > MAX_EDGE {
        return Err(PlatformError::os(format!("invalid capture size {w}x{h}")));
    }
    if i64::from(w) * i64::from(h) > MAX_PIXELS {
        return Err(PlatformError::os(format!(
            "capture too large: {w}x{h} is over {MAX_PIXELS} pixels"
        )));
    }
    Ok(())
}

/// A rectangle in whole physical pixels of the virtual desktop (or of a texture).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PixelRect {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
}

impl PixelRect {
    /// The pixels a capture request covers: its rect rounded, exactly as GDI has always sized it.
    pub(super) fn of_region(region: Rect) -> Result<Self, PlatformError> {
        let rect = Self {
            x: region.x.round() as i32,
            y: region.y.round() as i32,
            w: region.w.round() as i32,
            h: region.h.round() as i32,
        };
        check_size(rect.w, rect.h)?;
        Ok(rect)
    }

    pub(super) fn from_win(r: RECT) -> Self {
        Self {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        }
    }

    /// A monitor's bounds: whole physical pixels already, so rounding changes nothing.
    fn of_bounds(bounds: Rect) -> Self {
        Self {
            x: bounds.x.round() as i32,
            y: bounds.y.round() as i32,
            w: bounds.w.round() as i32,
            h: bounds.h.round() as i32,
        }
    }

    pub(super) fn to_rect(self) -> Rect {
        Rect::new(
            f64::from(self.x),
            f64::from(self.y),
            f64::from(self.w),
            f64::from(self.h),
        )
    }

    /// The overlap of two rects, when they share at least one pixel.
    pub(super) fn intersect(&self, other: &Self) -> Option<Self> {
        let x0 = i64::from(self.x).max(i64::from(other.x));
        let y0 = i64::from(self.y).max(i64::from(other.y));
        let x1 =
            (i64::from(self.x) + i64::from(self.w)).min(i64::from(other.x) + i64::from(other.w));
        let y1 =
            (i64::from(self.y) + i64::from(self.h)).min(i64::from(other.y) + i64::from(other.h));
        (x1 > x0 && y1 > y0).then(|| Self {
            x: x0 as i32,
            y: y0 as i32,
            w: (x1 - x0) as i32,
            h: (y1 - y0) as i32,
        })
    }

    /// The same pixels with `origin`'s top-left corner as (0, 0).
    pub(super) fn relative_to(&self, origin: &Self) -> Self {
        Self {
            x: self.x - origin.x,
            y: self.y - origin.y,
            ..*self
        }
    }
}

/// One monitor's share of a region capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Part {
    /// The monitor (its HMONITOR value) and its bounds.
    pub(super) monitor: isize,
    pub(super) screen: PixelRect,
    /// The pixels to read (virtual-desktop coordinates) and where they go in the output.
    pub(super) area: PixelRect,
    pub(super) at: (u32, u32),
}

/// Split a region among the monitors it touches. Pixels outside every monitor stay black.
pub(super) fn plan(target: PixelRect, monitors: &[(isize, PixelRect)]) -> Vec<Part> {
    monitors
        .iter()
        .filter_map(|&(monitor, screen)| {
            let area = target.intersect(&screen)?;
            // `area` lies inside `target`, so both offsets are in 0..=MAX_EDGE.
            let at = ((area.x - target.x) as u32, (area.y - target.y) as u32);
            Some(Part {
                monitor,
                screen,
                area,
                at,
            })
        })
        .collect()
}

/// Every monitor as (HMONITOR value, bounds in physical pixels).
pub(super) fn monitor_rects() -> Result<Vec<(isize, PixelRect)>, PlatformError> {
    Ok(display::monitors()?
        .iter()
        .map(|m| (m.handle.0 as isize, PixelRect::of_bounds(m.display.bounds)))
        .collect())
}

/// The visible frame of a window (DWM extended frame bounds: no invisible resize borders, no
/// shadow), in physical pixels whatever the thread's DPI awareness. `None` without one.
pub(super) fn frame_bounds(hwnd: HWND) -> Option<PixelRect> {
    let mut rect = RECT::default();
    // SAFETY: DWMWA_EXTENDED_FRAME_BOUNDS writes one RECT into `rect`; an invalid handle fails.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    let frame = PixelRect::from_win(rect);
    (frame.w > 0 && frame.h > 0).then_some(frame)
}

/// Output pixels: opaque black until a backend draws on them.
pub(super) struct Canvas {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Canvas {
    pub(super) fn black(width: u32, height: u32) -> Self {
        let pixels = width as usize * height as usize;
        Self {
            width,
            height,
            data: [0u8, 0, 0, 255].repeat(pixels),
        }
    }

    /// Copy one row of BGRA pixels to (x, y), clipped to the canvas; alpha becomes 255.
    pub(super) fn put_row(&mut self, x: u32, y: u32, row: &[u8]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let count = (row.len() / 4).min((self.width - x) as usize);
        let start = (y as usize * self.width as usize + x as usize) * 4;
        let line = &mut self.data[start..start + count * 4];
        line.copy_from_slice(&row[..count * 4]);
        for px in line.as_chunks_mut::<4>().0 {
            px[3] = 255; // GDI leaves alpha undefined, and some frames carry 0
        }
    }

    pub(super) fn paste(&mut self, at: (u32, u32), pixels: &Bgra) {
        let stride = pixels.width() as usize * 4;
        for (i, row) in pixels.data().chunks_exact(stride).enumerate() {
            self.put_row(at.0, at.1.saturating_add(i as u32), row);
        }
    }

    pub(super) fn into_bgra(self) -> Result<Bgra, PlatformError> {
        Bgra::new(self.width, self.height, self.data).map_err(|e| PlatformError::os(e.to_string()))
    }
}

// ------------------------------------------------------------------------------ guards

/// Refuse a window capture before any backend runs. A window marked WDA_EXCLUDEFROMCAPTURE
/// (Aeris's own, or one its app hid from capture) is refused as `Denied`, and so is any window
/// whose affinity cannot be read (fail closed). A minimized window shows nothing on screen, so it
/// has no screen rect to report: `Unsupported`.
pub(super) fn check_window(hwnd: HWND) -> Result<(), PlatformError> {
    let mut affinity = 0u32;
    // SAFETY: reads a window's display affinity into a local; any process may query it.
    unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) }
        .map_err(|e| os_error("GetWindowDisplayAffinity", &e))?;
    if affinity == WDA_EXCLUDEFROMCAPTURE.0 {
        return Err(PlatformError::new(
            ErrorKind::Denied,
            "the window is excluded from capture",
        ));
    }
    // SAFETY: a read-only query on a window handle.
    if unsafe { IsIconic(hwnd) }.as_bool() {
        return Err(PlatformError::new(
            ErrorKind::Unsupported,
            "the window is minimized",
        ));
    }
    Ok(())
}

/// Wait until the compositor has presented everything drawn before this call, and until Desktop
/// Duplication can deliver that present. One `DwmFlush` returns at the present, when the
/// duplication may still be a frame behind: on M1, region captures taken right after a repaint
/// missed it 25 times in 40 with one flush and never in 80 with two (GDI: never in 80).
fn settle_composition() {
    for _ in 0..COMPOSITION_FLUSHES {
        // SAFETY: no arguments; blocks this thread until DWM's next present.
        if let Err(e) = unsafe { DwmFlush() } {
            tracing::debug!(cause = %e, "DwmFlush failed; the capture reads the last presented frame");
            return;
        }
    }
}

// ------------------------------------------------------------------------------ capture thread

/// What the capture thread did with a request.
enum Outcome<T> {
    /// Pixels, or a final error, from the hardware path.
    Done(Result<T, PlatformError>),
    /// The hardware path could not serve it: GDI or PrintWindow will, on the caller's thread.
    Fallback,
}

/// GPU capture state. It lives on the capture thread only.
struct Hw {
    screens: Screens,
    /// COM is initialized for the multithreaded apartment on this thread (WinRT needs it).
    com: bool,
}

impl Hw {
    /// A region from Desktop Duplication, monitor by monitor; GDI fills the monitors it could
    /// not serve. `Fallback` when it served none of them.
    fn region(&mut self, target: PixelRect) -> Outcome<Bgra> {
        let Ok(screens) = monitor_rects() else {
            return Outcome::Fallback;
        };
        let parts = plan(target, &screens);
        if parts.is_empty() {
            return Outcome::Fallback;
        }
        let mut canvas = Canvas::black(target.w as u32, target.h as u32);
        let missing = self.duplicate(&parts, &mut canvas);
        if missing.len() == parts.len() {
            return Outcome::Fallback;
        }
        for (part, _) in &missing {
            match gdi_region(part.area.to_rect()) {
                Ok(pixels) => canvas.paste(part.at, &pixels),
                Err(e) => return Outcome::Done(Err(e)),
            }
        }
        Outcome::Done(canvas.into_bgra())
    }

    /// Copy every part from Desktop Duplication once the compositor has presented what was drawn
    /// before the request. Returns the parts it could not serve, with the reason.
    fn duplicate(&mut self, parts: &[Part], canvas: &mut Canvas) -> Vec<(Part, HwError)> {
        settle_composition();
        let mut missing = Vec::new();
        for part in parts {
            if let Err(e) = self.screens.copy(part, canvas) {
                tracing::debug!(cause = %e, "Desktop Duplication did not serve a monitor; GDI does");
                missing.push((*part, e));
            }
        }
        missing
    }

    /// One window from Windows Graphics Capture.
    fn window(&mut self, hwnd: HWND) -> Outcome<(Bgra, Rect)> {
        if !self.com {
            return Outcome::Fallback;
        }
        // SAFETY: a read-only query on a window handle; an invalid handle just fails.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let captured = self
            .screens
            .gpu_for(monitor.0 as isize)
            .and_then(|gpu| capture_wgc::capture_window(gpu, hwnd));
        match captured {
            Ok(pixels) => Outcome::Done(Ok(pixels)),
            Err(e) => {
                tracing::debug!(cause = %e, "Windows Graphics Capture did not serve a window; PrintWindow does");
                Outcome::Fallback
            }
        }
    }
}

type Job = Box<dyn FnOnce(&mut Hw) + Send>;

/// How long the capture thread keeps what it holds after the last request.
#[derive(Debug, Clone, Copy)]
struct Idle {
    captures: Duration,
    devices: Duration,
}

fn spawn(idle: Idle) -> Option<(mpsc::Sender<Job>, JoinHandle<()>)> {
    let (tx, rx) = mpsc::channel::<Job>();
    let started = std::thread::Builder::new()
        .name("aeris-capture".into())
        .spawn(move || serve(&rx, idle));
    match started {
        Ok(thread) => Some((tx, thread)),
        Err(e) => {
            tracing::debug!(cause = %e, "the capture thread did not start; GDI serves captures");
            None
        }
    }
}

/// The next request, or a timeout when something held is due for release before one arrives.
/// While nothing is held it just waits, with no timer.
fn next_job(
    jobs: &mpsc::Receiver<Job>,
    screens: &Screens,
    idle: Idle,
    last: Instant,
) -> Result<Job, mpsc::RecvTimeoutError> {
    let keep = if screens.holds_captures() {
        idle.captures
    } else if screens.holds_devices() {
        idle.devices
    } else {
        return jobs
            .recv()
            .map_err(|_| mpsc::RecvTimeoutError::Disconnected);
    };
    jobs.recv_timeout(keep.saturating_sub(last.elapsed()))
}

/// The capture thread: runs requests in order and releases what it holds once idle.
fn serve(jobs: &mpsc::Receiver<Job>, idle: Idle) {
    let _dpi = DpiScope::per_monitor();
    // SAFETY: COM for this thread in the multithreaded apartment (WinRT capture needs it);
    // balanced by CoUninitialize below when it succeeded.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut hw = Hw {
        screens: Screens::new(),
        com,
    };
    let mut last = Instant::now();
    loop {
        match next_job(jobs, &hw.screens, idle, last) {
            Ok(job) => {
                job(&mut hw);
                last = Instant::now();
            }
            Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() >= idle.devices => {
                hw.screens.release();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => hw.screens.release_captures(),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(hw);
    if com {
        // SAFETY: every COM object of this thread was dropped with `hw`.
        unsafe { CoUninitialize() };
    }
}

struct Slot {
    jobs: Option<mpsc::Sender<Job>>,
    /// The capture thread, kept after a stop too: no new one starts while the old one still runs
    /// (stuck in the OS, for example), so threads never pile up.
    thread: Option<JoinHandle<()>>,
    /// Bumped at each start, so a late timeout never stops a newer thread.
    generation: u64,
    /// No new thread before this instant (after a failed start or a thread that did not answer).
    retry_at: Option<Instant>,
}

impl Slot {
    /// Start a capture thread; the previous one, if any, has ended.
    fn start(&mut self, idle: Idle, now: Instant) {
        if let Some(ended) = self.thread.take() {
            let _ = ended.join();
        }
        match spawn(idle) {
            Some((jobs, thread)) => {
                self.jobs = Some(jobs);
                self.thread = Some(thread);
                self.retry_at = None;
            }
            None => self.retry_at = Some(now + RESTART_COOLDOWN),
        }
        self.generation += 1;
    }

    /// No thread serves requests, the cooldown is over and the previous thread has ended.
    fn due(&self, now: Instant) -> bool {
        self.jobs.is_none()
            && self.retry_at.is_none_or(|t| now >= t)
            && self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

/// Screen and window capture for [`super::WindowsDesktop`]: Desktop Duplication for regions and
/// Windows Graphics Capture for windows on one capture thread, GDI and PrintWindow as fallback.
pub(crate) struct Capturer {
    slot: Mutex<Slot>,
    idle: Idle,
}

impl Capturer {
    pub(crate) fn start() -> Self {
        Self::with_idle(IDLE_RELEASE, DEVICE_RELEASE)
    }

    pub(super) fn with_idle(captures: Duration, devices: Duration) -> Self {
        let idle = Idle { captures, devices };
        let mut slot = Slot {
            jobs: None,
            thread: None,
            generation: 0,
            retry_at: None,
        };
        slot.start(idle, Instant::now());
        Self {
            slot: Mutex::new(slot),
            idle,
        }
    }

    /// Pixels of a region of the virtual desktop (physical pixels): round(w) x round(h).
    pub(crate) fn region(&self, region: Rect) -> Result<Bgra, PlatformError> {
        let target = PixelRect::of_region(region)?;
        match self.call(move |hw| hw.region(target)) {
            Some(Outcome::Done(result)) => result,
            Some(Outcome::Fallback) | None => gdi_region(region),
        }
    }

    /// Pixels of one window and the screen rect (physical pixels) they cover: the window's
    /// visible frame. Windows excluded from capture and minimized windows are refused.
    pub(crate) fn window(&self, hwnd: HWND) -> Result<(Bgra, Rect), PlatformError> {
        check_window(hwnd)?;
        let raw = hwnd.0 as isize;
        match self.call(move |hw| hw.window(HWND(raw as *mut core::ffi::c_void))) {
            Some(Outcome::Done(result)) => result,
            Some(Outcome::Fallback) | None => gdi_window(hwnd),
        }
    }

    /// True while the capture thread holds screen pixels (duplications, frames, readback).
    #[cfg(test)]
    pub(super) fn holds_captures(&self) -> Option<bool> {
        self.call(|hw| hw.screens.holds_captures())
    }

    /// True while the capture thread holds devices.
    #[cfg(test)]
    pub(super) fn holds_devices(&self) -> Option<bool> {
        self.call(|hw| hw.screens.holds_devices())
    }

    /// Run `job` on the capture thread. `None` when the thread is unavailable or did not answer
    /// in time; the caller then uses GDI on its own thread.
    fn call<R: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Hw) -> R + Send + 'static,
    ) -> Option<R> {
        let (jobs, generation) = self.worker()?;
        let (tx, rx) = mpsc::sync_channel(1);
        let sent = jobs.send(Box::new(move |hw: &mut Hw| {
            let _ = tx.send(job(hw));
        }));
        if sent.is_err() {
            self.stop(generation);
            return None;
        }
        match rx.recv_timeout(CALL_TIMEOUT) {
            Ok(result) => Some(result),
            Err(_) => {
                tracing::debug!("the capture thread did not answer in time; GDI serves captures");
                self.stop(generation);
                None
            }
        }
    }

    /// The capture thread's queue, starting a new thread once that is due.
    fn worker(&self) -> Option<(mpsc::Sender<Job>, u64)> {
        let mut slot = self.slot.lock().ok()?;
        let now = Instant::now();
        if slot.due(now) {
            slot.start(self.idle, now);
        }
        let generation = slot.generation;
        slot.jobs.clone().map(|jobs| (jobs, generation))
    }

    /// Stop using the capture thread of `generation`. It ends on its own once its queue empties.
    fn stop(&self, generation: u64) {
        if let Ok(mut slot) = self.slot.lock()
            && slot.generation == generation
        {
            slot.jobs = None;
            slot.retry_at = Some(Instant::now() + RESTART_COOLDOWN);
        }
    }
}

impl Drop for Capturer {
    /// End the capture thread, which releases every GPU object it holds. A thread still busy in
    /// the OS after [`DROP_WAIT`] is left to end on its own.
    fn drop(&mut self) {
        let slot = self.slot.get_mut().unwrap_or_else(PoisonError::into_inner);
        slot.jobs = None;
        let Some(thread) = slot.thread.take() else {
            return;
        };
        let deadline = Instant::now() + DROP_WAIT;
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(x: i32, y: i32, w: i32, h: i32) -> PixelRect {
        PixelRect { x, y, w, h }
    }

    #[test]
    fn regions_round_like_gdi_and_reject_bad_sizes() {
        let r = PixelRect::of_region(Rect::new(10.4, -3.6, 63.5, 64.49)).expect("valid");
        assert_eq!(r, px(10, -4, 64, 64));
        for bad in [
            Rect::new(0.0, 0.0, 0.0, 10.0),
            Rect::new(0.0, 0.0, 10.0, -2.0),
            Rect::new(0.0, 0.0, 16_385.0, 1.0),
            Rect::new(0.0, 0.0, f64::NAN, 5.0),
        ] {
            let err = PixelRect::of_region(bad).expect_err("invalid");
            assert!(err.message.starts_with("invalid capture size"), "{err}");
        }
    }

    #[test]
    fn captures_are_capped_in_edge_and_area() {
        assert!(check_size(16_384, 4_096).is_ok(), "exactly 64 Mi pixels");
        let err = check_size(16_384, 4_097).expect_err("over the pixel cap");
        assert_eq!(
            err.message,
            "capture too large: 16384x4097 is over 67108864 pixels"
        );
        assert!(check_size(16_385, 1).is_err());
        assert!(check_size(1, 0).is_err());
        let huge = PixelRect::of_region(Rect::new(0.0, 0.0, 10_000.0, 10_000.0));
        assert!(
            huge.expect_err("too large")
                .message
                .starts_with("capture too large")
        );
    }

    #[test]
    fn rects_intersect_only_when_they_share_pixels() {
        let a = px(0, 0, 1920, 1080);
        assert_eq!(
            a.intersect(&px(1900, 1040, 64, 64)),
            Some(px(1900, 1040, 20, 40))
        );
        assert_eq!(a.intersect(&px(1920, 0, 10, 10)), None, "touching edges");
        assert_eq!(a.intersect(&px(-50, -50, 100, 100)), Some(px(0, 0, 50, 50)));
        assert_eq!(
            px(-1280, 0, 1280, 1024).intersect(&px(-10, 10, 20, 20)),
            Some(px(-10, 10, 10, 20))
        );
        assert_eq!(
            px(i32::MAX - 5, 0, 16, 16).intersect(&a),
            None,
            "no overflow"
        );
        assert_eq!(
            px(100, 50, 10, 10).relative_to(&px(100, 40, 5, 5)),
            px(0, 10, 10, 10)
        );
    }

    #[test]
    fn regions_split_across_monitors_and_gaps_stay_black() {
        // A monitor left of the primary one, and a gap below the smaller one.
        let left = (1, px(-1280, 0, 1280, 1024));
        let primary = (2, px(0, 0, 1920, 1080));
        let target = px(-100, 1000, 200, 100);
        let parts = plan(target, &[left, primary]);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].monitor, 1);
        assert_eq!(parts[0].area, px(-100, 1000, 100, 24));
        assert_eq!(parts[0].at, (0, 0));
        assert_eq!(parts[1].area, px(0, 1000, 100, 80));
        assert_eq!(parts[1].at, (100, 0));
        assert!(plan(px(5000, 5000, 10, 10), &[left, primary]).is_empty());
    }

    #[test]
    fn the_canvas_is_opaque_black_and_clips_what_is_drawn() {
        let mut canvas = Canvas::black(3, 2);
        canvas.put_row(1, 0, &[1, 2, 3, 0, 4, 5, 6, 7, 9, 9, 9, 9]); // 3 pixels, 2 fit
        canvas.put_row(0, 5, &[8, 8, 8, 8]); // outside: ignored
        let pixels = Bgra::new(1, 1, vec![10, 20, 30, 0]).expect("1x1");
        canvas.paste((0, 1), &pixels);
        let out = canvas.into_bgra().expect("3x2");
        assert_eq!(
            out.data(),
            &[
                0, 0, 0, 255, 1, 2, 3, 255, 4, 5, 6, 255, //
                10, 20, 30, 255, 0, 0, 0, 255, 0, 0, 0, 255,
            ]
        );
    }

    #[test]
    fn a_window_that_does_not_exist_is_refused() {
        // Handle value 1: never a window.
        let gone = HWND(std::ptr::dangling_mut());
        assert!(check_window(gone).is_err(), "fail closed");
        assert!(frame_bounds(gone).is_none());
    }
}

#[cfg(test)]
#[path = "capture_tests.rs"]
mod desktop_tests;
