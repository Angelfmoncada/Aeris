//! The operating-system surface the host needs. Each platform adapter implements [`Desktop`];
//! the host's executor composes these primitives and applies the policy around them.

use std::sync::Arc;

use aeris_protocol::{
    ActErrorCode, ActVia, Display, ElementSnapshot, MouseButton, Point, Rect, ScrollDirection,
    WindowCommand, WindowInfo,
};

use crate::elements::ElementProbe;
use crate::keys::KeyCombo;
use crate::pixels::Bgra;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    NotFound,
    /// The element or window no longer matches what was observed.
    Stale,
    /// The platform cannot do this without the real mouse/keyboard (or at all).
    Unsupported,
    Disabled,
    PasswordField,
    /// The OS refused (UIPI, protected content, permissions).
    Denied,
    Timeout,
    LaunchFailed,
    Os,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct PlatformError {
    pub kind: ErrorKind,
    pub message: String,
}

impl PlatformError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn os(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Os, message)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unsupported, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::NotFound, message)
    }

    /// Protocol error code for this failure.
    pub fn code(&self) -> ActErrorCode {
        match self.kind {
            ErrorKind::NotFound => ActErrorCode::ElementNotFound,
            ErrorKind::Stale => ActErrorCode::StaleTarget,
            ErrorKind::Unsupported => ActErrorCode::NotSupported,
            ErrorKind::Disabled => ActErrorCode::ElementDisabled,
            ErrorKind::PasswordField => ActErrorCode::PasswordField,
            ErrorKind::Denied => ActErrorCode::ElevatedTarget,
            ErrorKind::Timeout => ActErrorCode::Timeout,
            ErrorKind::LaunchFailed => ActErrorCode::LaunchFailed,
            ErrorKind::Os => ActErrorCode::PlatformError,
        }
    }
}

pub type Result<T> = std::result::Result<T, PlatformError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeLimits {
    pub max_nodes: u32,
    pub max_depth: u32,
}

impl Default for TreeLimits {
    fn default() -> Self {
        Self {
            max_nodes: 300,
            max_depth: 25,
        }
    }
}

/// Accessibility operations that do not need the real mouse or keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementOp<'a> {
    Invoke,
    Toggle,
    Select,
    Expand,
    Collapse,
    Focus,
    SetValue(&'a str),
    Scroll(ScrollDirection, u32),
    /// Insert text at the element's caret without the real keyboard (only some controls allow it).
    TypeText(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopEvent {
    /// A registered global hotkey was pressed (id chosen by the host).
    Hotkey(u32),
    /// Physical (not injected) input while the input monitor is armed.
    UserInput {
        keyboard: bool,
    },
    /// Escape pressed twice quickly (physical) while the monitor is armed.
    EscapeTwice,
    DisplaysChanged,
}

pub type EventSink = Arc<dyn Fn(DesktopEvent) + Send + Sync>;

/// Everything the host asks of the OS. Methods are blocking; the host calls them off its async
/// runtime. Implementations must never bypass OS security (UIPI, UAC, protected content).
pub trait Desktop: Send + Sync {
    // ---------------------------------------------------------------- displays & capture
    fn displays(&self) -> Result<Vec<Display>>;
    /// Pixels of a region of the virtual desktop (physical pixels). Aeris windows are not visible.
    fn capture(&self, region: Rect) -> Result<Bgra>;
    /// Pixels of one window only (private capture); returns the pixels and the window's rect.
    fn capture_window(&self, window_id: &str) -> Result<(Bgra, Rect)>;

    // ---------------------------------------------------------------- windows
    fn windows(&self) -> Result<Vec<WindowInfo>>;
    fn foreground(&self) -> Result<Option<WindowInfo>>;
    fn window(&self, window_id: &str) -> Result<Option<WindowInfo>>;
    /// Top-level window under a physical point.
    fn window_at(&self, p: Point) -> Result<Option<WindowInfo>>;
    /// Bring a window to the front (it may need a real click when the OS refuses activation).
    fn activate(&self, window_id: &str) -> Result<()>;
    fn window_command(&self, window_id: &str, command: WindowCommand) -> Result<()>;
    fn cursor(&self) -> Result<Point>;

    // ---------------------------------------------------------------- accessibility
    /// Bounded element tree of a window (default: the foreground window). The adapter keeps live
    /// handles for the returned ids; password values are never included.
    fn snapshot(&self, window_id: Option<&str>, limits: TreeLimits) -> Result<ElementSnapshot>;
    /// Live state of an element from a recent snapshot.
    fn probe(&self, snapshot_id: &str, element_id: &str) -> Result<ElementProbe>;
    /// The element with keyboard focus.
    fn focused(&self) -> Result<Option<ElementProbe>>;
    fn element_op(&self, snapshot_id: &str, element_id: &str, op: ElementOp<'_>) -> Result<ActVia>;

    // ---------------------------------------------------------------- real input (control mode)
    fn move_pointer(&self, p: Point) -> Result<()>;
    fn button(&self, button: MouseButton, down: bool) -> Result<()>;
    fn wheel(&self, direction: ScrollDirection, clicks: u32) -> Result<()>;
    fn key(&self, combo: &KeyCombo) -> Result<()>;
    fn type_text(&self, text: &str) -> Result<()>;
    /// Release every key and button Aeris holds down; returns their names.
    fn release_all(&self) -> Vec<String>;

    // ---------------------------------------------------------------- shell
    /// Start an app by name (or path) and return its process id when known.
    fn open_app(&self, name: &str) -> Result<Option<u32>>;
    fn open_url(&self, url: &str) -> Result<()>;

    // ---------------------------------------------------------------- user, hotkeys, privacy
    /// Where hotkeys, takeover and display changes are reported. The sink runs on the adapter's
    /// event thread (inside input hooks): it must return at once, e.g. by sending to a channel,
    /// and must never call back into the adapter.
    fn set_event_sink(&self, sink: EventSink);
    /// Register global hotkeys, replacing earlier ones; returns per-hotkey failures (e.g. taken).
    fn register_hotkeys(&self, hotkeys: &[(u32, KeyCombo)]) -> Vec<(u32, PlatformError)>;
    /// Watch for physical input (takeover, Esc x2) only while a task runs.
    fn arm_input_monitor(&self, armed: bool) -> Result<()>;
    /// Keep a native window (raw handle) out of every screen capture.
    fn exclude_from_capture(&self, native_window: isize) -> Result<()>;
    fn speak(
        &self,
        text: &str,
        language: Option<&str>,
        voice: Option<&str>,
        rate: Option<f64>,
    ) -> Result<()>;
    fn stop_speaking(&self);
}
