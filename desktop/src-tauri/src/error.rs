//! Errors the shell's commands return to the webview (`BridgeError`, docs/ui-bridge.md §3).

use std::fmt;

use aeris_host::HostError;
use serde::Serialize;

/// Longest error message sent to the webview, in characters.
const MAX_MESSAGE_CHARS: usize = 1000;
/// Longest piece of webview input echoed back inside an error message.
const MAX_ECHO_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeErrorCode {
    EngineUnavailable,
    ForbiddenMethod,
    RpcError,
    Timeout,
    NotFound,
    InvalidParams,
    Internal,
}

impl BridgeErrorCode {
    /// Maps `aeris_host::HostError::bridge_code()`; an unknown code is an internal error.
    pub fn from_host_code(code: &str) -> Self {
        match code {
            "engine_unavailable" => Self::EngineUnavailable,
            "forbidden_method" => Self::ForbiddenMethod,
            "rpc_error" => Self::RpcError,
            "timeout" => Self::Timeout,
            "not_found" => Self::NotFound,
            "invalid_params" => Self::InvalidParams,
            _ => Self::Internal,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::EngineUnavailable => "engine_unavailable",
            Self::ForbiddenMethod => "forbidden_method",
            Self::RpcError => "rpc_error",
            Self::Timeout => "timeout",
            Self::NotFound => "not_found",
            Self::InvalidParams => "invalid_params",
            Self::Internal => "internal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BridgeError {
    pub code: BridgeErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpc_code: Option<i64>,
    /// Why an `rpc_error` happened, as a stable word to key on (e.g. "stt_unconfigured").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpc_reason: Option<String>,
}

impl BridgeError {
    pub fn new(code: BridgeErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: clip(message.into(), MAX_MESSAGE_CHARS),
            rpc_code: None,
            rpc_reason: None,
        }
    }

    pub fn engine_unavailable(message: impl Into<String>) -> Self {
        Self::new(BridgeErrorCode::EngineUnavailable, message)
    }

    pub fn forbidden_method(method: &str) -> Self {
        Self::new(
            BridgeErrorCode::ForbiddenMethod,
            format!("{} cannot be called from the desktop UI", echo(method)),
        )
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(BridgeErrorCode::NotFound, message)
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(BridgeErrorCode::Timeout, message)
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(BridgeErrorCode::InvalidParams, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(BridgeErrorCode::Internal, message)
    }
}

impl From<HostError> for BridgeError {
    fn from(error: HostError) -> Self {
        Self {
            code: BridgeErrorCode::from_host_code(error.bridge_code()),
            message: clip(error.to_string(), MAX_MESSAGE_CHARS),
            rpc_code: error.rpc_code(),
            rpc_reason: error.rpc_reason().map(str::to_owned),
        }
    }
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for BridgeError {}

/// Webview input quoted in a message, shortened so a huge value cannot flood the UI or logs.
pub fn echo(input: &str) -> String {
    clip(input.to_string(), MAX_ECHO_CHARS)
}

fn clip(text: String, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text
    } else {
        text.chars().take(max_chars).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn serializes_like_the_ui_expects() {
        let error = BridgeError::not_found("no pending confirmation c1");
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!({"code": "not_found", "message": "no pending confirmation c1"})
        );
        let rpc = BridgeError::from(HostError::Rpc {
            code: -32002,
            message: "the user has not allowed Aeris to use the microphone".into(),
            reason: None,
        });
        assert_eq!(
            serde_json::to_value(&rpc).unwrap(),
            json!({
                "code": "rpc_error",
                "message": "the user has not allowed Aeris to use the microphone",
                "rpc_code": -32002
            })
        );
        let unconfigured = BridgeError::from(HostError::Rpc {
            code: -32008,
            message: "Aeris has no speech recognizer it can use".into(),
            reason: Some("stt_unconfigured".into()),
        });
        assert_eq!(
            serde_json::to_value(&unconfigured).unwrap(),
            json!({
                "code": "rpc_error",
                "message": "Aeris has no speech recognizer it can use",
                "rpc_code": -32008,
                "rpc_reason": "stt_unconfigured"
            })
        );
    }

    #[test]
    fn every_code_has_its_wire_name() {
        let codes = [
            BridgeErrorCode::EngineUnavailable,
            BridgeErrorCode::ForbiddenMethod,
            BridgeErrorCode::RpcError,
            BridgeErrorCode::Timeout,
            BridgeErrorCode::NotFound,
            BridgeErrorCode::InvalidParams,
            BridgeErrorCode::Internal,
        ];
        for code in codes {
            assert_eq!(serde_json::to_value(code).unwrap(), json!(code.as_str()));
            assert_eq!(BridgeErrorCode::from_host_code(code.as_str()), code);
        }
        assert_eq!(
            BridgeErrorCode::from_host_code("something_new"),
            BridgeErrorCode::Internal
        );
    }

    #[test]
    fn host_errors_keep_their_code_and_message() {
        let cases = [
            (
                HostError::EngineUnavailable("the engine is not connected".into()),
                BridgeErrorCode::EngineUnavailable,
            ),
            (
                HostError::ForbiddenMethod("screen.capture".into()),
                BridgeErrorCode::ForbiddenMethod,
            ),
            (HostError::Timeout, BridgeErrorCode::Timeout),
            (
                HostError::InvalidParams("bad".into()),
                BridgeErrorCode::InvalidParams,
            ),
            (
                HostError::NotFound("gone".into()),
                BridgeErrorCode::NotFound,
            ),
            (
                HostError::Platform("no adapter".into()),
                BridgeErrorCode::Internal,
            ),
            (HostError::Internal("bug".into()), BridgeErrorCode::Internal),
        ];
        for (host, code) in cases {
            let message = host.to_string();
            let bridge = BridgeError::from(host);
            assert_eq!(bridge.code, code);
            assert_eq!(bridge.message, message);
            assert_eq!(bridge.rpc_code, None);
            assert_eq!(bridge.rpc_reason, None);
        }
    }

    #[test]
    fn long_messages_and_echoes_are_clipped() {
        let error = BridgeError::internal("x".repeat(5000));
        assert_eq!(error.message.chars().count(), MAX_MESSAGE_CHARS);
        let forbidden = BridgeError::forbidden_method(&"m".repeat(500));
        assert!(forbidden.message.starts_with(&"m".repeat(MAX_ECHO_CHARS)));
        assert!(!forbidden.message.contains(&"m".repeat(MAX_ECHO_CHARS + 1)));
        assert_eq!(forbidden.code, BridgeErrorCode::ForbiddenMethod);
    }
}
