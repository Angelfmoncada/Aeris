//! A small window for the capture tests: four solid quadrants in its client area, in the
//! bottom-right corner of the primary monitor's work area. It is topmost but never takes focus or
//! input (WS_EX_NOACTIVATE, shown with SW_SHOWNOACTIVATE, minimized with SW_SHOWMINNOACTIVE),
//! pumps its own messages on its own thread and closes on drop. The tests only capture it: no
//! input, no mouse moves, nothing written to disk.
#![allow(dead_code)]

use std::cell::Cell;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use aeris_platform::Bgra;
use aeris_protocol::Rect;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GdiFlush,
    GetDC, GetMonitorInfoW, GetPixel, InvalidateRect, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, PAINTSTRUCT, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow, ReleaseDC,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GWLP_USERDATA, GetClientRect, GetMessageW,
    GetWindowLongPtrW, IsIconic, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    SHOW_WINDOW_CMD, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SendMessageW, SetWindowDisplayAffinity,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, WDA_NONE, WINDOW_DISPLAY_AFFINITY,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_PAINT,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP,
};
use windows::core::w;

/// Quadrant colors (RGB): top-left, top-right, bottom-left, bottom-right.
pub const PALETTES: [[(u8, u8, u8); 4]; 2] = [
    [(230, 30, 120), (30, 200, 70), (40, 70, 220), (250, 190, 20)],
    [(20, 160, 200), (200, 60, 40), (120, 220, 90), (90, 40, 160)],
];
/// Largest per-channel difference still counted as the same color.
pub const TOLERANCE: u8 = 8;
const MARGIN: i32 = 24;
const WAIT: Duration = Duration::from_secs(3);
const SET_PALETTE: u32 = WM_APP + 1;
const SET_AFFINITY: u32 = WM_APP + 2;
const REPAINT_NOW: u32 = WM_APP + 3;
const SET_SHOW: u32 = WM_APP + 4;

/// Physical pixels on this thread until dropped.
pub struct PhysicalPixels(DPI_AWARENESS_CONTEXT);

impl PhysicalPixels {
    pub fn new() -> Self {
        // SAFETY: changes only this thread's DPI awareness; restored on drop.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        // SAFETY: restores the context saved in `new`.
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

fn colorref((r, g, b): (u8, u8, u8)) -> COLORREF {
    COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
}

fn same(bgr: [u8; 3], (r, g, b): (u8, u8, u8)) -> bool {
    bgr[0].abs_diff(b) <= TOLERANCE
        && bgr[1].abs_diff(g) <= TOLERANCE
        && bgr[2].abs_diff(r) <= TOLERANCE
}

/// The quadrant (0..4) of (x, y) in a `width` x `height` area.
fn quadrant(x: i32, y: i32, width: i32, height: i32) -> usize {
    usize::from(x >= width / 2) + 2 * usize::from(y >= height / 2)
}

fn paint(hwnd: HWND) {
    // SAFETY: reads our own window's user data: the palette index.
    let palette = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }.unsigned_abs() % PALETTES.len();
    let mut client = RECT::default();
    // SAFETY: `client` is a valid out pointer for our own window.
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    let (cols, rows) = (
        [0, client.right / 2, client.right],
        [0, client.bottom / 2, client.bottom],
    );
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: standard WM_PAINT handling on our own window; each brush is deleted after use.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut ps);
        for (i, color) in PALETTES[palette].iter().enumerate() {
            let (col, row) = (i % 2, i / 2);
            let rect = RECT {
                left: cols[col],
                top: rows[row],
                right: cols[col + 1],
                bottom: rows[row + 1],
            };
            let brush = CreateSolidBrush(colorref(*color));
            FillRect(hdc, &rect, brush);
            let _ = DeleteObject(brush.into());
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

/// Store the palette index and repaint, now (and flush GDI) or at the next WM_PAINT.
fn repaint(hwnd: HWND, palette: WPARAM, now: bool) {
    // SAFETY: our own window's user data and update region, on its own thread.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, palette.0 as isize);
        if now {
            let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
            let _ = GdiFlush();
        } else {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        SET_PALETTE => {
            repaint(hwnd, wparam, false);
            LRESULT(0)
        }
        REPAINT_NOW => {
            repaint(hwnd, wparam, true);
            LRESULT(0)
        }
        SET_AFFINITY => {
            let affinity = WINDOW_DISPLAY_AFFINITY(wparam.0 as u32);
            // SAFETY: capture affinity of our own window.
            let ok = unsafe { SetWindowDisplayAffinity(hwnd, affinity) }.is_ok();
            LRESULT(isize::from(ok))
        }
        SET_SHOW => {
            // SAFETY: shows our own window in a state that never activates it.
            let _ = unsafe { ShowWindow(hwnd, SHOW_WINDOW_CMD(wparam.0 as i32)) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling of every other message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The primary monitor's bounds and work area, in physical pixels.
fn primary_monitor() -> (RECT, RECT) {
    let _px = PhysicalPixels::new();
    // SAFETY: (0, 0) is on the primary monitor; `info` is sized for GetMonitorInfoW.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        (info.rcMonitor, info.rcWork)
    }
}

/// The primary monitor's bounds in physical pixels.
pub fn primary_bounds() -> Rect {
    let (r, _) = primary_monitor();
    Rect::new(
        f64::from(r.left),
        f64::from(r.top),
        f64::from(r.right - r.left),
        f64::from(r.bottom - r.top),
    )
}

/// How the window looks: a bare popup or a regular window with a frame and a caption.
#[derive(Clone, Copy)]
struct Look {
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    width: i32,
    height: i32,
}

fn create(look: Look) -> Result<HWND, String> {
    // SAFETY: module handle of this test executable.
    let module = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: HINSTANCE(module.0),
        lpszClassName: w!("AerisCaptureTestPattern"),
        ..Default::default()
    };
    // SAFETY: registers our class; a second registration fails harmlessly.
    unsafe { RegisterClassW(&class) };
    let (_, work) = primary_monitor();
    // SAFETY: creates our own top-level window; it never activates.
    unsafe {
        CreateWindowExW(
            look.ex_style | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("AerisCaptureTestPattern"),
            w!("Aeris capture test"),
            look.style,
            work.right - look.width - MARGIN,
            work.bottom - look.height - MARGIN,
            look.width,
            look.height,
            None,
            None,
            Some(HINSTANCE(module.0)),
            None,
        )
    }
    .map_err(|e| e.to_string())
}

/// The client area of a window in screen coordinates.
fn client_on_screen(hwnd: HWND) -> RECT {
    let mut client = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: out pointers to locals, for our own window.
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
        let _ = ClientToScreen(hwnd, &mut origin);
    }
    RECT {
        left: origin.x,
        top: origin.y,
        right: origin.x + client.right,
        bottom: origin.y + client.bottom,
    }
}

fn run(look: Look, ready: &mpsc::Sender<Result<(isize, RECT), String>>) {
    let _px = PhysicalPixels::new();
    let hwnd = match create(look) {
        Ok(created) => created,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    // SAFETY: shows our own window without activating it.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    let _ = ready.send(Ok((hwnd.0 as isize, client_on_screen(hwnd))));
    let mut msg = MSG::default();
    // SAFETY: standard message loop of the thread that owns the window.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        // SAFETY: dispatching the message retrieved above.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub struct PatternWindow {
    hwnd: isize,
    /// The client area (where the pattern is) in screen coordinates. For the bare popup it is
    /// the whole window.
    client: RECT,
    palette: Cell<usize>,
    thread: Option<JoinHandle<()>>,
}

impl PatternWindow {
    /// A 128x128 pattern popup, once the screen shows it.
    pub fn show() -> Self {
        Self::sized(128)
    }

    /// A `size` x `size` pattern popup with no frame, once the screen shows it.
    pub fn sized(size: i32) -> Self {
        Self::open(Look {
            style: WS_POPUP,
            ex_style: WS_EX_TOOLWINDOW,
            width: size,
            height: size,
        })
    }

    /// A regular window (resize frame and caption) with the pattern in its client area.
    pub fn framed() -> Self {
        Self::open(Look {
            style: WS_OVERLAPPEDWINDOW,
            ex_style: WINDOW_EX_STYLE(0),
            width: 240,
            height: 200,
        })
    }

    fn open(look: Look) -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || run(look, &tx));
        let (hwnd, client) = rx
            .recv()
            .expect("the pattern window thread starts")
            .expect("the pattern window is created");
        let window = Self {
            hwnd,
            client,
            palette: Cell::new(0),
            thread: Some(thread),
        };
        window.wait_until(|w| w.screen_score() > 0.99, "the pattern to show on screen");
        window
    }

    pub fn raw(&self) -> isize {
        self.hwnd
    }

    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut core::ffi::c_void)
    }

    /// The window id the `Desktop` trait uses.
    pub fn id(&self) -> String {
        format!("w{}", self.hwnd as usize)
    }

    pub fn origin(&self) -> (i32, i32) {
        (self.client.left, self.client.top)
    }

    pub fn width(&self) -> i32 {
        self.client.right - self.client.left
    }

    pub fn height(&self) -> i32 {
        self.client.bottom - self.client.top
    }

    /// The pattern's screen rect in physical pixels (the whole window for the bare popup).
    pub fn rect(&self) -> Rect {
        Rect::new(
            f64::from(self.client.left),
            f64::from(self.client.top),
            f64::from(self.width()),
            f64::from(self.height()),
        )
    }

    /// The color the pattern shows at (x, y) of its own pixels.
    pub fn expected(&self, x: i32, y: i32) -> (u8, u8, u8) {
        PALETTES[self.palette.get()][quadrant(x, y, self.width(), self.height())]
    }

    /// Repaint with another palette and wait until the screen shows it.
    pub fn set_palette(&self, palette: usize) {
        // SAFETY: a message to our own window, handled by its thread.
        unsafe { SendMessageW(self.hwnd(), SET_PALETTE, Some(WPARAM(palette)), None) };
        self.palette.set(palette);
        self.wait_until(
            |w| w.screen_score() > 0.99,
            "the new palette to show on screen",
        );
    }

    /// Repaint with another palette right away: when this returns, the window has drawn it and
    /// flushed GDI, but the compositor may not have presented it yet. No waiting.
    pub fn repaint_now(&self, palette: usize) {
        // SAFETY: a message to our own window, handled by its thread before SendMessage returns.
        unsafe { SendMessageW(self.hwnd(), REPAINT_NOW, Some(WPARAM(palette)), None) };
        self.palette.set(palette);
    }

    /// Minimize the window without activating anything, and wait until it is minimized.
    pub fn minimize(&self) {
        let show = WPARAM(SW_SHOWMINNOACTIVE.0 as usize);
        // SAFETY: a message to our own window, handled by its thread.
        unsafe { SendMessageW(self.hwnd(), SET_SHOW, Some(show), None) };
        let minimized = |w: &Self| {
            // SAFETY: a read-only query on our own window.
            unsafe { IsIconic(w.hwnd()) }.as_bool()
        };
        self.wait_until(minimized, "the window to minimize");
    }

    /// Change the window's capture affinity (WDA_*) and wait until GDI shows the result.
    pub fn set_affinity(&self, affinity: WINDOW_DISPLAY_AFFINITY) {
        // SAFETY: a message to our own window, handled by its thread.
        let ok = unsafe {
            SendMessageW(
                self.hwnd(),
                SET_AFFINITY,
                Some(WPARAM(affinity.0 as usize)),
                None,
            )
        };
        assert_eq!(ok.0, 1, "SetWindowDisplayAffinity({}) failed", affinity.0);
        if affinity == WDA_NONE {
            self.wait_until(|w| w.screen_score() > 0.99, "the pattern to show again");
        } else {
            self.wait_hidden_from_gdi();
        }
    }

    /// Wait until GDI no longer shows the pattern (after the window was excluded elsewhere).
    pub fn wait_hidden_from_gdi(&self) {
        self.wait_until(
            |w| w.screen_score() < 0.01,
            "GDI to stop showing the pattern",
        );
    }

    fn wait_until(&self, done: impl Fn(&Self) -> bool, what: &str) {
        let deadline = Instant::now() + WAIT;
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    /// Share of the four quadrant centers that GDI reads from the screen with their color.
    fn screen_score(&self) -> f64 {
        let _px = PhysicalPixels::new();
        let (qx, qy) = (self.width() / 4, self.height() / 4);
        // SAFETY: the screen DC, released below.
        let hdc = unsafe { GetDC(None) };
        let mut hits = 0;
        for (x, y) in [(qx, qy), (3 * qx, qy), (qx, 3 * qy), (3 * qx, 3 * qy)] {
            // SAFETY: reads one screen pixel through the DC obtained above.
            let c = unsafe { GetPixel(hdc, self.client.left + x, self.client.top + y) }.0;
            let bgr = [
                ((c >> 16) & 0xFF) as u8,
                ((c >> 8) & 0xFF) as u8,
                (c & 0xFF) as u8,
            ];
            hits += usize::from(same(bgr, self.expected(x, y)));
        }
        // SAFETY: releases the DC obtained above.
        unsafe { ReleaseDC(None, hdc) };
        hits as f64 / 4.0
    }

    /// Share of the pattern's pixels that `pixels` (a capture whose top-left corner is at
    /// `origin` in screen pixels) shows with the pattern's colors.
    pub fn pattern_score(&self, pixels: &Bgra, origin: (i32, i32)) -> f64 {
        self.score(pixels, origin, |bgr, x, y| same(bgr, self.expected(x, y)))
    }

    /// Share of the pattern's pixels that `pixels` shows black.
    pub fn black_score(&self, pixels: &Bgra, origin: (i32, i32)) -> f64 {
        self.score(pixels, origin, |bgr, _, _| same(bgr, (0, 0, 0)))
    }

    fn score(
        &self,
        pixels: &Bgra,
        origin: (i32, i32),
        hit: impl Fn([u8; 3], i32, i32) -> bool,
    ) -> f64 {
        let (width, height) = (pixels.width() as i32, pixels.height() as i32);
        let mut hits = 0usize;
        for y in 0..self.height() {
            for x in 0..self.width() {
                let (cx, cy) = (
                    self.client.left + x - origin.0,
                    self.client.top + y - origin.1,
                );
                if cx < 0 || cy < 0 || cx >= width || cy >= height {
                    continue;
                }
                let i = (cy as usize * width as usize + cx as usize) * 4;
                let px = &pixels.data()[i..i + 3];
                hits += usize::from(hit([px[0], px[1], px[2]], x, y));
            }
        }
        hits as f64 / f64::from(self.width() * self.height())
    }
}

impl Drop for PatternWindow {
    fn drop(&mut self) {
        // SAFETY: asks our own window to close; its thread then leaves the message loop.
        let _ = unsafe { PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Share of pixels whose blue, green and red differ by at most `tolerance` between two captures
/// of the same size.
pub fn agreement(a: &Bgra, b: &Bgra, tolerance: u8) -> f64 {
    assert_eq!(
        (a.width(), a.height()),
        (b.width(), b.height()),
        "sizes differ"
    );
    let same = a
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.data().as_chunks::<4>().0)
        .filter(|(p, q)| {
            p[..3]
                .iter()
                .zip(&q[..3])
                .all(|(x, y)| x.abs_diff(*y) <= tolerance)
        })
        .count();
    same as f64 / (f64::from(a.width()) * f64::from(a.height()))
}

/// Every pixel has alpha 255.
pub fn opaque(pixels: &Bgra) -> bool {
    pixels.data().as_chunks::<4>().0.iter().all(|p| p[3] == 255)
}
