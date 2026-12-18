//! The macOS implementation of [`Desktop`]: ScreenCaptureKit capture, the Quartz window list,
//! accessibility (AX), CGEvent input, an event tap for takeover, Carbon hotkeys, the workspace
//! launcher and AVSpeech. Coordinates are macOS global points (origin at the top-left corner of
//! the main display); captures carry the displays' pixel scale.

mod ax;
mod ax_ops;
mod ax_tree;
mod capture;
mod cf;
mod display;
mod events;
mod hotkeys;
mod input;
mod launch;
mod main_thread;
mod perm;
mod process;
mod speech;
mod windows;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use aeris_platform::{
    Bgra, Desktop, ElementOp, ElementProbe, ErrorKind, EventSink, KeyCombo, PlatformError,
    TreeLimits,
};
use aeris_protocol::{
    ActVia, Display, ElementSnapshot, MouseButton, Point, Rect, ScrollDirection, WindowCommand,
    WindowInfo,
};
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSRunningApplication, NSWindowSharingType,
};

use crate::coords::{best_display, parse_window_id};
use main_thread::on_main;
use windows::CgWindow;

pub use input::INJECT_TAG;
pub use perm::Permissions;

type Result<T> = std::result::Result<T, PlatformError>;

/// How long a window may take to come to the front after Aeris asks.
const ACTIVATE_WAIT: Duration = Duration::from_millis(500);
const ACTIVATE_POLL: Duration = Duration::from_millis(25);
/// How long AppKit work queued on the main thread may wait.
const MAIN_THREAD_WAIT: Duration = Duration::from_millis(500);

/// macOS desktop for the Aeris host. Create one per process: it starts the accessibility, event
/// and speech worker threads.
pub struct MacDesktop {
    ax: ax::Ax,
    injector: input::Injector,
    events: events::EventThread,
    speech: speech::Speech,
    launcher: launch::Launcher,
    displays: display::Displays,
}

impl MacDesktop {
    /// Start the adapter. No permission is needed to create it: every method checks the one it
    /// needs (Screen Recording, Accessibility, Input Monitoring) and answers
    /// [`ErrorKind::PermissionDenied`] when it is missing.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Os`] when a worker thread (accessibility or events) cannot be started.
    pub fn new() -> Result<Self> {
        Ok(Self {
            ax: ax::Ax::start()?,
            injector: input::Injector::default(),
            events: events::EventThread::start()?,
            speech: speech::Speech::new(),
            launcher: launch::Launcher::default(),
            displays: display::Displays::default(),
        })
    }

    /// What the person has allowed Aeris to do right now.
    pub fn permissions() -> Permissions {
        perm::current()
    }

    /// Show the system prompt for Screen Recording (once per install); `true` when allowed.
    pub fn request_screen_recording() -> bool {
        perm::request_screen_recording()
    }

    /// Show the system prompt for Accessibility; `true` when already allowed.
    pub fn request_accessibility() -> bool {
        perm::request_accessibility()
    }

    /// Show the system prompt for Input Monitoring; `true` when allowed.
    pub fn request_input_monitoring() -> bool {
        perm::request_input_monitoring()
    }

    /// Names of the installed macOS voices, for the voice picker.
    pub fn voice_names(&self) -> Vec<String> {
        let names: BTreeSet<String> = speech::installed_voices()
            .into_iter()
            .map(|v| v.name)
            .filter(|n| !n.trim().is_empty())
            .collect();
        names.into_iter().collect()
    }

    /// Whether an off-screen window is minimized (unknown without Accessibility).
    fn minimized(&self, pid: u32, number: u32) -> Option<bool> {
        perm::require_accessibility().ok()?;
        self.ax
            .run(move |_| Ok(ax_ops::is_minimized(pid, number)))
            .ok()
            .flatten()
    }

    fn describe(&self, w: &CgWindow) -> Result<WindowInfo> {
        let displays = display::active()?;
        let focused = windows::focused_number(&windows::onscreen());
        let info = windows::info(w, &displays, focused);
        Ok(if w.onscreen {
            info
        } else {
            WindowInfo {
                minimized: self.minimized(w.pid, w.number),
                ..info
            }
        })
    }

    /// Work area (global points) of the display holding most of `bounds`.
    fn work_area(&self, bounds: Rect) -> Option<Rect> {
        let displays = self.displays.list().ok()?;
        let rects: Vec<Rect> = displays.iter().map(|d| d.bounds).collect();
        let index = best_display(bounds, &rects)?;
        displays.get(index).and_then(|d| d.work_area)
    }
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// A live window by id ("w{number}").
fn resolve(window_id: &str) -> Result<CgWindow> {
    parse_window_id(window_id)
        .and_then(windows::by_number)
        .map(windows::attribute)
        .ok_or_else(|| {
            PlatformError::new(
                ErrorKind::Stale,
                format!("window {window_id} no longer exists"),
            )
        })
}

/// Numbers of Aeris's own windows that let clicks through (overlays). When the main thread does
/// not answer the set is empty, so Aeris's windows count as click targets and the host refuses
/// them (fail closed).
fn click_through_windows() -> BTreeSet<u32> {
    on_main(MAIN_THREAD_WAIT, |mtm| {
        NSApplication::sharedApplication(mtm)
            .windows()
            .to_vec()
            .iter()
            .filter(|w| w.ignoresMouseEvents())
            .filter_map(|w| u32::try_from(w.windowNumber()).ok())
            .collect::<BTreeSet<u32>>()
    })
    .unwrap_or_default()
}

/// Ask AppKit to activate the app as well (macOS may decline; the caller verifies).
fn activate_app(pid: u32) {
    let app = libc::pid_t::try_from(pid)
        .ok()
        .and_then(NSRunningApplication::runningApplicationWithProcessIdentifier);
    if let Some(app) = app
        && !app.activateWithOptions(NSApplicationActivationOptions::empty())
    {
        tracing::debug!("macOS declined to activate process {pid}");
    }
}

fn is_front(w: &CgWindow) -> bool {
    let list = windows::onscreen();
    if windows::focused_number(&list) == Some(w.number) {
        return true;
    }
    // Panels and the menu bar are never "the" focused window: the app being frontmost is enough.
    !windows::is_app_window(w) && windows::frontmost_app().map(|(pid, _)| pid) == Some(w.pid)
}

fn to_ax_op(op: ElementOp<'_>) -> ax_ops::Op {
    match op {
        ElementOp::Invoke => ax_ops::Op::Invoke,
        ElementOp::Toggle => ax_ops::Op::Toggle,
        ElementOp::Select => ax_ops::Op::Select,
        ElementOp::Expand => ax_ops::Op::Expand,
        ElementOp::Collapse => ax_ops::Op::Collapse,
        ElementOp::Focus => ax_ops::Op::Focus,
        ElementOp::SetValue(text) => ax_ops::Op::SetValue(text.to_string()),
        ElementOp::Scroll(direction, amount) => ax_ops::Op::Scroll(direction, amount),
        ElementOp::TypeText(text) => ax_ops::Op::TypeText(text.to_string()),
    }
}

impl Desktop for MacDesktop {
    fn displays(&self) -> Result<Vec<Display>> {
        self.displays.list()
    }

    fn capture(&self, region: Rect) -> Result<Bgra> {
        capture::capture_region(region)
    }

    fn capture_window(&self, window_id: &str) -> Result<(Bgra, Rect)> {
        capture::capture_window(resolve(window_id)?.number)
    }

    fn windows(&self) -> Result<Vec<WindowInfo>> {
        let displays = display::active()?;
        let list = windows::onscreen();
        let focused = windows::focused_number(&list);
        Ok(list
            .iter()
            .filter(|w| windows::is_app_window(w))
            .map(|w| windows::info(w, &displays, focused))
            .collect())
    }

    fn foreground(&self) -> Result<Option<WindowInfo>> {
        let displays = display::active()?;
        let list = windows::onscreen();
        let focused = windows::focused_number(&list);
        Ok(focused
            .and_then(|number| list.iter().find(|w| w.number == number))
            .map(|w| windows::info(w, &displays, focused)))
    }

    fn window(&self, window_id: &str) -> Result<Option<WindowInfo>> {
        match parse_window_id(window_id).and_then(windows::by_number) {
            Some(w) => self.describe(&windows::attribute(w)).map(Some),
            None => Ok(None),
        }
    }

    fn window_at(&self, p: Point) -> Result<Option<WindowInfo>> {
        let displays = display::active()?;
        let list = windows::onscreen_with_desktop();
        let own = process::own_pid();
        let through = if list.iter().any(|w| w.pid == own && w.bounds.contains(p)) {
            click_through_windows()
        } else {
            BTreeSet::new()
        };
        let focused = windows::focused_number(&list);
        let is_through = |w: &CgWindow| w.pid == own && through.contains(&w.number);
        Ok(windows::hit(&list, p, &is_through)
            .map(|w| windows::info(&windows::attribute(w.clone()), &displays, focused)))
    }

    fn activate(&self, window_id: &str) -> Result<()> {
        let w = resolve(window_id)?;
        perm::require_accessibility()?;
        let (pid, number) = (w.pid, w.number);
        self.ax.run(move |_| ax_ops::raise(pid, number))?;
        activate_app(pid);
        let deadline = Instant::now() + ACTIVATE_WAIT;
        while Instant::now() < deadline {
            if is_front(&w) {
                return Ok(());
            }
            std::thread::sleep(ACTIVATE_POLL);
        }
        if is_front(&w) {
            return Ok(());
        }
        Err(PlatformError::unsupported(
            "macOS did not let Aeris bring the window to the front",
        ))
    }

    fn window_command(&self, window_id: &str, command: WindowCommand) -> Result<()> {
        let w = resolve(window_id)?;
        perm::require_accessibility()?;
        let work_area = match command {
            WindowCommand::Maximize => self.work_area(w.bounds),
            WindowCommand::Minimize | WindowCommand::Restore | WindowCommand::Close => None,
        };
        let (pid, number) = (w.pid, w.number);
        self.ax
            .run(move |_| ax_ops::command(pid, number, command, work_area))
    }

    fn cursor(&self) -> Result<Point> {
        input::cursor()
    }

    fn snapshot(&self, window_id: Option<&str>, limits: TreeLimits) -> Result<ElementSnapshot> {
        perm::require_accessibility()?;
        let number = window_id.map(resolve).transpose()?.map(|w| w.number);
        let out = self
            .ax
            .run(move |state| ax_tree::snapshot(state, number, limits))?;
        let captured_ms = now_ms();
        let window = match out.window_number.and_then(windows::by_number) {
            Some(w) => Some(self.describe(&windows::attribute(w))?),
            None => None,
        };
        Ok(ElementSnapshot {
            snapshot_id: out.snapshot_id,
            captured_ms,
            window,
            elements: out.elements,
            truncated: out.truncated,
            hidden_password_fields: (out.password_fields > 0).then_some(out.password_fields),
        })
    }

    fn probe(&self, snapshot_id: &str, element_id: &str) -> Result<ElementProbe> {
        perm::require_accessibility()?;
        let (s, e) = (snapshot_id.to_string(), element_id.to_string());
        self.ax.run(move |state| ax_tree::probe(state, &s, &e))
    }

    fn focused(&self) -> Result<Option<ElementProbe>> {
        perm::require_accessibility()?;
        self.ax.run(|state| ax_tree::focused(state))
    }

    fn element_op(&self, snapshot_id: &str, element_id: &str, op: ElementOp<'_>) -> Result<ActVia> {
        perm::require_accessibility()?;
        let (s, e, op) = (
            snapshot_id.to_string(),
            element_id.to_string(),
            to_ax_op(op),
        );
        self.ax.run(move |state| ax_ops::run(state, &s, &e, op))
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
        hotkeys::register(hotkeys, self.events.sender())
    }

    fn arm_input_monitor(&self, armed: bool) -> Result<()> {
        self.events.arm(armed)
    }

    /// `native_window` is an `NSWindow` pointer or window number of this process; it is only
    /// compared with Aeris's own windows, never dereferenced.
    fn exclude_from_capture(&self, native_window: isize) -> Result<()> {
        let found = on_main(MAIN_THREAD_WAIT, move |mtm| {
            let windows = NSApplication::sharedApplication(mtm).windows().to_vec();
            let target = windows.iter().find(|w| {
                Retained::as_ptr(w).addr() == native_window as usize
                    || (native_window > 0 && w.windowNumber() == native_window)
            });
            if let Some(window) = target {
                window.setSharingType(NSWindowSharingType::None);
            }
            target.is_some()
        })?;
        if found {
            Ok(())
        } else {
            Err(PlatformError::not_found("window not found"))
        }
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
}
