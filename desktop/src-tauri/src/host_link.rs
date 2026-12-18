//! The link to `aeris-host`: starting it with this system's desktop adapter (Windows and macOS;
//! other systems report that they are not supported yet), handing it the saved microphone and
//! speaker, registering the shortcuts, keeping Aeris windows out of screen captures, and shutting
//! the host (and with it the engine) down.

use std::sync::Arc;
use std::time::Duration;

use tauri::AppHandle;

use crate::state::Shell;

pub use platform::{exclude_windows, prepare, start};

/// Starts the host in the background; its state then arrives through `host_status`.
pub fn launch(app: &AppHandle, shell: &Arc<Shell>) {
    let app = app.clone();
    let shell = Arc::clone(shell);
    tauri::async_runtime::spawn(async move { start(&app, &shell).await });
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

#[cfg(any(windows, target_os = "macos"))]
mod platform {
    use std::path::Path;
    use std::sync::Arc;

    use aeris_host::{EngineState, HostConfig, HostHandle, HotkeyFailure, HotkeyMap, UiBridge};
    use tauri::{AppHandle, Manager};

    pub use adapter::prepare;

    use crate::audio;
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
        let host = match adapter::start_host(app, host_config, ui) {
            Ok(handle) => {
                // Before the handle is shared: the first recording already uses the saved devices.
                audio::apply(&handle, None, &config);
                shell.host.install(handle)
            }
            Err(reason) => {
                tracing::error!("the Aeris host did not start: {reason}");
                shell.set_offline(
                    EngineState::Failed,
                    &format!("the native host did not start: {reason}"),
                );
                return;
            }
        };
        tracing::info!("the Aeris host is running");
        register_hotkeys(shell, &host, config.hotkeys).await;
        exclude_all(app, shell);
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

    fn hotkey_warning(failure: &HotkeyFailure) -> Warning {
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
    fn exclude_all(app: &AppHandle, shell: &Arc<Shell>) {
        let labels: Vec<String> = app.webview_windows().into_keys().collect();
        exclude_windows(app, shell, labels);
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
                let excluded = adapter::native_window(&window).and_then(|native| {
                    host.exclude_from_capture(native).map_err(|e| e.to_string())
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

    #[cfg(windows)]
    mod adapter {
        use std::sync::Arc;

        use aeris_host::{HostConfig, HostHandle, UiBridge};
        use tauri::{App, AppHandle, WebviewWindow};

        /// Nothing to prepare: the host creates the Windows adapter itself at each start.
        pub fn prepare(_app: &App) {}

        pub fn start_host(
            _app: &AppHandle,
            config: HostConfig,
            ui: Arc<dyn UiBridge>,
        ) -> Result<HostHandle, String> {
            aeris_host::start(config, ui).map_err(|error| error.to_string())
        }

        /// The window's `HWND`.
        pub fn native_window(window: &WebviewWindow) -> Result<isize, String> {
            window
                .hwnd()
                .map(|hwnd| hwnd.0 as isize)
                .map_err(|error| error.to_string())
        }
    }

    #[cfg(target_os = "macos")]
    mod adapter {
        use std::sync::Arc;

        use aeris_host::{Desktop, HostConfig, HostHandle, UiBridge};
        use aeris_platform_macos::MacDesktop;
        use tauri::{App, AppHandle, Manager, WebviewWindow};

        /// The macOS adapter, shared by every host start. It is created once per process and on
        /// the main thread: its AppKit and Carbon work runs on the main run loop.
        struct MacAdapter(Result<Arc<MacDesktop>, String>);

        /// Creates the adapter. Called once, from the app's setup, which Tauri runs on the main
        /// thread once the event loop is up. A failure is reported when the host starts.
        pub fn prepare(app: &App) {
            let adapter = MacDesktop::new().map(Arc::new).map_err(|error| {
                tracing::error!("the macOS adapter did not start: {}", error.message);
                format!("the macOS adapter did not start: {}", error.message)
            });
            app.manage(MacAdapter(adapter));
        }

        pub fn start_host(
            app: &AppHandle,
            config: HostConfig,
            ui: Arc<dyn UiBridge>,
        ) -> Result<HostHandle, String> {
            let Some(adapter) = app.try_state::<MacAdapter>() else {
                return Err("the macOS adapter was not prepared".into());
            };
            let desktop: Arc<dyn Desktop> = adapter.0.clone()?;
            aeris_host::start_with_desktop(config, ui, desktop).map_err(|error| error.to_string())
        }

        /// The window's `NSWindow` pointer. The host only compares it with Aeris's own windows;
        /// it never dereferences it.
        pub fn native_window(window: &WebviewWindow) -> Result<isize, String> {
            window
                .ns_window()
                .map(|ns_window| ns_window as isize)
                .map_err(|error| error.to_string())
        }
    }
}

/// No desktop adapter exists for this system: the host does not start, and the UI shows why in
/// place of an engine state.
#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use std::sync::Arc;

    use aeris_host::EngineState;
    use tauri::{App, AppHandle};

    use crate::state::Shell;

    const UNSUPPORTED: &str = "this operating system is not supported yet: Aeris can see and use \
                               the desktop only on Windows and macOS";

    pub fn prepare(_app: &App) {}

    pub async fn start(_app: &AppHandle, shell: &Arc<Shell>) {
        tracing::warn!("{UNSUPPORTED}");
        shell.set_offline(EngineState::Stopped, UNSUPPORTED);
    }

    pub fn exclude_windows(_app: &AppHandle, _shell: &Arc<Shell>, _labels: Vec<String>) {}
}
