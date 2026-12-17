//! Method names and capability strings of protocol v1.

// Engine -> host requests.
pub const OBSERVE_FRAME: &str = "observe.frame";
pub const OBSERVE_ELEMENTS: &str = "observe.elements";
pub const OBSERVE_SETTLE: &str = "observe.settle";
pub const APPS_LIST: &str = "apps.list";
pub const ACT_EXECUTE: &str = "act.execute";
pub const UI_CONFIRM: &str = "ui.confirm";
pub const UI_REQUEST_CONTROL: &str = "ui.request_control";
pub const SPEECH_NATIVE: &str = "speech.native";

// Engine -> host notifications.
pub const UI_POINT: &str = "ui.point";
pub const UI_CLEAR: &str = "ui.clear";
pub const AGENT_STATUS: &str = "agent.status";
pub const TASK_UPDATED: &str = "task.updated";
pub const TASK_STEP: &str = "task.step";
pub const SAY: &str = "say";
pub const TRANSCRIPT: &str = "transcript";
pub const AUDIO_STOP: &str = "audio.stop";
pub const ENGINE_ERROR: &str = "engine.error";

// Host -> engine.
pub const AUTH_CHALLENGE: &str = "auth.challenge";
pub const SESSION_HELLO: &str = "session.hello";
pub const HOST_STATE: &str = "host.state";
pub const USER_INTERRUPT: &str = "user.interrupt";

/// Requests the desktop UI may forward to the engine unchanged (validated again by the engine).
pub const UI_FORWARDABLE: &[&str] = &[
    "session.status",
    "task.start",
    "task.cancel",
    "task.pause",
    "task.resume",
    "task.get",
    "task.list",
    "plan.approve",
    "screen.describe",
    "voice.start",
    "voice.stop",
    "settings.get",
    "settings.update",
    "secrets.set",
    "secrets.delete",
    "secrets.status",
    "models.list",
    "history.list",
    "history.clear",
    "telemetry.summary",
];

pub mod capability {
    pub const CAPTURE: &str = "capture";
    pub const CAPTURE_WINDOW: &str = "capture.window";
    pub const ELEMENTS: &str = "elements";
    pub const INPUT: &str = "input";
    pub const INPUT_BACKGROUND: &str = "input.background";
    pub const AUDIO_IN: &str = "audio.in";
    pub const AUDIO_OUT: &str = "audio.out";
    pub const SPEECH_NATIVE: &str = "speech.native";
    pub const OVERLAY: &str = "overlay";
    pub const CONFIRM: &str = "confirm";
}
