//! The link to `aeris-host`: starting it (Windows; the macOS adapter is wired separately),
//! registering the shortcuts, keeping Aeris windows out of screen captures, and shutting the
//! host (and with it the engine) down.

use std::sync::Arc;
use std::time::Duration;

use aeris_host::HotkeyFailure;
use tauri::{AppHandle, Manager};

use crate::state::Shell;
use crate::warnings::Warning;

pub use platform::{exclude_windows, start};

/// Starts the host in the background; its state then arrives through `host_status`.
pub fn launch(app: &AppHandle, shell: &Arc<Shell>) {
    let app = app.clone();
    let shell = Arc::clone(shell);
    tauri::async_runtime::spawn(async move { start(&app, &shell).await });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn hotkey_warning(failure: &HotkeyFailure) -> Warning {
    Warning::new(
        "hotkey_unavailable",
        format!(
            "The {} shortcut ({}) could not be registered: {}",
            failure.action.name(),
            failure.combo,
            failure.message
        ),
    )
}

/// Every Aeris window, on top of the content protection set when each window was created.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn exclude_all(app: &AppHandle, shell: &Arc<Shell>) {
    let labels: Vec<String> = app.webview_windows().into_keys().collect();
    exclude_windows(app, shell, labels);
}

/// Stops the host and the engine. Calls still running get a moment to finish first.
pub async fn shutdown(shell: &Shell) {
    let Some(mut host) = shell.host.take() else {
        return;
    };
    for _ in 0..30 {
        match Arc::try_unwrap(host) {
            Ok(owned) => {
                owned.shutdown().await;
                tracing::info!("the Aeris host stopped");
                return;
            }
            Err(shared) => {
                host = shared;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    tracing::warn!("the Aeris host is still busy; stopping it without waiting");
    drop(host);
}

#[cfg(windows)]
mod platform {
    use std::path::Path;
    use std::sync::Arc;

    use aeris_host::{EngineState, HostConfig, HostHandle, HotkeyMap, UiBridge};
    use tauri::{AppHandle, Manager};

    use super::hotkey_warning;
    use crate::bridge::ShellUi;
    use crate::engine::{self, Resolution};
    use crate::state::Shell;
    use crate::warnings::Warning;

    pub async fn start(app: &AppHandle, shell: &Arc<Shell>) {
        let _starting = shell.starting.lock().await;
        if shell.host.is_linked() || shell.is_quitting() {
            return;
        }
        let overrides = engine::Overrides::from_env();
        if overrides.any() {
            tracing::warn!("engine overrides from the environment are in use: {overrides:?}");
        }
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        let dev_dir = engine::dev_engine_dir();
        let resolution = engine::resolve(&engine::Search {
            exe_dir: exe_dir.as_deref(),
            dev_engine_dir: dev_dir.as_deref(),
            overrides: &overrides,
        });
        let (launch, source) = match resolution {
            Resolution::Found { launch, source } => (launch, source),
            Resolution::Missing(message) => {
                tracing::error!("{message}");
                shell.set_offline(EngineState::Failed, &message);
                return;
            }
        };
        tracing::info!(
            program = %launch.program.display(),
            args = ?launch.args,
            cwd = ?launch.cwd,
            "starting the Aeris host; engine: {}",
            source.describe()
        );
        let config = shell.config.get();
        let host_config = HostConfig {
            engine: launch,
            data_dir: None,
            attach: None,
            consent: shell.consent.get(),
            capture_target: config.capture_target.clone(),
        };
        let ui: Arc<dyn UiBridge> = Arc::new(ShellUi::new(
            shell.events.clone(),
            Arc::clone(&shell.pending),
        ));
        let host = match aeris_host::start(host_config, ui) {
            Ok(handle) => shell.host.install(handle),
            Err(error) => {
                tracing::error!("the Aeris host did not start: {error}");
                shell.set_offline(
                    EngineState::Failed,
                    &format!("the native host did not start: {error}"),
                );
                return;
            }
        };
        tracing::info!("the Aeris host is running");
        register_hotkeys(shell, &host, config.hotkeys).await;
        super::exclude_all(app, shell);
    }

    async fn register_hotkeys(shell: &Shell, host: &Arc<HostHandle>, hotkeys: HotkeyMap) {
        let host = Arc::clone(host);
        match tauri::async_runtime::spawn_blocking(move || host.set_hotkeys(hotkeys)).await {
            Ok(failures) => {
                for failure in &failures {
                    shell.warn(hotkey_warning(failure), true);
                }
            }
            Err(error) => tracing::warn!("could not register the shortcuts: {error}"),
        }
    }

    /// Excludes windows from capture through the host, on the thread that owns them. Any
    /// failure is shown to the user (`capture_exclusion_failed`).
    pub fn exclude_windows(app: &AppHandle, shell: &Arc<Shell>, labels: Vec<String>) {
        if labels.is_empty() {
            return;
        }
        let Some(host) = shell.host.get() else {
            return;
        };
        let worker_app = app.clone();
        let worker_shell = Arc::clone(shell);
        let dispatched = app.run_on_main_thread(move || {
            for label in labels {
                let Some(window) = worker_app.get_webview_window(&label) else {
                    continue;
                };
                let excluded = window.hwnd().map_err(|e| e.to_string()).and_then(|hwnd| {
                    host.exclude_from_capture(hwnd.0 as isize)
                        .map_err(|e| e.to_string())
                });
                match excluded {
                    Ok(()) => tracing::debug!("{label} is excluded from screen capture"),
                    Err(reason) => worker_shell.warn(exclusion_warning(&label, &reason), true),
                }
            }
        });
        if let Err(error) = dispatched {
            shell.warn(exclusion_warning("Aeris", &error.to_string()), true);
        }
    }

    fn exclusion_warning(label: &str, reason: &str) -> Warning {
        Warning::new(
            "capture_exclusion_failed",
            format!("The {label} window could not be excluded from screen capture: {reason}"),
        )
    }
}

#[cfg(not(windows))]
mod platform {
    use std::sync::Arc;

    use aeris_host::EngineState;
    use tauri::AppHandle;

    use crate::state::Shell;

    const NOT_AVAILABLE: &str = "the native host is not available on this platform yet";

    pub async fn start(_app: &AppHandle, shell: &Arc<Shell>) {
        tracing::warn!("{NOT_AVAILABLE}");
        shell.set_offline(EngineState::Stopped, NOT_AVAILABLE);
    }

    pub fn exclude_windows(_app: &AppHandle, _shell: &Arc<Shell>, _labels: Vec<String>) {}
}
