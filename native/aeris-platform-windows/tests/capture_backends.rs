//! The public capture contract of `WindowsDesktop` on a real desktop, whatever backend serves
//! each call. Run explicitly and one at a time:
//! `cargo test -p aeris-platform-windows --test capture_backends -- --ignored --test-threads=1`
//!
//! The tests show a small topmost window that never takes focus in a corner of the primary
//! monitor and only capture: no input, no mouse moves, nothing written to disk.
#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::print_stdout)]

#[path = "support/pattern_window.rs"]
mod pattern_window;

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use aeris_platform::{Desktop, ErrorKind};
use aeris_platform_windows::WindowsDesktop;
use aeris_protocol::Rect;
use pattern_window::{PatternWindow, PhysicalPixels, opaque, primary_bounds};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_XVIRTUALSCREEN,
};

static DESKTOP: Mutex<()> = Mutex::new(());

/// One desktop test at a time, in physical pixels.
fn serial() -> (MutexGuard<'static, ()>, PhysicalPixels) {
    let guard = DESKTOP.lock().unwrap_or_else(PoisonError::into_inner);
    (guard, PhysicalPixels::new())
}

/// One `WindowsDesktop` per process, as the host uses it.
fn desktop() -> &'static WindowsDesktop {
    static ONE: OnceLock<WindowsDesktop> = OnceLock::new();
    ONE.get_or_init(|| WindowsDesktop::new().expect("the Windows desktop starts"))
}

fn origin(rect: Rect) -> (i32, i32) {
    (rect.x as i32, rect.y as i32)
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn regions_have_their_rounded_size_and_show_the_screen() {
    let _serial = serial();
    let desktop = desktop();
    let window = PatternWindow::show();
    let (x, y) = window.origin();
    let region = Rect::new(f64::from(x) + 0.4, f64::from(y) - 0.4, 127.6, 128.4);
    let shot = desktop.capture(region).expect("a region capture");
    assert_eq!((shot.width(), shot.height()), (128, 128));
    assert!(opaque(&shot));
    assert!(window.pattern_score(&shot, window.origin()) > 0.99);
    assert!(desktop.capture(Rect::new(0.0, 0.0, 0.0, 10.0)).is_err());
}

#[test]
#[ignore = "desktop: captures a strip at the right edge of the virtual screen (in memory only)"]
fn pixels_outside_every_monitor_are_black() {
    let _serial = serial();
    // SAFETY: plain system metrics queries.
    let right =
        unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let screen = primary_bounds();
    let region = Rect::new(f64::from(right - 32), screen.y + 100.0, 64.0, 64.0);
    let shot = desktop().capture(region).expect("a region capture");
    assert_eq!((shot.width(), shot.height()), (64, 64));
    let outside = shot
        .data()
        .as_chunks::<{ 64 * 4 }>()
        .0
        .iter()
        .flat_map(|row| row[32 * 4..].as_chunks::<4>().0)
        .all(|px| *px == [0, 0, 0, 255]);
    assert!(outside, "the half outside every monitor is opaque black");
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn excluded_windows_stay_out_of_capture_and_capture_window() {
    let _serial = serial();
    let desktop = desktop();
    let window = PatternWindow::show();
    let before = desktop.capture(window.rect()).expect("a region capture");
    assert!(window.pattern_score(&before, window.origin()) > 0.99);
    let (pixels, rect) = desktop
        .capture_window(&window.id())
        .expect("a window capture");
    assert!(window.pattern_score(&pixels, origin(rect)) > 0.99);

    desktop
        .exclude_from_capture(window.raw())
        .expect("the window is excluded");
    window.wait_hidden_from_gdi();
    let after = desktop.capture(window.rect()).expect("a region capture");
    let score = window.pattern_score(&after, window.origin());
    println!("capture over an excluded window: pattern score {score:.3}");
    assert!(score < 0.05);
    let e = desktop
        .capture_window(&window.id())
        .expect_err("capture_window refuses an excluded window");
    assert_eq!(e.kind, ErrorKind::Denied, "{e}");
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn window_captures_report_the_rect_their_pixels_cover() {
    let _serial = serial();
    let window = PatternWindow::show();
    let (pixels, rect) = desktop()
        .capture_window(&window.id())
        .expect("a window capture");
    assert_eq!(rect, window.rect());
    assert_eq!(
        (pixels.width(), pixels.height()),
        (rect.w as u32, rect.h as u32)
    );
    assert!(opaque(&pixels));
    assert!(window.pattern_score(&pixels, origin(rect)) > 0.99);
}

/// Run `capture` 5 times on each of 4 threads at once.
fn in_parallel<T: Send + 'static>(capture: impl Fn() -> T + Send + Sync + 'static) -> Vec<T> {
    let capture = Arc::new(capture);
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let capture = Arc::clone(&capture);
            std::thread::spawn(move || (0..5).map(|_| capture()).collect::<Vec<_>>())
        })
        .collect();
    workers
        .into_iter()
        .flat_map(|w| w.join().expect("a worker"))
        .collect()
}

#[test]
#[ignore = "desktop: shows a small window in a corner and captures it"]
fn captures_from_many_threads_agree() {
    let _serial = serial();
    let window = PatternWindow::show();
    let region = window.rect();
    let id = window.id();
    // Region captures first, window captures after: while a window capture runs, the OS may draw
    // its capture border around the window, and a region capture taken then shows the border.
    for shot in in_parallel(move || desktop().capture(region).expect("a region capture")) {
        assert!(window.pattern_score(&shot, window.origin()) > 0.99);
    }
    let windows = in_parallel(move || desktop().capture_window(&id).expect("a window capture"));
    for (pixels, rect) in windows {
        assert!(window.pattern_score(&pixels, origin(rect)) > 0.99);
    }
}
