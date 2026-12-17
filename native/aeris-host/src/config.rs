//! How the host starts or finds the engine, and the user's initial choices.

use std::path::PathBuf;

use crate::api::{CaptureTarget, Consent};

/// Command that starts the engine sidecar (`aeris-engine serve`). The host adds nothing to the
/// arguments: the engine reads the host token from the first stdin line by default.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EngineLaunch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

/// An engine that is already running (development and tests): the host connects to it with
/// the host token the engine was given (`aeris-engine serve --host-token env`).
#[derive(Clone, PartialEq, Eq)]
pub struct AttachTo {
    pub port: u16,
    pub host_token: String,
}

impl std::fmt::Debug for AttachTo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttachTo")
            .field("port", &self.port)
            .field("host_token", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostConfig {
    pub engine: EngineLaunch,
    /// Engine data directory (passed as AERIS_HOME); None keeps the engine's default.
    pub data_dir: Option<PathBuf>,
    /// Connect to a running engine instead of starting one (development and tests only).
    pub attach: Option<AttachTo>,
    /// Consent the user already gave (persisted by the shell).
    pub consent: Consent,
    pub capture_target: CaptureTarget,
}
