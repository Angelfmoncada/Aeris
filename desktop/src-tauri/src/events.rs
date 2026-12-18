//! Events for the webviews (docs/ui-bridge.md §4) and who receives each one.
//!
//! Multi-window events are sent with a single filtered emission, so a listener registered on
//! the default (any) target receives them once. The UI listens on its own window
//! (`getCurrentWebviewWindow().listen`), which is what keeps an overlay from receiving another
//! monitor's indications.

use aeris_protocol::{UiConfirmParams, UiRequestControlParams};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, EventTarget};

use crate::overlay;

pub const NOTIFY: &str = "aeris://notify";
pub const OVERLAY: &str = "aeris://overlay";
pub const CONFIRM: &str = "aeris://confirm";
pub const CONTROL: &str = "aeris://control";
pub const RESOLVED: &str = "aeris://resolved";
pub const HOST_STATUS: &str = "aeris://host-status";
pub const WARNING: &str = "aeris://warning";

pub const MAIN: &str = "main";
pub const ASSISTANT: &str = "assistant";

/// `aeris://notify` and `aeris://overlay`.
#[derive(Debug, Clone, Serialize)]
pub struct MethodPayload<'a> {
    pub method: &'a str,
    pub params: &'a Value,
}

/// `aeris://confirm`.
#[derive(Debug, Clone, Serialize)]
pub struct ConfirmPayload<'a> {
    pub params: &'a UiConfirmParams,
}

/// `aeris://control`; `request_id` is assigned by the shell.
#[derive(Debug, Clone, Serialize)]
pub struct ControlPayload<'a> {
    pub request_id: &'a str,
    pub params: &'a UiRequestControlParams,
}

pub fn is_ui_label(label: &str) -> bool {
    label == MAIN || label == ASSISTANT
}

fn target_label(target: &EventTarget) -> Option<&str> {
    match target {
        EventTarget::AnyLabel { label }
        | EventTarget::Window { label }
        | EventTarget::Webview { label }
        | EventTarget::WebviewWindow { label } => Some(label),
        _ => None,
    }
}

fn report(event: &str, result: tauri::Result<()>) {
    if let Err(error) = result {
        tracing::warn!("could not emit {event}: {error}");
    }
}

/// To `main` and `assistant`.
pub fn emit_ui<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    report(
        event,
        app.emit_filter(event, payload, |target| {
            target_label(target).is_some_and(is_ui_label)
        }),
    );
}

/// To every window.
pub fn emit_all<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    report(event, app.emit(event, payload));
}

/// To one window.
pub fn emit_to_label<S: Serialize + Clone>(app: &AppHandle, label: &str, event: &str, payload: S) {
    report(
        event,
        app.emit_filter(event, payload, |target| target_label(target) == Some(label)),
    );
}

/// To every overlay window.
pub fn emit_overlays<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    report(
        event,
        app.emit_filter(event, payload, |target| {
            target_label(target).is_some_and(|label| overlay::index_of(label).is_some())
        }),
    );
}

#[cfg(test)]
mod tests {
    use aeris_protocol::RiskLevel;
    use serde_json::json;

    use super::*;

    #[test]
    fn payloads_serialize_like_the_contract() {
        let params = json!({"state": "thinking"});
        assert_eq!(
            serde_json::to_value(MethodPayload {
                method: "agent.status",
                params: &params
            })
            .unwrap(),
            json!({"method": "agent.status", "params": {"state": "thinking"}})
        );
        let confirm = UiConfirmParams {
            confirm_id: "c1".into(),
            task_id: "t1".into(),
            title: "Delete".into(),
            summary: "Delete 3 files".into(),
            risk: RiskLevel::High,
            category: None,
            target_rect: None,
            timeout_s: 60,
        };
        assert_eq!(
            serde_json::to_value(ConfirmPayload { params: &confirm }).unwrap(),
            json!({"params": {
                "confirm_id": "c1", "task_id": "t1", "title": "Delete",
                "summary": "Delete 3 files", "risk": "high", "timeout_s": 60
            }})
        );
        let control = UiRequestControlParams {
            task_id: "t1".into(),
            reason: "fill the form".into(),
            apps: vec![],
        };
        assert_eq!(
            serde_json::to_value(ControlPayload {
                request_id: "rc1",
                params: &control
            })
            .unwrap(),
            json!({"request_id": "rc1", "params": {"task_id": "t1", "reason": "fill the form"}})
        );
    }

    #[test]
    fn targets_are_matched_by_label() {
        let ui = |target: EventTarget| target_label(&target).is_some_and(is_ui_label);
        assert!(ui(EventTarget::webview_window(MAIN)));
        assert!(ui(EventTarget::webview_window(ASSISTANT)));
        assert!(ui(EventTarget::labeled(MAIN)));
        assert!(!ui(EventTarget::webview_window("overlay-0")));
        assert!(!ui(EventTarget::Any));
        assert!(!ui(EventTarget::App));
    }
}
