//! JSON-RPC 2.0 envelopes and error codes.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;
pub const UNAUTHORIZED: i64 = -32001;
pub const FORBIDDEN: i64 = -32002;
pub const BUSY: i64 = -32003;
pub const NOT_FOUND: i64 = -32004;
pub const SAFETY_BLOCKED: i64 = -32005;
pub const TIMEOUT: i64 = -32006;
pub const CANCELLED: i64 = -32007;
pub const UNAVAILABLE: i64 = -32008;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("rpc error {code}: {message}")]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        let mut message = message.into();
        message.truncate(1000);
        Self {
            code,
            message,
            data: None,
        }
    }
}

/// Any message on the wire, classified.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: Value,
        result: Result<Value, RpcError>,
    },
}

#[derive(Deserialize)]
struct Raw {
    jsonrpc: Option<String>,
    #[serde(default)]
    id: Option<Value>,
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RpcError>,
}

impl Incoming {
    pub fn parse(text: &str) -> Result<Self, RpcError> {
        let raw: Raw = serde_json::from_str(text)
            .map_err(|e| RpcError::new(PARSE_ERROR, format!("invalid JSON: {e}")))?;
        if raw.jsonrpc.as_deref() != Some("2.0") {
            return Err(RpcError::new(INVALID_REQUEST, "jsonrpc must be \"2.0\""));
        }
        let params = raw.params.unwrap_or(Value::Object(Default::default()));
        match (raw.method, raw.id) {
            (Some(method), Some(id)) if !id.is_null() => Ok(Self::Request { id, method, params }),
            (Some(method), None) => Ok(Self::Notification { method, params }),
            (None, Some(id)) => {
                let result = match (raw.result, raw.error) {
                    (_, Some(error)) => Err(error),
                    (Some(result), None) => Ok(result),
                    (None, None) => Ok(Value::Null),
                };
                Ok(Self::Response { id, result })
            }
            _ => Err(RpcError::new(
                INVALID_REQUEST,
                "not a JSON-RPC request, notification or response",
            )),
        }
    }
}

pub fn request(id: u64, method: &str, params: &Value) -> String {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

pub fn notification(method: &str, params: &Value) -> String {
    serde_json::json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string()
}

pub fn response(id: &Value, result: &Result<Value, RpcError>) -> String {
    match result {
        Ok(value) => serde_json::json!({"jsonrpc": "2.0", "id": id, "result": value}).to_string(),
        Err(error) => serde_json::json!({"jsonrpc": "2.0", "id": id, "error": error}).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify() {
        let req =
            Incoming::parse(r#"{"jsonrpc":"2.0","id":4,"method":"act.execute","params":{"a":1}}"#);
        assert!(matches!(req, Ok(Incoming::Request { ref method, .. }) if method == "act.execute"));
        let note = Incoming::parse(r#"{"jsonrpc":"2.0","method":"say","params":{}}"#);
        assert!(matches!(note, Ok(Incoming::Notification { .. })));
        let ok = Incoming::parse(r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#);
        assert!(matches!(ok, Ok(Incoming::Response { result: Ok(_), .. })));
        let err =
            Incoming::parse(r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32002,"message":"no"}}"#);
        assert!(matches!(
            err,
            Ok(Incoming::Response {
                result: Err(RpcError {
                    code: FORBIDDEN,
                    ..
                }),
                ..
            })
        ));
        assert!(Incoming::parse(r#"{"id":1,"method":"x"}"#).is_err());
        assert!(Incoming::parse("nope").is_err());
    }
}
