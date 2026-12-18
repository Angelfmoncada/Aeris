//! Aeris native host: starts and supervises the engine sidecar, links to it over an
//! authenticated loopback WebSocket, and is the only component that observes the screen or acts
//! on it, applying its own invariants whatever the engine asks (mode gate, Control grant,
//! emergency stop, takeover, password fields, excluded apps, Aeris windows, integrity levels,
//! task scope and fresh targets).

mod api;
mod config;
mod dispatch;
mod events;
mod executor;
mod handle;
mod link;
mod owner;
mod perception;
mod shared;
mod sidecar;
mod speaker;
mod supervisor;
mod ui_flow;
mod voice;

use std::sync::Arc;

pub use aeris_platform::{AudioDevice, Desktop};
pub use api::{
    CaptureTarget, Consent, EngineState, EngineStatus, HostError, HostStatus, HotkeyAction,
    HotkeyFailure, HotkeyMap, LastInterrupt, UiBridge, UiFuture,
};
pub use config::{AttachTo, EngineLaunch, HostConfig};
pub use handle::HostHandle;
use tokio::sync::{Notify, watch};

/// The platform adapter for this OS.
pub fn default_desktop() -> Result<Arc<dyn Desktop>, HostError> {
    #[cfg(windows)]
    {
        aeris_platform_windows::WindowsDesktop::new()
            .map(|d| Arc::new(d) as Arc<dyn Desktop>)
            .map_err(|e| HostError::Platform(e.message))
    }
    #[cfg(not(windows))]
    {
        Err(HostError::Platform(
            "no platform adapter is built into this host; use start_with_desktop".into(),
        ))
    }
}

/// Start the host with this OS's adapter. Call inside a Tokio runtime; returns at once and
/// reports the engine link through [`UiBridge::host_status`].
pub fn start(config: HostConfig, ui: Arc<dyn UiBridge>) -> Result<HostHandle, HostError> {
    start_with_desktop(config, ui, default_desktop()?)
}

/// Start the host with a given platform adapter (other OS adapters, tests).
pub fn start_with_desktop(
    config: HostConfig,
    ui: Arc<dyn UiBridge>,
    desktop: Arc<dyn Desktop>,
) -> Result<HostHandle, HostError> {
    let runtime = tokio::runtime::Handle::try_current().map_err(|_| {
        HostError::Internal("the Aeris host must be started inside a Tokio runtime".into())
    })?;
    let ownership = owner::Ownership::claim(&desktop);
    let core = Arc::new(shared::Core::new(
        desktop,
        ui,
        config.consent,
        config.capture_target.clone(),
    ));
    core.with(|s| {
        s.policy
            .set_excluded(handle::DEFAULT_EXCLUDED.iter().copied())
    });
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let restart = Arc::new(Notify::new());
    events::start(&core, shutdown_rx.clone());
    events::start_ticker(&core, shutdown_rx.clone());
    speaker::start(&core, shutdown_rx.clone());
    core.publish();
    let supervisor = runtime.spawn(supervisor::run(
        Arc::clone(&core),
        config,
        supervisor::Control {
            shutdown: shutdown_rx,
            restart: Arc::clone(&restart),
        },
    ));
    Ok(HostHandle {
        core,
        ownership,
        shutdown: shutdown_tx,
        restart,
        supervisor: Some(supervisor),
        runtime,
    })
}
