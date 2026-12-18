//! Generates the Tauri context and the access control list of the shell's own commands.
//!
//! Listing the commands here makes Tauri generate `allow-<command>` / `deny-<command>`
//! permissions and stop allowing every command to every window: each window only gets what its
//! capability file in `capabilities/` grants.

const COMMANDS: &[&str] = &[
    "engine_call",
    "confirm_reply",
    "control_reply",
    "pending_questions",
    "emergency_stop",
    "host_status",
    "set_consent",
    "get_desktop_config",
    "set_desktop_config",
    "audio_devices",
    "os_permissions",
    "request_os_permission",
    "open_os_privacy_settings",
    "app_info",
    "show_window",
    "hide_window",
    "quit_app",
    "restart_engine",
];

fn main() {
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS));
    if let Err(error) = tauri_build::try_build(attributes) {
        panic!("tauri-build failed: {error:#}");
    }
}
