//! Desktop tests of each capture backend, run explicitly and one at a time:
//! `cargo test -p aeris-platform-windows --lib -- --ignored --test-threads=1 --nocapture`
//!
//! - They show a small topmost window that never takes focus in a corner of the primary monitor
//!   and capture it (and the primary display): no input, no mouse moves, nothing written to disk.
//! - Each backend is forced here, below the `Desktop` trait, so a GDI or PrintWindow fallback
//!   cannot hide a failure of Desktop Duplication or Windows Graphics Capture.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

#[path = "../../tests/support/pattern_window.rs"]
mod pattern_window;

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use aeris_platform::{Bgra, ErrorKind};
use aeris_protocol::Rect;
use pattern_window::{PatternWindow, PhysicalPixels, agreement, opaque, primary_bounds};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE,
};

use super::super::capture_wgc;
use super::super::d3d::{HwError, HwResult};
use super::{
    Canvas, Capturer, PixelRect, check_window, frame_bounds, gdi_region, gdi_window, monitor_rects,
    plan,
};

/// One desktop test at a time: a process may duplicate each output only once.
static DESKTOP: Mutex<()> = Mutex::new(());

fn desktop() -> (MutexGuard<'static, ()>, PhysicalPixels) {
    let guard = DESKTOP.lock().unwrap_or_else(PoisonError::into_inner);
    (guard, PhysicalPixels::new())
}

/// The capturer shared by every test of this process, so only one duplication per output exists.
fn capturer() -> &'static Capturer {
    static CAPTURER: OnceLock<Capturer> = OnceLock::new();
    CAPTURER.get_or_init(Capturer::start)
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

/// A region from Desktop Duplication only (no GDI), on the capture thread, as `Desktop::capture`
/// takes it: after `DwmFlush`.
fn dxgi(region: Rect) -> HwResult<Bgra> {
    let target = PixelRect::of_region(region).expect("a valid region");
    let monitors = monitor_rects().expect("the monitors");
    capturer()
        .call(move |hw| {
            let mut canvas = Canvas::black(target.w as u32, target.h as u32);
            let parts = plan(target, &monitors);
            if let Some((_, e)) = hw.duplicate(&parts, &mut canvas).into_iter().next() {
                return Err(e);
            }
            canvas
                .into_bgra()
                .map_err(|_| HwError::Unsupported("invalid size"))
        })
        .expect("the capture thread answers")
}

/// The same without `DwmFlush`: only to show what the flushes change.
fn dxgi_unflushed(region: Rect) -> HwResult<Bgra> {
    let target = PixelRect::of_region(region).expect("a valid region");
    let monitors = monitor_rects().expect("the monitors");
    capturer()
        .call(move |hw| {
            let mut canvas = Canvas::black(target.w as u32, target.h as u32);
            for part in plan(target, &monitors) {
                hw.screens.copy(&part, &mut canvas)?;
            }
            canvas
                .into_bgra()
                .map_err(|_| HwError::Unsupported("invalid size"))
        })
        .expect("the capture thread answers")
}

/// A window from Windows Graphics Capture only (no PrintWindow), on the capture thread.
fn wgc(raw: isize) -> HwResult<(Bgra, Rect)> {
    capturer()
        .call(move |hw| {
            // SAFETY: a read-only query on our own test window.
            let monitor = unsafe { MonitorFromWindow(hwnd(raw), MONITOR_DEFAULTTONEAREST) };
            let gpu = hw.screens.gpu_for(monitor.0 as isize)?;
            capture_wgc::capture_window(gpu, hwnd(raw))
        })
        .expect("the capture thread answers")
}

/// The whole primary monitor from Windows Graphics Capture, for the benchmark only.
fn wgc_monitor() -> HwResult<Bgra> {
    capturer()
        .call(|hw| {
            // SAFETY: a read-only query; (0, 0) is on the primary monitor.
            let monitor =
                unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
            let gpu = hw.screens.gpu_for(monitor.0 as isize)?;
            capture_wgc::capture_monitor(gpu, monitor)
        })
        .expect("the capture thread answers")
}

fn release_gpu() {
    capturer()
        .call(|hw| hw.screens.release())
        .expect("the capture thread answers");
}

fn release_captures() {
    capturer()
        .call(|hw| hw.screens.release_captures())
        .expect("the capture thread answers");
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures the screen"]
fn dxgi_and_gdi_agree_on_the_pattern_window() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    let hw = dxgi(window.rect()).expect("Desktop Duplication serves the window's region");
    let gdi = gdi_region(window.rect()).expect("GDI serves the same region");
    assert!(opaque(&hw));
    assert!(window.pattern_score(&hw, window.origin()) > 0.99);
    assert!(window.pattern_score(&gdi, window.origin()) > 0.99);
    assert!(agreement(&hw, &gdi, 8) > 0.99);
}

#[test]
#[ignore = "desktop: captures the primary display (kept in memory only)"]
fn dxgi_and_gdi_agree_on_the_primary_display() {
    let _desktop = desktop();
    let screen = primary_bounds();
    let mut best = 0.0f64;
    for _ in 0..3 {
        let hw = dxgi(screen).expect("Desktop Duplication serves the primary display");
        let gdi = gdi_region(screen).expect("GDI serves the primary display");
        assert_eq!((hw.width(), hw.height()), (gdi.width(), gdi.height()));
        assert!(opaque(&hw));
        best = best.max(agreement(&hw, &gdi, 8));
        if best > 0.95 {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    println!("primary display: {best:.4} of the pixels agree between DXGI and GDI");
    assert!(best > 0.90, "only {best:.4} of the pixels agree");
}

/// How many of `rounds` captures taken right after a synchronous repaint miss the new palette.
fn stale_captures(
    window: &PatternWindow,
    rounds: usize,
    capture: fn(Rect) -> HwResult<Bgra>,
) -> usize {
    (0..rounds)
        .filter(|round| {
            window.repaint_now((round + 1) % 2);
            let now = capture(window.rect()).expect("the region is captured");
            window.pattern_score(&now, window.origin()) <= 0.99
        })
        .count()
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures the screen"]
fn dxgi_serves_the_current_screen_never_a_stale_frame() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    for _ in 0..3 {
        let kept = dxgi(window.rect()).expect("Desktop Duplication serves the region");
        assert!(window.pattern_score(&kept, window.origin()) > 0.99);
    }
    // No waiting between the repaint and the capture: only the flushes make them agree.
    let unflushed = stale_captures(&window, 40, dxgi_unflushed);
    let gdi = stale_captures(&window, 40, |region| {
        gdi_region(region).map_err(|_| HwError::Unsupported("GDI failed"))
    });
    let stale = stale_captures(&window, 40, dxgi);
    println!(
        "captures right after a repaint that missed it: {unflushed}/40 from Desktop Duplication \
         without DwmFlush, {gdi}/40 from GDI, {stale}/40 from Desktop Duplication after DwmFlush"
    );
    assert_eq!(stale, 0, "a capture served a frame older than the request");
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures the screen"]
fn dxgi_leaves_out_excluded_windows() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    let before = dxgi(window.rect()).expect("Desktop Duplication serves the region");
    assert!(window.pattern_score(&before, window.origin()) > 0.99);
    window.set_affinity(WDA_EXCLUDEFROMCAPTURE);
    let after = dxgi(window.rect()).expect("Desktop Duplication serves the region");
    let score = window.pattern_score(&after, window.origin());
    println!("DXGI on an excluded window: pattern score {score:.3}");
    assert!(score < 0.05);
    let public = capturer()
        .region(window.rect())
        .expect("the public region path");
    assert!(window.pattern_score(&public, window.origin()) < 0.05);
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn wgc_and_printwindow_agree_on_the_pattern_window() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    let (pixels, rect) = wgc(window.raw()).expect("Windows Graphics Capture serves the window");
    let (printed, printed_rect) = gdi_window(window.hwnd()).expect("PrintWindow serves it too");
    assert_eq!(rect, window.rect());
    assert_eq!(printed_rect, window.rect());
    assert!(opaque(&pixels));
    assert!(window.pattern_score(&pixels, window.origin()) > 0.99);
    assert!(agreement(&pixels, &printed, 8) > 0.99);
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn wgc_leaves_out_excluded_windows() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    window.set_affinity(WDA_EXCLUDEFROMCAPTURE);
    let e = wgc(window.raw()).expect_err("Windows Graphics Capture delivers no frame");
    println!("WGC on an excluded window: no frame ({e})");
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn window_captures_leave_out_excluded_windows() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    window.set_affinity(WDA_EXCLUDEFROMCAPTURE);
    match gdi_window(window.hwnd()) {
        Ok((pixels, rect)) => {
            let score = window.pattern_score(&pixels, (rect.x as i32, rect.y as i32));
            println!("PrintWindow on an excluded window: pattern score {score:.3}");
            assert!(score < 0.05);
        }
        Err(e) => println!("PrintWindow on an excluded window: refused ({e})"),
    }
    let e = capturer()
        .window(window.hwnd())
        .expect_err("the public window path refuses an excluded window");
    assert_eq!(e.kind, ErrorKind::Denied, "{e}");
}

#[test]
#[ignore = "desktop: shows a small window in a corner, minimizes it (never activates it)"]
fn the_window_gate_refuses_excluded_and_minimized_windows() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    let refused = |what: &str| {
        let e = capturer().window(window.hwnd()).expect_err(what);
        assert_eq!(check_window(window.hwnd()), Err(e.clone()));
        e.kind
    };
    assert_eq!(check_window(window.hwnd()), Ok(()));
    // Protected content is captured (black), not refused: the OS hides it.
    window.set_affinity(WDA_MONITOR);
    assert_eq!(check_window(window.hwnd()), Ok(()));
    window.set_affinity(WDA_EXCLUDEFROMCAPTURE);
    assert_eq!(refused("an excluded window is refused"), ErrorKind::Denied);
    window.set_affinity(WDA_NONE);
    assert_eq!(check_window(window.hwnd()), Ok(()));
    window.minimize();
    assert_eq!(
        refused("a minimized window is refused"),
        ErrorKind::Unsupported
    );
}

#[test]
#[ignore = "desktop: shows a small window with a frame in a corner and captures it"]
fn window_captures_cover_the_visible_frame_on_both_paths() {
    let _desktop = desktop();
    let window = PatternWindow::framed();
    let mut outer = RECT::default();
    // SAFETY: an out pointer to a local, for our own test window.
    unsafe { GetWindowRect(window.hwnd(), &mut outer) }.expect("the window rect");
    let frame = frame_bounds(window.hwnd()).expect("DWM reports the visible frame");
    assert_ne!(
        frame,
        PixelRect::from_win(outer),
        "the window rect has invisible borders"
    );
    let (by_wgc, wgc_rect) = wgc(window.raw()).expect("Windows Graphics Capture serves it");
    let (printed, printed_rect) = gdi_window(window.hwnd()).expect("PrintWindow serves it");
    let (public, public_rect) = capturer().window(window.hwnd()).expect("the public path");
    for (pixels, rect) in [
        (&by_wgc, wgc_rect),
        (&printed, printed_rect),
        (&public, public_rect),
    ] {
        assert_eq!(rect, frame.to_rect());
        assert_eq!(
            (pixels.width(), pixels.height()),
            (frame.w as u32, frame.h as u32)
        );
        assert!(window.pattern_score(pixels, (frame.x, frame.y)) > 0.99);
    }
    println!(
        "framed window: WGC and PrintWindow agree on {:.4} of the frame",
        agreement(&by_wgc, &printed, 8)
    );
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn protected_windows_stay_black() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    // WDA_MONITOR is how an app asks for content protection: captures show no content.
    window.set_affinity(WDA_MONITOR);
    let hw = dxgi(window.rect()).expect("Desktop Duplication serves the region");
    let black = window.black_score(&hw, window.origin());
    println!("DXGI on a protected window: black score {black:.3}");
    assert!(black > 0.99);
    match wgc(window.raw()) {
        Ok((pixels, rect)) => {
            let origin = (rect.x as i32, rect.y as i32);
            let score = window.pattern_score(&pixels, origin);
            let black = window.black_score(&pixels, origin);
            println!("WGC on a protected window: pattern {score:.3}, black {black:.3}");
            assert!(score < 0.05);
        }
        Err(e) => println!("WGC on a protected window: no frame ({e})"),
    }
    if let Ok((pixels, rect)) = capturer().window(window.hwnd()) {
        let score = window.pattern_score(&pixels, (rect.x as i32, rect.y as i32));
        println!("public window path on a protected window: pattern score {score:.3}");
        assert!(score < 0.05);
    }
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn the_capture_thread_releases_what_it_holds_when_idle() {
    let _desktop = desktop();
    // The shared capturer gives its duplications up first: one per output and process.
    release_gpu();
    let capturer = Capturer::with_idle(Duration::from_millis(300), Duration::from_millis(1200));
    let window = PatternWindow::show();
    let pixels = capturer.region(window.rect()).expect("a region");
    assert!(window.pattern_score(&pixels, window.origin()) > 0.99);
    assert_eq!(capturer.holds_captures(), Some(true));
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        capturer.holds_captures(),
        Some(false),
        "no screen pixels kept when idle"
    );
    assert_eq!(
        capturer.holds_devices(),
        Some(true),
        "devices stay a little longer"
    );
    let (pixels, rect) = capturer.window(window.hwnd()).expect("a window");
    assert!(window.pattern_score(&pixels, (rect.x as i32, rect.y as i32)) > 0.99);
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        capturer.holds_captures(),
        Some(false),
        "no screen pixels kept when idle"
    );
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        capturer.holds_devices(),
        Some(false),
        "nothing kept after a long idle"
    );
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures the screen"]
fn dropping_a_capturer_releases_its_duplications() {
    let _desktop = desktop();
    // One duplication per output and process: the shared capturer gives its own up first.
    release_gpu();
    let window = PatternWindow::show();
    let local = Capturer::start();
    let pixels = local.region(window.rect()).expect("a region");
    assert!(window.pattern_score(&pixels, window.origin()) > 0.99);
    assert_eq!(local.holds_captures(), Some(true));
    drop(local);
    let shot = dxgi(window.rect()).expect("Desktop Duplication works once the other is gone");
    assert!(window.pattern_score(&shot, window.origin()) > 0.99);
}

/// Run `capture` 5 times on each of 4 threads at once.
fn in_parallel(capture: impl Fn() -> Bgra + Send + Copy + 'static) -> Vec<Bgra> {
    let workers: Vec<_> = (0..4)
        .map(|_| thread::spawn(move || (0..5).map(|_| capture()).collect::<Vec<_>>()))
        .collect();
    workers
        .into_iter()
        .flat_map(|w| w.join().expect("a worker"))
        .collect()
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn captures_from_many_threads() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    let (region, raw) = (window.rect(), window.raw());
    // Region captures first, window captures after: while Windows Graphics Capture reads a
    // window, the OS draws its capture border on screen, and a region capture taken at that
    // moment shows the border too.
    for shot in in_parallel(move || capturer().region(region).expect("a region")) {
        assert!(window.pattern_score(&shot, window.origin()) > 0.99);
    }
    for pixels in in_parallel(move || capturer().window(hwnd(raw)).expect("a window").0) {
        assert!(window.pattern_score(&pixels, window.origin()) > 0.99);
    }
    // A capture that made a caller wait past the timeout was served by the fallback, and the
    // hardware path then rests: that is a failure here, not a silent slowdown.
    assert!(
        capturer().holds_devices().is_some(),
        "the capture thread kept answering in time"
    );
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn region_captures_right_after_a_window_capture() {
    let _desktop = desktop();
    let window = PatternWindow::show();
    let r = window.rect();
    let around = Rect::new(r.x - 8.0, r.y - 8.0, r.w + 16.0, r.h + 16.0);
    let before = dxgi(around).expect("Desktop Duplication serves the region");
    wgc(window.raw()).expect("Windows Graphics Capture serves the window");
    let right_after = 1.0 - agreement(&before, &dxgi(around).expect("a region"), 8);
    thread::sleep(Duration::from_millis(250));
    let later = 1.0 - agreement(&before, &dxgi(around).expect("a region"), 8);
    println!(
        "pixels around the window that changed: {right_after:.4} right after, {later:.4} 250 ms later"
    );
    assert!(later < 0.01, "the capture border must not stay on screen");
}

// ------------------------------------------------------------------------------ benchmark

const RUNS: usize = 30;
const SLOW_RUNS: usize = 10;
/// Pause between captures, so the benchmark stays light on a machine in use.
const PAUSE: Duration = Duration::from_millis(20);

/// Nearest-rank p50 and p95 in milliseconds.
fn percentiles(mut ms: Vec<f64>) -> (f64, f64) {
    ms.sort_by(f64::total_cmp);
    let rank = |p: usize| ms[(p * ms.len()).div_ceil(100).max(1) - 1];
    (rank(50), rank(95))
}

fn time<T, E: std::fmt::Display>(
    runs: usize,
    before: impl Fn(),
    capture: impl Fn() -> Result<T, E>,
) -> (usize, f64, f64) {
    let mut ms = Vec::with_capacity(runs);
    for _ in 0..runs {
        before();
        let start = Instant::now();
        let result = capture();
        let elapsed = start.elapsed();
        if let Err(e) = &result {
            panic!("a capture failed: {e}");
        }
        std::hint::black_box(&result);
        ms.push(elapsed.as_secs_f64() * 1e3);
        thread::sleep(PAUSE);
    }
    let (p50, p95) = percentiles(ms);
    (runs, p50, p95)
}

#[test]
#[ignore = "desktop benchmark: prints p50/p95 per backend; run with --nocapture"]
fn bench_capture_backends() {
    let _desktop = desktop();
    let screen = primary_bounds();
    let small = PatternWindow::sized(64);
    let patch = small.rect();
    let full = format!("{}x{} display", screen.w, screen.h);
    let none = || {};
    let mut rows: Vec<(&str, String, (usize, f64, f64))> = Vec::new();
    rows.push((
        "GDI BitBlt",
        full.clone(),
        time(RUNS, none, || gdi_region(screen)),
    ));
    rows.push((
        "GDI BitBlt",
        "64x64".into(),
        time(RUNS, none, || gdi_region(patch)),
    ));
    dxgi(screen).expect("Desktop Duplication warms up");
    rows.push((
        "DXGI, duplication kept",
        full.clone(),
        time(RUNS, none, || dxgi(screen)),
    ));
    rows.push((
        "DXGI, duplication kept",
        "64x64".into(),
        time(RUNS, none, || dxgi(patch)),
    ));
    let unflushed = "DXGI, duplication kept, no DwmFlush";
    rows.push((
        unflushed,
        full.clone(),
        time(RUNS, none, || dxgi_unflushed(screen)),
    ));
    rows.push((
        unflushed,
        "64x64".into(),
        time(RUNS, none, || dxgi_unflushed(patch)),
    ));
    // SAFETY: no arguments; waits for DWM's next present.
    let flush = || unsafe { DwmFlush() };
    rows.push(("DwmFlush, one call", "-".into(), time(RUNS, none, flush)));
    let fresh = "DXGI, new duplication, device kept";
    rows.push((
        fresh,
        full.clone(),
        time(SLOW_RUNS, release_captures, || dxgi(screen)),
    ));
    rows.push((
        fresh,
        "64x64".into(),
        time(SLOW_RUNS, release_captures, || dxgi(patch)),
    ));
    let cold = "DXGI, new duplication and device";
    rows.push((
        cold,
        full.clone(),
        time(SLOW_RUNS, release_gpu, || dxgi(screen)),
    ));
    rows.push((
        cold,
        "64x64".into(),
        time(SLOW_RUNS, release_gpu, || dxgi(patch)),
    ));
    rows.push((
        "Desktop::capture",
        full.clone(),
        time(RUNS, none, || capturer().region(screen)),
    ));
    rows.push((
        "Desktop::capture",
        "64x64".into(),
        time(RUNS, none, || capturer().region(patch)),
    ));
    rows.push((
        "WGC one-shot",
        full.clone(),
        time(SLOW_RUNS, none, wgc_monitor),
    ));
    rows.push((
        "WGC one-shot",
        "64x64 window".into(),
        time(RUNS, none, || wgc(small.raw())),
    ));
    rows.push((
        "PrintWindow",
        "64x64 window".into(),
        time(RUNS, none, || gdi_window(small.hwnd())),
    ));
    rows.push((
        "Desktop::capture_window",
        "64x64 window".into(),
        time(RUNS, none, || capturer().window(small.hwnd())),
    ));
    println!("| Backend | Area | Runs | p50 (ms) | p95 (ms) |");
    println!("|---|---|---:|---:|---:|");
    for (backend, area, (runs, p50, p95)) in rows {
        println!("| {backend} | {area} | {runs} | {p50:.2} | {p95:.2} |");
    }
}
