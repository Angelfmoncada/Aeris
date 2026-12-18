//! What the desktop shell holds: calls to the engine (host-role allowlist), stop, consent,
//! hotkeys, capture exclusion and shutdown.

use std::sync::Arc;
use std::time::Duration;

use aeris_platform::AudioDevice;
use aeris_protocol::InterruptKind;
use aeris_protocol::methods;
use aeris_protocol::rpc::FORBIDDEN;
use serde_json::Value;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;

use crate::api::{CaptureTarget, HostError, HostStatus, HotkeyFailure, HotkeyMap};
use crate::events;
use crate::owner::Ownership;
use crate::shared::Core;
use crate::voice;

/// Apps the host keeps away from the engine until the engine's settings arrive.
pub(crate) const DEFAULT_EXCLUDED: &[&str] = &[
    "keepass.exe",
    "keepassxc.exe",
    "1password.exe",
    "bitwarden.exe",
    "lastpass.exe",
    // macOS: the Passwords app and Keychain Access (executable names, as the adapter reports).
    "passwords",
    "keychain access",
];

fn timeout_for(method: &str) -> Duration {
    match method {
        "screen.describe" => Duration::from_secs(120),
        "models.list" | "task.start" | "plan.approve" => Duration::from_secs(45),
        _ => Duration::from_secs(20),
    }
}

/// Keep the host's exclusion list in step with the engine's privacy settings.
pub(crate) fn apply_settings(core: &Core, settings: &Value) {
    let Some(list) = settings
        .pointer("/privacy/excluded_apps")
        .and_then(Value::as_array)
    else {
        return;
    };
    // The host's defaults stay excluded too: the engine can only add to them.
    let names: Vec<&str> = list
        .iter()
        .filter_map(Value::as_str)
        .chain(DEFAULT_EXCLUDED.iter().copied())
        .collect();
    core.with(|s| s.policy.set_excluded(names));
}

pub struct HostHandle {
    pub(crate) core: Arc<Core>,
    /// Whether this host may clear its registrations on the adapter when it stops.
    pub(crate) ownership: Ownership,
    pub(crate) shutdown: watch::Sender<bool>,
    pub(crate) restart: Arc<Notify>,
    pub(crate) supervisor: Option<JoinHandle<()>>,
    pub(crate) runtime: tokio::runtime::Handle,
}

impl std::fmt::Debug for HostHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostHandle").finish_non_exhaustive()
    }
}

impl HostHandle {
    /// Forward a request from the UI to the engine. Only host-role methods the UI may use;
    /// never the control-only ones (screen.capture, screen.elements, action.execute).
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, HostError> {
        if !methods::UI_FORWARDABLE.contains(&method) {
            return Err(HostError::ForbiddenMethod(method.to_string()));
        }
        let consent = self.core.with(|s| s.consent);
        match method {
            // The host owns the microphone: it opens and closes it around the engine's stream.
            "voice.start" => return voice::start(&self.core, params).await,
            "voice.stop" => return voice::stop(&self.core, params).await,
            "screen.describe" if !consent.screen => {
                return Err(HostError::Rpc {
                    code: FORBIDDEN,
                    message: "the user has not allowed Aeris to see the screen".into(),
                    reason: None,
                });
            }
            "task.resume" => {
                if let Some(task) = params.get("task_id").and_then(Value::as_str) {
                    self.core.resume(task);
                }
            }
            _ => {}
        }
        let peer = self
            .core
            .peer()
            .ok_or_else(|| HostError::EngineUnavailable("the engine is not connected".into()))?;
        let result = peer.request(method, &params, timeout_for(method)).await?;
        if matches!(method, "settings.get" | "settings.update") {
            apply_settings(&self.core, &result);
        }
        Ok(result)
    }

    /// Stop the active task now, release held keys and buttons, revoke Control mode.
    pub fn emergency_stop(&self) {
        let task = self.core.latch_stop();
        let core = Arc::clone(&self.core);
        self.runtime.spawn(async move {
            core.finish_stop(task, InterruptKind::StopHotkey, "stop_button")
                .await;
        });
    }

    /// Keep an Aeris window (raw native handle) out of every screen capture.
    pub fn exclude_from_capture(&self, native_window: isize) -> Result<(), HostError> {
        self.core
            .desktop
            .exclude_from_capture(native_window)
            .map_err(|e| {
                // Defense in depth: from now on Aeris windows are also painted over in frames.
                self.core.with(|s| s.exclusion_failed = true);
                HostError::Platform(e.message)
            })
    }

    /// The user's explicit consent. Revoking screen consent forgets every captured pixel;
    /// revoking microphone consent closes an open microphone at once.
    pub fn set_consent(&self, screen: bool, microphone: bool) {
        self.core.with(|s| {
            s.consent.screen = screen;
            s.consent.microphone = microphone;
            if !screen {
                s.frames.clear();
                s.snapshots.clear();
                s.baselines.clear();
            }
        });
        self.core.publish();
        let core = Arc::clone(&self.core);
        self.runtime.spawn(async move {
            if !microphone {
                voice::abort(&core).await;
            }
            core.send_state_now().await
        });
    }

    /// The microphones the user can choose from. An error means this platform cannot record.
    pub async fn microphones(&self) -> Result<Vec<AudioDevice>, HostError> {
        let desktop = Arc::clone(&self.core.desktop);
        tokio::task::spawn_blocking(move || desktop.microphones())
            .await
            .map_err(|e| HostError::Internal(format!("host worker failed: {e}")))?
            .map_err(|e| HostError::Platform(e.message))
    }

    /// Record from this microphone (`AudioDevice::id`) from the next `voice.start` on; `None`
    /// follows the system default.
    pub fn set_microphone(&self, device_id: Option<String>) {
        self.core.voice.set_device(device_id);
    }

    /// The speakers Aeris can play speech on. An error means this platform cannot play streamed
    /// speech (the engine then speaks with the system voice, if any).
    pub async fn speakers(&self) -> Result<Vec<AudioDevice>, HostError> {
        let desktop = Arc::clone(&self.core.desktop);
        tokio::task::spawn_blocking(move || desktop.speakers())
            .await
            .map_err(|e| HostError::Internal(format!("host worker failed: {e}")))?
            .map_err(|e| HostError::Platform(e.message))
    }

    /// Play speech on this speaker (`AudioDevice::id`) from the next reply on; `None` follows the
    /// system default.
    pub fn set_speaker(&self, device_id: Option<String>) {
        self.core.speaker.set_device(device_id);
    }

    /// Register the global shortcuts (replacing earlier ones).
    pub fn set_hotkeys(&self, map: HotkeyMap) -> Vec<HotkeyFailure> {
        events::register_hotkeys(&self.core, &map)
    }

    /// Which monitor or app Aeris looks at by default.
    pub fn set_capture_target(&self, target: CaptureTarget) {
        self.core.with(|s| s.capture_target = target);
    }

    /// Try to start the engine again after it failed.
    pub fn restart_engine(&self) {
        self.restart.notify_one();
    }

    pub fn status(&self) -> HostStatus {
        self.core.status()
    }

    /// Stop the engine and release everything the host holds, including what it registered on
    /// the desktop adapter (event sink, hotkeys, input monitor), unless a newer host took the
    /// same adapter over in the meantime.
    pub async fn shutdown(mut self) {
        self.core.speaker.cut(None);
        voice::abort(&self.core).await;
        let _ = self.shutdown.send(true);
        if let Some(supervisor) = self.supervisor.take()
            && tokio::time::timeout(Duration::from_secs(10), supervisor)
                .await
                .is_err()
        {
            tracing::warn!("the engine supervisor did not stop in time");
        }
        let owner = self.ownership.release();
        let desktop = Arc::clone(&self.core.desktop);
        let _ = tokio::task::spawn_blocking(move || {
            if owner {
                // The shell may hand this adapter to the next host: nothing of this one stays.
                desktop.set_event_sink(Arc::new(|_| {}));
                let _ = desktop.register_hotkeys(&[]);
                let _ = desktop.arm_input_monitor(false);
                desktop.stop_speaking();
            }
            // Never leave a key or button held, whoever owns the adapter now.
            desktop.release_all();
        })
        .await;
    }
}

impl Drop for HostHandle {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
    }
}
