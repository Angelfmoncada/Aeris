//! Typed payloads of protocol v1 used by the native host. Field names match the JSON Schema exactly.

use serde::{Deserialize, Serialize};

// ------------------------------------------------------------------ geometry
/// Physical pixels in virtual-desktop coordinates unless stated otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
    pub fn center(&self) -> Point {
        Point {
            x: self.x + self.w / 2.0,
            y: self.y + self.h / 2.0,
        }
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.x + self.w && p.y < self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let x1 = self.x.max(other.x);
        let y1 = self.y.max(other.y);
        let x2 = (self.x + self.w).min(other.x + other.w);
        let y2 = (self.y + self.h).min(other.y + other.h);
        (x2 > x1 && y2 > y1).then(|| Rect::new(x1, y1, x2 - x1, y2 - y1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// Coordinates normalized to [0,1] relative to a frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormPoint {
    pub x: f64,
    pub y: f64,
}

// ------------------------------------------------------------------ session
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProtocolRange {
    pub min: u32,
    pub max: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuthChallenge {
    pub nonce: String,
    pub engine_version: String,
    pub protocol: ProtocolRange,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
    pub platform: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionHelloParams {
    pub protocol: u32,
    pub role: String,
    pub client: ClientInfo,
    pub proof: String,
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub displays: Vec<Display>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionHelloResult {
    pub session_id: String,
    pub engine_version: String,
    pub proof: String,
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_mode: Option<Mode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Display {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub bounds: Rect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_area: Option<Rect>,
    /// OS scale factor (1.0 = 96 DPI on Windows).
    pub scale: f64,
    pub primary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Guide,
    Preview,
    Background,
    Control,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Safe,
    Low,
    Medium,
    High,
    Critical,
}

// ------------------------------------------------------------------ windows & apps
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AppIdentity {
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_start: Option<String>,
    pub process_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct WindowInfo {
    pub window_id: String,
    pub app: AppIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub bounds: Rect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimized: Option<bool>,
    /// Target runs at a higher integrity level than Aeris; input is blocked by the OS and Aeris does not bypass it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elevated: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct WindowList {
    pub windows: Vec<WindowInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct HostState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<Option<WindowInfo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Point>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub displays: Vec<Display>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_authorized: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic_active: Option<bool>,
}

// ------------------------------------------------------------------ perception
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ObserveFrameParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_edge: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ImageFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    #[default]
    Jpeg,
    Png,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameRef {
    pub frame_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameReason {
    Stream,
    Request,
    Heartbeat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameHeader {
    pub frame_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<String>,
    /// Unix epoch milliseconds at capture.
    pub captured_ms: f64,
    pub width: u32,
    pub height: u32,
    pub format: ImageFormat,
    /// Captured region in physical virtual-desktop pixels.
    pub region: Rect,
    /// Frame pixels per physical pixel.
    pub scale: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirty: Vec<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Point>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<FrameReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encode_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ObserveElementsParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_nodes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_depth: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementAction {
    Invoke,
    Toggle,
    Select,
    Expand,
    Collapse,
    SetValue,
    Scroll,
    Focus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct UiElement {
    pub id: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Never present for password fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    pub rect: Rect,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ElementAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ElementSnapshot {
    pub snapshot_id: String,
    pub captured_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowInfo>,
    pub elements: Vec<UiElement>,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_password_fields: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObserveSettleParams {
    pub since_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_ms: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettleResult {
    pub changed: bool,
    pub settled: bool,
    pub waited_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<f64>,
}

// ------------------------------------------------------------------ actions
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElementTarget {
    pub element: String,
    pub snapshot: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PointTarget {
    pub point: NormPoint,
    pub frame: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Target {
    Element(ElementTarget),
    Point(PointTarget),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowCommand {
    Minimize,
    Maximize,
    Restore,
    Close,
}

fn one() -> u32 {
    1
}

fn is_one(v: &u32) -> bool {
    *v == 1
}

/// One action. Unknown fields are rejected: an action must mean exactly what it says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Click {
        target: Target,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        count: u32,
    },
    Move {
        target: Target,
    },
    Drag {
        from: Target,
        to: Target,
    },
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Target>,
        direction: ScrollDirection,
        amount: u32,
    },
    Type {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Target>,
    },
    Key {
        keys: String,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        repeat: u32,
    },
    Invoke {
        target: ElementTarget,
    },
    Toggle {
        target: ElementTarget,
    },
    Select {
        target: ElementTarget,
    },
    Expand {
        target: ElementTarget,
    },
    Collapse {
        target: ElementTarget,
    },
    Focus {
        target: ElementTarget,
    },
    SetValue {
        target: ElementTarget,
        text: String,
    },
    OpenApp {
        name: String,
    },
    OpenUrl {
        url: String,
    },
    SwitchWindow {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        process: Option<String>,
    },
    Window {
        action: WindowCommand,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_id: Option<String>,
    },
    Wait {
        ms: u32,
    },
}

fn is_id(value: &str, prefix: char, max_digits: usize) -> bool {
    let mut chars = value.chars();
    chars.next() == Some(prefix) && {
        let digits = chars.as_str();
        !digits.is_empty()
            && digits.len() <= max_digits
            && digits.bytes().all(|b| b.is_ascii_digit())
    }
}

fn check_target(target: &Target) -> Result<(), String> {
    match target {
        Target::Element(t) => check_element(t),
        Target::Point(t) => {
            let ok = (0.0..=1.0).contains(&t.point.x) && (0.0..=1.0).contains(&t.point.y);
            if !ok || !t.point.x.is_finite() || !t.point.y.is_finite() {
                return Err("point must be normalized to [0, 1]".into());
            }
            if !is_id(&t.frame, 'f', 12) {
                return Err("invalid frame id".into());
            }
            Ok(())
        }
    }
}

fn check_element(t: &ElementTarget) -> Result<(), String> {
    if !is_id(&t.element, 'e', 5) || !is_id(&t.snapshot, 's', 9) {
        return Err("invalid element or snapshot id".into());
    }
    Ok(())
}

impl Action {
    pub fn op(&self) -> &'static str {
        match self {
            Action::Click { .. } => "click",
            Action::Move { .. } => "move",
            Action::Drag { .. } => "drag",
            Action::Scroll { .. } => "scroll",
            Action::Type { .. } => "type",
            Action::Key { .. } => "key",
            Action::Invoke { .. } => "invoke",
            Action::Toggle { .. } => "toggle",
            Action::Select { .. } => "select",
            Action::Expand { .. } => "expand",
            Action::Collapse { .. } => "collapse",
            Action::Focus { .. } => "focus",
            Action::SetValue { .. } => "set_value",
            Action::OpenApp { .. } => "open_app",
            Action::OpenUrl { .. } => "open_url",
            Action::SwitchWindow { .. } => "switch_window",
            Action::Window { .. } => "window",
            Action::Wait { .. } => "wait",
        }
    }

    /// Actions that start or switch apps instead of acting inside the current window.
    pub fn is_launch(&self) -> bool {
        matches!(
            self,
            Action::OpenApp { .. }
                | Action::OpenUrl { .. }
                | Action::SwitchWindow { .. }
                | Action::Wait { .. }
        )
    }

    /// Range and format checks the JSON Schema expresses but serde does not.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Action::Click { target, count, .. } => {
                if !(1..=3).contains(count) {
                    return Err("count must be 1..3".into());
                }
                check_target(target)
            }
            Action::Move { target } => check_target(target),
            Action::Drag { from, to } => check_target(from).and_then(|_| check_target(to)),
            Action::Scroll { target, amount, .. } => {
                if !(1..=30).contains(amount) {
                    return Err("amount must be 1..30".into());
                }
                target.as_ref().map_or(Ok(()), check_target)
            }
            Action::Type { text, target } => {
                if text.is_empty() || text.chars().count() > 4000 {
                    return Err("text must have 1..4000 characters".into());
                }
                target.as_ref().map_or(Ok(()), check_target)
            }
            Action::SetValue { target, text } => {
                if text.chars().count() > 4000 {
                    return Err("text is too long".into());
                }
                check_element(target)
            }
            Action::Key { keys, repeat } => {
                let valid = !keys.is_empty()
                    && keys.len() <= 64
                    && keys.split('+').all(|k| {
                        !k.is_empty()
                            && k.bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    });
                if !valid {
                    return Err("invalid key combination".into());
                }
                if !(1..=20).contains(repeat) {
                    return Err("repeat must be 1..20".into());
                }
                Ok(())
            }
            Action::Invoke { target }
            | Action::Toggle { target }
            | Action::Select { target }
            | Action::Expand { target }
            | Action::Collapse { target }
            | Action::Focus { target } => check_element(target),
            Action::OpenApp { name } => {
                if name.trim().is_empty() || name.chars().count() > 200 {
                    return Err("invalid app name".into());
                }
                Ok(())
            }
            Action::OpenUrl { url } => {
                let lower = url.to_ascii_lowercase();
                let scheme_ok = lower.starts_with("https://")
                    || lower.starts_with("http://")
                    || lower.starts_with("mailto:");
                if !scheme_ok || url.len() > 2048 || url.chars().any(char::is_control) {
                    return Err("only http(s) and mailto URLs can be opened".into());
                }
                Ok(())
            }
            Action::SwitchWindow {
                window_id,
                title,
                process,
            } => {
                if window_id.is_none() && title.is_none() && process.is_none() {
                    return Err("switch_window needs window_id, title or process".into());
                }
                Ok(())
            }
            Action::Window { .. } => Ok(()),
            Action::Wait { ms } => {
                if *ms > 10_000 {
                    return Err("wait is limited to 10 s".into());
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ActGuard {
    /// Window the action must land on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<String>,
    /// Lower-case process names the task may act on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_processes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActRequest {
    pub action_id: String,
    pub task_id: String,
    pub mode: Mode,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<ActGuard>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActStatus {
    Ok,
    Failed,
    Refused,
    Stale,
    NeedsControl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActVia {
    UiaInvoke,
    UiaToggle,
    UiaSelect,
    UiaExpand,
    UiaCollapse,
    UiaFocus,
    UiaValue,
    UiaScroll,
    InputMouse,
    InputKeyboard,
    Shell,
    WindowApi,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActErrorCode {
    StaleTarget,
    ElementNotFound,
    ElementDisabled,
    PasswordField,
    ExcludedApp,
    AerisWindow,
    ElevatedTarget,
    /// The OS privacy settings have not given Aeris a permission it needs (for example
    /// Accessibility or Screen Recording on macOS, microphone access on Windows).
    PermissionDenied,
    ModeForbidden,
    ControlNotAuthorized,
    OffTarget,
    UserInterrupted,
    EmergencyStopped,
    Timeout,
    InvalidAction,
    NotSupported,
    PlatformError,
    LaunchFailed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActError {
    pub code: ActErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActResult {
    pub action_id: String,
    pub status: ActStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<ActVia>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ActError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<WindowInfo>,
}

impl ActResult {
    pub fn ok(action_id: &str, via: ActVia) -> Self {
        Self {
            action_id: action_id.into(),
            status: ActStatus::Ok,
            via: Some(via),
            error: None,
            exec_ms: None,
            foreground: None,
        }
    }

    pub fn error(
        action_id: &str,
        status: ActStatus,
        code: ActErrorCode,
        message: impl Into<String>,
    ) -> Self {
        let mut message: String = message.into();
        if message.len() > 500 {
            let mut cut = 500;
            while !message.is_char_boundary(cut) {
                cut -= 1;
            }
            message.truncate(cut);
        }
        Self {
            action_id: action_id.into(),
            status,
            via: None,
            error: Some(ActError { code, message }),
            exec_ms: None,
            foreground: None,
        }
    }
}

// ------------------------------------------------------------------ UI requests from the engine
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiConfirmParams {
    pub confirm_id: String,
    pub task_id: String,
    pub title: String,
    pub summary: String,
    pub risk: RiskLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_rect: Option<Rect>,
    pub timeout_s: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmBy {
    User,
    Timeout,
    NoUi,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiConfirmResult {
    pub approved: bool,
    pub by: ConfirmBy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiRequestControlParams {
    pub task_id: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiRequestControlResult {
    pub granted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechNativeParams {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointStyle {
    Pointer,
    Highlight,
    Pulse,
    Intent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiPoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<Point>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub style: PointStyle,
    pub ttl_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkResult {
    pub ok: bool,
}

// ------------------------------------------------------------------ interrupts & audio
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterruptKind {
    Takeover,
    Escape,
    StopHotkey,
    PauseHotkey,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserInterrupt {
    pub kind: InterruptKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioInHeader {
    pub stream_id: String,
    pub seq: u64,
    pub ts_ms: f64,
    pub sample_rate: u32,
    pub channels: u32,
    pub encoding: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_db: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioOutHeader {
    pub stream_id: String,
    pub seq: u64,
    pub sample_rate: u32,
    pub channels: u32,
    pub encoding: String,
    pub last: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn action(value: serde_json::Value) -> Result<Action, String> {
        let action: Action = serde_json::from_value(value).map_err(|e| e.to_string())?;
        action.validate()?;
        Ok(action)
    }

    #[test]
    fn parses_and_validates_actions() {
        let click = action(
            json!({"op": "click", "target": {"element": "e3", "snapshot": "s9"}, "count": 2}),
        );
        assert!(matches!(
            click,
            Ok(Action::Click {
                count: 2,
                button: MouseButton::Left,
                ..
            })
        ));
        let point = action(
            json!({"op": "move", "target": {"point": {"x": 0.5, "y": 1.0}, "frame": "f12"}}),
        );
        assert!(matches!(
            point,
            Ok(Action::Move {
                target: Target::Point(_)
            })
        ));
        assert!(
            action(
                json!({"op": "click", "target": {"element": "e3", "snapshot": "s9"}, "evil": 1})
            )
            .is_err()
        );
        assert!(
            action(json!({"op": "move", "target": {"point": {"x": 1.5, "y": 0}, "frame": "f1"}}))
                .is_err()
        );
        assert!(action(json!({"op": "key", "keys": "Ctrl+S"})).is_err());
        assert!(action(json!({"op": "open_url", "url": "file:///C:/x"})).is_err());
        assert!(action(json!({"op": "open_url", "url": "https://example.com"})).is_ok());
        assert!(action(json!({"op": "switch_window"})).is_err());
        assert!(action(json!({"op": "wait", "ms": 20000})).is_err());
        assert!(action(json!({"op": "type", "text": ""})).is_err());
        assert!(action(json!({"op": "teleport"})).is_err());
    }

    #[test]
    fn act_request_rejects_unknown_fields() {
        let ok = serde_json::from_value::<ActRequest>(json!({
            "action_id": "a1", "task_id": "t1", "mode": "background",
            "action": {"op": "wait", "ms": 10}, "guard": {"window_id": "w1", "allowed_processes": ["notepad.exe"]}
        }));
        assert!(ok.is_ok());
        let bad = serde_json::from_value::<ActRequest>(json!({
            "action_id": "a1", "task_id": "t1", "mode": "background", "action": {"op": "wait", "ms": 10}, "force": true
        }));
        assert!(bad.is_err());
    }

    #[test]
    fn rect_math() {
        let r = Rect::new(10.0, 10.0, 100.0, 50.0);
        assert_eq!(r.center(), Point { x: 60.0, y: 35.0 });
        assert!(r.contains(Point { x: 10.0, y: 59.0 }) && !r.contains(Point { x: 110.0, y: 20.0 }));
        assert_eq!(
            r.intersect(&Rect::new(100.0, 0.0, 50.0, 20.0)),
            Some(Rect::new(100.0, 10.0, 10.0, 10.0))
        );
        assert_eq!(r.intersect(&Rect::new(500.0, 0.0, 5.0, 5.0)), None);
    }

    #[test]
    fn host_state_serializes_null_foreground() {
        let state = HostState {
            foreground: Some(None),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&state).ok(),
            Some(json!({"foreground": null}))
        );
    }
}
