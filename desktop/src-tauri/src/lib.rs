//! Aeris Desktop shell (Tauri 2): windows, tray / menu bar, the UI bridge (commands and
//! events, docs/ui-bridge.md), local preferences and the link to the native host
//! (`aeris-host`), which alone observes the screen and acts on it.

#![forbid(unsafe_code)]

mod allowlist;
mod app_windows;
mod audio;
mod bridge;
mod commands;
mod config;
// Only Windows and macOS start the host (and so the engine) for now.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
mod engine;
mod error;
mod events;
mod host_link;
mod hotkeys;
mod i18n;
mod lifecycle;
mod locks;
mod overlay;
mod overlay_windows;
mod pending;
mod placement;
mod privacy;
mod ptt;
mod state;
mod store;
mod tasks;
mod tray;
mod voice;
mod warnings;
mod worker;

use std::sync::Arc;

use tauri::Manager;
use tauri::webview::PageLoadEvent;

use crate::locks::lock;
use crate::state::Shell;

/// Log filter from `AERIS_LOG` (e.g. `debug`, `aeris_desktop_lib=debug`), `info` by default.
fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("AERIS_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

pub fn run() -> tauri::Result<()> {
    init_logging();
    let app = tauri::Builder::default()
        // First, so a second launch only brings the running instance forward.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Err(error) = app_windows::reveal_main(app) {
                tracing::warn!("could not bring Aeris forward: {error}");
            }
        }))
        .invoke_handler(tauri::generate_handler![
            commands::engine_call,
            commands::confirm_reply,
            commands::control_reply,
            commands::pending_questions,
            commands::emergency_stop,
            commands::host_status,
            commands::set_consent,
            commands::get_desktop_config,
            commands::set_desktop_config,
            commands::audio_devices,
            commands::os_permissions,
            commands::request_os_permission,
            commands::open_os_privacy_settings,
            commands::app_info,
            commands::show_window,
            commands::hide_window,
            commands::quit_app,
            commands::restart_engine,
        ])
        .on_window_event(app_windows::on_window_event)
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), PageLoadEvent::Started)
                && let Some(shell) = webview.try_state::<Arc<Shell>>()
            {
                lock(&shell.warnings).page_loading(webview.label());
            }
        })
        .setup(state::setup)
        .build(tauri::generate_context!())?;
    app.run(lifecycle::on_run_event);
    Ok(())
}
