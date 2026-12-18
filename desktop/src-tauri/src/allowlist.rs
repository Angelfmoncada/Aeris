//! Engine methods the webview may call through `engine_call` (docs/ui-bridge.md §3). The host
//! enforces its own copy of this list too; both must stay identical.

use serde_json::{Map, Value};

use crate::error::BridgeError;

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
