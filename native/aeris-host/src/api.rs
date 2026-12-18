//! Types shared with the desktop shell: the UI bridge, host status, hotkeys and errors.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use aeris_protocol::rpc::RpcError;
use aeris_protocol::{
    UiConfirmParams, UiConfirmResult, UiRequestControlParams, UiRequestControlResult,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Future returned by the UI for questions only a person can answer.
pub type UiFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// What the host needs from the desktop shell. Every method must return quickly; the answers to
/// `confirm` and `request_control` arrive later through the returned futures.
pub trait UiBridge: Send + Sync + 'static {
    /// Notifications for the UI: the engine's (agent.status, task.updated, task.step, say,
    /// transcript, engine.error, audio.stop, ui.point, ui.clear) and the host's own
    /// ("ui.dismiss", "host.hotkey", "host.warning").
    fn notify(&self, method: &str, params: &Value);
    /// A risky step needs a person's approval. Only a human click may approve it; the host
    /// enforces `timeout_s` and cancels the question when its task ends.
    fn confirm(&self, params: UiConfirmParams) -> UiFuture<UiConfirmResult>;
    /// The engine asks to use the real mouse and keyboard for a task (Control mode).
    fn request_control(&self, params: UiRequestControlParams) -> UiFuture<UiRequestControlResult>;
    /// The host's state changed (engine link, capture/microphone indicators, interrupts).
    fn host_status(&self, status: &HostStatus);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    Starting,
    Connected,
    Reconnecting,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EngineStatus {
    pub state: EngineState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// What the user explicitly allowed. Nothing is captured or recorded without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Consent {
    pub screen: bool,
    pub microphone: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LastInterrupt {
    /// takeover, escape, stop_hotkey, pause_hotkey, stop_button or resume.
    pub kind: String,
    /// Unix epoch milliseconds.
    pub at_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// Keys and buttons Aeris was holding and released.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub released: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HostStatus {
    pub engine: EngineStatus,
    pub consent: Consent,
    /// Aeris read the screen in the last few seconds (the UI must show an indicator).
    pub capture_active: bool,
    /// The microphone is open (the UI must show an indicator).
    pub mic_active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control_task_id: Option<String>,
    pub input_monitor_armed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused_task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_interrupt: Option<LastInterrupt>,
}

impl HostStatus {
    pub(crate) fn initial(consent: Consent) -> Self {
        Self {
            engine: EngineStatus {
                state: EngineState::Starting,
                message: None,
                version: None,
            },
            consent,
            capture_active: false,
            mic_active: false,
            control_task_id: None,
            input_monitor_armed: false,
            paused_task_id: None,
            last_interrupt: None,
        }
    }
}

/// Global shortcuts the host registers with the OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyAction {
    EmergencyStop,
    Pause,
    PushToTalk,
    ToggleAssistant,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 4] = [
        HotkeyAction::EmergencyStop,
        HotkeyAction::Pause,
        HotkeyAction::PushToTalk,
        HotkeyAction::ToggleAssistant,
    ];

    pub fn name(self) -> &'static str {
        match self {
            HotkeyAction::EmergencyStop => "emergency_stop",
            HotkeyAction::Pause => "pause",
            HotkeyAction::PushToTalk => "push_to_talk",
            HotkeyAction::ToggleAssistant => "toggle_assistant",
        }
    }

    /// Stable id used with the platform's hotkey registration.
    pub(crate) fn id(self) -> u32 {
        match self {
            HotkeyAction::EmergencyStop => 1,
            HotkeyAction::Pause => 2,
            HotkeyAction::PushToTalk => 3,
            HotkeyAction::ToggleAssistant => 4,
        }
    }

    pub(crate) fn from_id(id: u32) -> Option<Self> {
        HotkeyAction::ALL.into_iter().find(|a| a.id() == id)
    }
}

/// Action -> key combination in the protocol format ("ctrl+alt+end").
pub type HotkeyMap = BTreeMap<HotkeyAction, String>;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HotkeyFailure {
    pub action: HotkeyAction,
    pub combo: String,
    pub message: String,
}

/// Which part of the screen Aeris looks at when the engine does not say.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CaptureTarget {
    /// The monitor that shows the window in front.
    #[default]
    Auto,
    /// One monitor (display id from the host's display list, e.g. "d0").
    Display { id: String },
    /// One app window only (private capture: other windows never reach the engine).
    Window { id: String },
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum HostError {
    #[error("{0}")]
    EngineUnavailable(String),
    #[error("{0} cannot be called from the desktop UI")]
    ForbiddenMethod(String),
    #[error("{message}")]
    Rpc {
        code: i64,
        message: String,
        /// Why, as a stable snake_case word the UI can key on (several causes share a code):
        /// the engine's `data.reason`, such as "stt_unconfigured", or the host's own, such as
        /// "microphone_unavailable" and "stopped" from voice.start.
        reason: Option<String>,
    },
    #[error("the engine did not answer in time")]
    Timeout,
    #[error("{0}")]
    InvalidParams(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Platform(String),
    #[error("{0}")]
    Internal(String),
}

impl HostError {
    /// Error code for the shell's bridge (see docs/ui-bridge.md).
    pub fn bridge_code(&self) -> &'static str {
        match self {
            HostError::EngineUnavailable(_) => "engine_unavailable",
            HostError::ForbiddenMethod(_) => "forbidden_method",
            HostError::Rpc { .. } => "rpc_error",
            HostError::Timeout => "timeout",
            HostError::InvalidParams(_) => "invalid_params",
            HostError::NotFound(_) => "not_found",
            HostError::Platform(_) | HostError::Internal(_) => "internal",
        }
    }

    pub fn rpc_code(&self) -> Option<i64> {
        match self {
            HostError::Rpc { code, .. } => Some(*code),
            _ => None,
        }
    }

    pub fn rpc_reason(&self) -> Option<&str> {
        match self {
            HostError::Rpc { reason, .. } => reason.as_deref(),
            _ => None,
        }
    }

    /// An error the engine answered a request with. Its `data.reason` is kept only when it is a
    /// plain snake_case word: the UI keys on it, it is not text to show.
    pub(crate) fn from_engine(error: RpcError) -> Self {
        let reason = error
            .data
            .as_ref()
            .and_then(|data| data.get("reason"))
            .and_then(Value::as_str)
            .filter(|reason| is_reason(reason))
            .map(str::to_owned);
        HostError::Rpc {
            code: error.code,
            message: error.message,
            reason,
        }
    }
}

/// 1 to 64 characters: a lowercase ASCII letter, then lowercase letters, digits or `_`.
fn is_reason(text: &str) -> bool {
    text.len() <= 64
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_serializes_like_the_ui_expects() {
        let mut status = HostStatus::initial(Consent {
            screen: true,
            microphone: false,
        });
        status.control_task_id = Some("t1".into());
        let value = serde_json::to_value(&status).unwrap_or_default();
        assert_eq!(
            value,
            json!({
                "engine": {"state": "starting"},
                "consent": {"screen": true, "microphone": false},
                "capture_active": false,
                "mic_active": false,
                "control_task_id": "t1",
                "input_monitor_armed": false
            })
        );
    }

    #[test]
    fn hotkey_maps_and_capture_targets_parse() {
        let map: HotkeyMap = serde_json::from_value(json!({
            "emergency_stop": "ctrl+alt+end", "push_to_talk": "ctrl+alt+v"
        }))
        .unwrap_or_default();
        assert_eq!(
            map.get(&HotkeyAction::EmergencyStop).map(String::as_str),
            Some("ctrl+alt+end")
        );
        for action in HotkeyAction::ALL {
            assert_eq!(HotkeyAction::from_id(action.id()), Some(action));
        }
        let target: Result<CaptureTarget, _> =
            serde_json::from_value(json!({"kind": "window", "id": "w42"}));
        assert_eq!(
            target.ok(),
            Some(CaptureTarget::Window { id: "w42".into() })
        );
        assert_eq!(
            serde_json::to_value(CaptureTarget::Auto).ok(),
            Some(json!({"kind": "auto"}))
        );
        assert_eq!(HostError::Timeout.bridge_code(), "timeout");
    }

    #[test]
    fn only_plain_engine_reasons_reach_the_ui() {
        let refusal = |data: Option<Value>| {
            HostError::from_engine(aeris_protocol::rpc::RpcError {
                code: -32008,
                message: "no speech recognizer".into(),
                data,
            })
        };
        let unconfigured = refusal(Some(json!({"reason": "stt_unconfigured"})));
        assert_eq!(unconfigured.rpc_code(), Some(-32008));
        assert_eq!(unconfigured.rpc_reason(), Some("stt_unconfigured"));
        assert_eq!(unconfigured.to_string(), "no speech recognizer");
        let odd = [
            json!({"reason": "Stt"}),
            json!({"reason": "a b"}),
            json!({"reason": "<b>click</b>"}),
            json!({"reason": "_x"}),
            json!({"reason": "x".repeat(65)}),
            json!({"reason": ""}),
            json!({"reason": 7}),
            json!("stt_unconfigured"),
        ];
        for data in odd {
            assert_eq!(refusal(Some(data.clone())).rpc_reason(), None, "{data}");
        }
        assert_eq!(
            refusal(Some(json!({"reason": "x".repeat(64)})))
                .rpc_reason()
                .map(str::len),
            Some(64)
        );
        assert_eq!(refusal(None).rpc_reason(), None);
        assert_eq!(HostError::Timeout.rpc_reason(), None);
    }
}
