//! The Windows implementation of [`Desktop`]: screen capture (Desktop Duplication, Windows
//! Graphics Capture, GDI fallback), WASAPI microphone and speaker, UI Automation, SendInput,
//! low-level hooks and hotkeys, the shell launcher and SAPI speech.

mod audio;
mod capture;
mod capture_dxgi;
mod capture_gdi;
mod capture_wgc;
mod d3d;
mod display;
mod events;
mod input;
mod launch;
mod process;
mod speaker;
mod speech;
mod uia;
mod util;
mod variant;
mod wnd;

use aeris_platform::{
    AudioDevice, Bgra, Desktop, ElementOp, ElementProbe, EventSink, KeyCombo, MicSink, MicStream,
    PlatformError, SpeakerStream, TreeLimits,
};
use aeris_protocol::{
    ActVia, Display, ElementSnapshot, MouseButton, Point, Rect, ScrollDirection, WindowCommand,
    WindowInfo,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};

pub use input::INJECT_TAG;

type Result<T> = std::result::Result<T, PlatformError>;

/// Windows desktop for the Aeris host. Create one per process.
pub struct WindowsDesktop {
    uia: uia::Uia,
    injector: input::Injector,
    events: events::EventThread,
    speech: speech::Speech,
    launcher: launch::Launcher,
    /// Screen and window capture (Desktop Duplication, Windows Graphics Capture, GDI fallback).
    capturer: capture::Capturer,
    /// Integrity level of Aeris itself: windows above it are never sent input (UIPI).
    own_integrity: Option<u32>,
}

impl WindowsDesktop {
    pub fn new() -> Result<Self> {
        // SAFETY: process-wide DPI awareness so every coordinate is physical; it fails harmlessly
        // when the application manifest already chose it.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        Ok(Self {
            uia: uia::Uia::start()?,
            injector: input::Injector::default(),
            events: events::EventThread::start()?,
            speech: speech::Speech::new(),
            launcher: launch::Launcher::default(),
            capturer: capture::Capturer::start(),
            own_integrity: process::own_integrity(),
        })
    }

    /// Names of the installed Windows voices, for the voice picker.
    pub fn voice_names(&self) -> Vec<String> {
        speech::Speech::voice_names()
    }

    fn info(&self, hwnd: HWND) -> Result<Option<WindowInfo>> {
        let monitors = display::monitors()?;
        Ok(wnd::info(hwnd, &monitors, self.own_integrity))
    }
}

fn to_uia_op(op: ElementOp<'_>) -> uia::Op {
    match op {
        ElementOp::Invoke => uia::Op::Invoke,
        ElementOp::Toggle => uia::Op::Toggle,
        ElementOp::Select => uia::Op::Select,
        ElementOp::Expand => uia::Op::Expand,
        ElementOp::Collapse => uia::Op::Collapse,
        ElementOp::Focus => uia::Op::Focus,
        ElementOp::SetValue(text) => uia::Op::SetValue(text.to_string()),
        ElementOp::Scroll(direction, amount) => uia::Op::Scroll(direction, amount),
        ElementOp::TypeText(text) => uia::Op::TypeText(text.to_string()),
    }
}

impl Desktop for WindowsDesktop {
    fn displays(&self) -> Result<Vec<Display>> {
        display::displays()
    }

    fn capture(&self, region: Rect) -> Result<Bgra> {
        self.capturer.region(region)
    }

    fn capture_window(&self, window_id: &str) -> Result<(Bgra, Rect)> {
        self.capturer.window(wnd::resolve(window_id)?)
    }

    fn windows(&self) -> Result<Vec<WindowInfo>> {
        Ok(wnd::list(&display::monitors()?, self.own_integrity))
    }

    fn foreground(&self) -> Result<Option<WindowInfo>> {
        match wnd::foreground_hwnd() {
            Some(hwnd) => self.info(hwnd),
            None => Ok(None),
        }
    }

    fn window(&self, window_id: &str) -> Result<Option<WindowInfo>> {
        match util::parse_hwnd(window_id) {
            Some(hwnd) => self.info(hwnd),
            None => Ok(None),
        }
    }

    fn window_at(&self, p: Point) -> Result<Option<WindowInfo>> {
        match wnd::root_at(p) {
            Some(hwnd) => self.info(hwnd),
            None => Ok(None),
        }
    }

    fn activate(&self, window_id: &str) -> Result<()> {
        wnd::activate(wnd::resolve(window_id)?)
    }

    fn window_command(&self, window_id: &str, command: WindowCommand) -> Result<()> {
        wnd::command(wnd::resolve(window_id)?, command)
    }

    fn cursor(&self) -> Result<Point> {
        input::cursor()
    }

    fn snapshot(&self, window_id: Option<&str>, limits: TreeLimits) -> Result<ElementSnapshot> {
        let hwnd = match window_id {
            Some(id) => wnd::resolve(id)?,
            None => wnd::foreground_hwnd()
                .ok_or_else(|| PlatformError::not_found("no window is in the foreground"))?,
        };
        let out = self.uia.snapshot(hwnd, limits)?;
        Ok(ElementSnapshot {
            snapshot_id: out.snapshot_id,
            captured_ms: out.captured_ms,
            window: self.info(hwnd)?,
            elements: out.elements,
            truncated: out.truncated,
            hidden_password_fields: (out.password_fields > 0).then_some(out.password_fields),
        })
    }

    fn probe(&self, snapshot_id: &str, element_id: &str) -> Result<ElementProbe> {
        self.uia.probe(snapshot_id, element_id)
    }

    fn focused(&self) -> Result<Option<ElementProbe>> {
        self.uia.focused()
    }

    fn element_op(&self, snapshot_id: &str, element_id: &str, op: ElementOp<'_>) -> Result<ActVia> {
        self.uia.op(snapshot_id, element_id, to_uia_op(op))
    }

    fn move_pointer(&self, p: Point) -> Result<()> {
        self.injector.move_pointer(p)
    }

    fn button(&self, button: MouseButton, down: bool) -> Result<()> {
        self.injector.button(button, down)
    }

    fn wheel(&self, direction: ScrollDirection, clicks: u32) -> Result<()> {
        self.injector.wheel(direction, clicks)
    }

    fn key(&self, combo: &KeyCombo) -> Result<()> {
        if let Some(reason) = combo.host_denied_reason() {
            return Err(PlatformError::unsupported(reason));
        }
        self.injector.key(combo)
    }

    fn type_text(&self, text: &str) -> Result<()> {
        self.injector.type_text(text)
    }

    fn release_all(&self) -> Vec<String> {
        self.injector.release_all()
    }

    fn open_app(&self, name: &str) -> Result<Option<u32>> {
        self.launcher.open_app(name)
    }

    fn open_url(&self, url: &str) -> Result<()> {
        self.launcher.open_url(url)
    }

    fn set_event_sink(&self, sink: EventSink) {
        self.events.set_sink(sink);
    }

    fn register_hotkeys(&self, hotkeys: &[(u32, KeyCombo)]) -> Vec<(u32, PlatformError)> {
        self.events.register_hotkeys(hotkeys)
    }

    fn arm_input_monitor(&self, armed: bool) -> Result<()> {
        self.events.arm(armed)
    }

    fn exclude_from_capture(&self, native_window: isize) -> Result<()> {
        let hwnd = HWND(native_window as *mut core::ffi::c_void);
        if !wnd::exists(hwnd) {
            return Err(PlatformError::not_found("window not found"));
        }
        // SAFETY: changes how the compositor shares this process's own window with capture APIs
        // (Windows 10 2004 or later); the window stays visible to the user.
        unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }
            .map_err(|e| util::os_error("SetWindowDisplayAffinity", &e))
    }

    fn speak(
        &self,
        text: &str,
        language: Option<&str>,
        voice: Option<&str>,
        rate: Option<f64>,
    ) -> Result<()> {
        self.speech.speak(text, language, voice, rate)
    }

    fn stop_speaking(&self) {
        self.speech.stop();
    }

    fn microphones(&self) -> Result<Vec<AudioDevice>> {
        audio::microphones()
    }

    fn open_microphone(
        &self,
        device_id: Option<&str>,
        sample_rate: u32,
        sink: MicSink,
    ) -> Result<Box<dyn MicStream>> {
        Ok(Box::new(audio::open(device_id, sample_rate, sink)?))
    }

    fn speakers(&self) -> Result<Vec<AudioDevice>> {
        speaker::speakers()
    }

    fn open_speaker(
        &self,
        device_id: Option<&str>,
        sample_rate: u32,
    ) -> Result<Box<dyn SpeakerStream>> {
        Ok(Box::new(speaker::open(device_id, sample_rate)?))
    }
}
