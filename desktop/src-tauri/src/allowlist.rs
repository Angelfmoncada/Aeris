//! Engine methods the webview may call through `engine_call` (docs/ui-bridge.md §3). The host
//! enforces its own copy of this list too; both must stay identical.

use serde_json::{Map, Value};

use crate::error::BridgeError;
use crate::events::{ASSISTANT, MAIN};

pub const ENGINE_CALL_ALLOWLIST: [&str; 20] = [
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
    "session.status",
];

/// Exact, case-sensitive match against the allowlist.
pub fn check_method(method: &str) -> Result<(), BridgeError> {
    if ENGINE_CALL_ALLOWLIST.contains(&method) {
        Ok(())
    } else {
        Err(BridgeError::forbidden_method(method))
    }
}

/// The window that manages settings, keys and history.
const MAIN_ONLY: &[&str] = &[MAIN];
/// The windows that show the person's questions (plans to approve among them).
const MAIN_OR_ASSISTANT: &[&str] = &[MAIN, ASSISTANT];

/// The windows that may send `method`, and only while the person is using them (visible and
/// focused), for the methods that act for the person: approving a plan, changing the engine's
/// settings or keys, deleting the history. A script in a webview must not do those while nobody
/// is looking. `None`: no such gate (tasks, voice, screen description, the read-only queries).
pub fn attended_windows(method: &str) -> Option<&'static [&'static str]> {
    match method {
        "plan.approve" => Some(MAIN_OR_ASSISTANT),
        "settings.update" | "secrets.set" | "secrets.delete" | "history.clear" => Some(MAIN_ONLY),
        _ => None,
    }
}

/// JSON-RPC params for the engine: absent or `null` become `{}`; anything but an object is refused.
pub fn normalize_params(params: Option<Value>) -> Result<Value, BridgeError> {
    match params {
        None | Some(Value::Null) => Ok(Value::Object(Map::new())),
        Some(Value::Object(map)) => Ok(Value::Object(map)),
        Some(_) => Err(BridgeError::invalid_params("params must be a JSON object")),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::error::BridgeErrorCode;
    use serde_json::json;

    #[test]
    fn matches_the_hosts_list_exactly() {
        let shell: BTreeSet<&str> = ENGINE_CALL_ALLOWLIST.iter().copied().collect();
        let host: BTreeSet<&str> = aeris_protocol::methods::UI_FORWARDABLE
            .iter()
            .copied()
            .collect();
        assert_eq!(shell.len(), ENGINE_CALL_ALLOWLIST.len(), "no duplicates");
        assert_eq!(shell, host);
    }

    #[test]
    fn accepts_every_listed_method() {
        for method in ENGINE_CALL_ALLOWLIST {
            assert!(check_method(method).is_ok(), "{method}");
        }
    }

    #[test]
    fn refuses_control_only_and_unknown_methods() {
        for method in [
            "screen.capture",
            "screen.elements",
            "action.execute",
            "session.hello",
            "Task.start",
            " task.start",
            "task.start ",
            "task.start\0",
            "",
            "task",
        ] {
            let error = check_method(method).unwrap_err();
            assert_eq!(error.code, BridgeErrorCode::ForbiddenMethod, "{method:?}");
        }
    }

    /// The methods that need a person at the window, as `attended_windows` lists them.
    const GATED: [&str; 5] = [
        "plan.approve",
        "settings.update",
        "secrets.set",
        "secrets.delete",
        "history.clear",
    ];

    #[test]
    fn every_gated_method_is_an_allowed_one() {
        for method in GATED {
            assert!(ENGINE_CALL_ALLOWLIST.contains(&method), "{method}");
            assert!(attended_windows(method).is_some(), "{method}");
        }
    }

    #[test]
    fn only_acting_methods_need_a_person_at_the_window() {
        assert_eq!(
            attended_windows("plan.approve"),
            Some(&["main", "assistant"][..])
        );
        for method in [
            "settings.update",
            "secrets.set",
            "secrets.delete",
            "history.clear",
        ] {
            assert_eq!(attended_windows(method), Some(&["main"][..]), "{method}");
        }
        for read_only in [
            "task.get",
            "task.list",
            "settings.get",
            "secrets.status",
            "models.list",
            "history.list",
            "telemetry.summary",
            "session.status",
        ] {
            assert_eq!(attended_windows(read_only), None, "{read_only}");
        }
        let gated: Vec<&str> = ENGINE_CALL_ALLOWLIST
            .into_iter()
            .filter(|method| attended_windows(method).is_some())
            .collect();
        assert_eq!(gated, GATED, "no other allowed method is gated");
        assert_eq!(attended_windows("Plan.approve"), None);
        assert_eq!(attended_windows("plan.approve "), None);
    }

    #[test]
    fn params_must_be_an_object() {
        assert_eq!(normalize_params(None).unwrap(), json!({}));
        assert_eq!(normalize_params(Some(Value::Null)).unwrap(), json!({}));
        assert_eq!(
            normalize_params(Some(json!({"task_id": "t1"}))).unwrap(),
            json!({"task_id": "t1"})
        );
        for bad in [json!([1, 2]), json!("x"), json!(3), json!(true)] {
            assert_eq!(
                normalize_params(Some(bad)).unwrap_err().code,
                BridgeErrorCode::InvalidParams
            );
        }
    }
}
