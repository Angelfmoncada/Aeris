//! Aeris protocol v1 shared by Aeris Engine (Python) and the native host.
//!
//! The JSON Schema in `protocol/aeris-protocol.v1.schema.json` is the source of truth; these types
//! mirror the parts the native host produces or acts on. Contract tests validate both directions.

pub mod auth;
pub mod media;
pub mod methods;
pub mod rpc;
pub mod types;

pub use types::*;

/// Protocol version spoken by this crate (`session.hello.protocol`).
pub const PROTOCOL_VERSION: u32 = 1;
/// WebSocket path served by the engine.
pub const WS_PATH: &str = "/aeris/v1";
