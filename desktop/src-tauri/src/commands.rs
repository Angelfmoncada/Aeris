//! Commands the webviews invoke (docs/ui-bridge.md §3). Which window may call which command is
//! decided by the capability files in `capabilities/`.

use std::sync::Arc;
use std::time::Instant;

use aeris_host::{Consent, HostStatus, HotkeyFailure, HotkeyMap};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, State, Webview};

use crate::allowlist;
use crate::app_windows;
use crate::audio::{self, AudioDevices, DeviceKind};
use crate::bridge::UiEvent;
use crate::config::{self, DesktopConfig};
use crate::error::{BridgeError, echo};
use crate::events::{self, ASSISTANT, MAIN};
use crate::host_link;
use crate::locks::lock;
use crate::pending::{AnswerError, PendingKind, Viewer, WaitingQuestion};
use crate::privacy::{self, OsPermissionKind, OsPermissions};
use crate::state::{HOST_NOT_RUNNING, Shell, on_blocking_thread};
use crate::tray;
use crate::voice;

type Shared<'a> = State<'a, Arc<Shell>>;

/// Methods that act for the person (`allowlist::attended_windows`) are sent only from their
/// windows while the person is using them; the rest go through as they are.
#[tauri::command(rename_all = "snake_case")]
pub async fn engine_call(
    webview: Webview,
    shell: Shared<'_>,
    method: String,
    params: Option<Value>,
) -> Result<Value, BridgeError> {
    allowlist::check_method(&method)?;
    let params = allowlist::normalize_params(params)?;
    if let Some(windows) = allowlist::attended_windows(&method) {
        require_attended(&webview, windows, &method, || in_front(&method, windows))?;
    }
    let shell = Arc::clone(shell.inner());
    let result = shell.call(&method, params.clone()).await?;
    voice::track_ui_call(&shell, &method, &params, &result);
    Ok(result)
}

/// The windows that show the questions, and so the only ones that may approve them.
const APPROVING_WINDOWS: &[&str] = &[MAIN, ASSISTANT];

/// The refusal of an (allowlisted) engine method sent while its window was not in front.
fn in_front(method: &str, windows: &[&str]) -> String {
    let place = if windows.contains(&ASSISTANT) {
        "the Aeris main window or assistant"
    } else {
        "the Aeris main window"
    };
    format!("{method} needs {place} in front")
}

/// Whether a window may act for the person: one of `windows`, visible and focused, i.e. the one
/// the person is using right now.
fn may_act(windows: &[&str], label: &str, visible: bool, focused: bool) -> bool {
    windows.contains(&label) && visible && focused
}

/// Checked here, not only in the page: a script in a webview must not act for a person who is
/// not looking at it (approve a question or a plan, change settings or keys, clear the
/// history). Refuses `action` unless the calling window is one of `windows`, visible and
/// focused. Only the action's name is logged, never its params.
fn require_attended(
    webview: &Webview,
    windows: &[&str],
    action: &str,
    refusal: impl FnOnce() -> String,
) -> Result<(), BridgeError> {
    let label = webview.label();
    let (visible, focused) = webview
        .app_handle()
        .get_webview_window(label)
        .map(|window| {
            (
                window.is_visible().unwrap_or(false),
                window.is_focused().unwrap_or(false),
            )
        })
        .unwrap_or((false, false));
    if may_act(windows, label, visible, focused) {
        Ok(())
    } else {
        tracing::warn!(
            action,
            label,
            visible,
            focused,
            "refused an action from a window the person is not using"
        );
        Err(BridgeError::invalid_params(refusal()))
    }
}

fn answer(
    shell: &Shell,
    webview: &Webview,
    kind: PendingKind,
    id: &str,
    yes: bool,
) -> Result<(), BridgeError> {
    // Denials are always accepted.
    if yes {
        require_attended(webview, APPROVING_WINDOWS, kind.describe(), || {
            "approve from the Aeris window that shows the question".to_string()
        })?;
    }
    let from = Viewer::from_label(webview.label());
    match shell.pending.answer(kind, id, yes, from, Instant::now()) {
        Ok(resolved) => {
            shell.send(UiEvent::Resolved(resolved));
            Ok(())
        }
        Err(AnswerError::Unknown) => Err(BridgeError::not_found(format!(
            "no pending {} with id {}",
            kind.describe(),
            echo(id)
        ))),
        Err(AnswerError::Ended(resolved)) => {
            shell.send(UiEvent::Resolved(resolved));
            Err(BridgeError::not_found(format!(
                "the {} has already ended",
                kind.describe()
            )))
        }
        Err(AnswerError::TooSoon) => Err(BridgeError::invalid_params(format!(
            "the {} was approved before it was shown long enough; it is still open",
            kind.describe()
        ))),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn confirm_reply(
    webview: Webview,
    shell: Shared<'_>,
    confirm_id: String,
    approved: bool,
) -> Result<(), BridgeError> {
    answer(
        &shell,
        &webview,
        PendingKind::Confirm,
        &confirm_id,
        approved,
    )
}

#[tauri::command(rename_all = "snake_case")]
pub fn control_reply(
    webview: Webview,
    shell: Shared<'_>,
    request_id: String,
    granted: bool,
) -> Result<(), BridgeError> {
    answer(&shell, &webview, PendingKind::Control, &request_id, granted)
}

/// The confirmations and Control requests still waiting, oldest first, for a page that loads
/// again, each with the time left before its deadline. Each one counts as shown anew in the
/// calling window only: an approval from there waits for the arming delay again, so a reloaded
/// page cannot approve at once what it has just put back on screen, and asking again and again
/// never delays the other window.
#[tauri::command(rename_all = "snake_case")]
pub fn pending_questions(
    webview: Webview,
    shell: Shared<'_>,
) -> Result<Vec<WaitingQuestion>, BridgeError> {
    let Some(viewer) = Viewer::from_label(webview.label()) else {
        return Err(BridgeError::invalid_params(
            "only the Aeris main window and assistant show questions",
        ));
    };
    Ok(shell.pending.reshow(viewer, Instant::now()))
}

#[tauri::command(rename_all = "snake_case")]
pub fn emergency_stop(shell: Shared<'_>) -> Result<(), BridgeError> {
    match shell.host.get() {
        Some(host) => host.emergency_stop(),
        None => tracing::info!("emergency stop: {HOST_NOT_RUNNING}; nothing is running"),
    }
    Ok(())
}

/// The first call after a page load also replays the warnings found while it was loading.
#[tauri::command(rename_all = "snake_case")]
pub fn host_status(webview: Webview, shell: Shared<'_>) -> HostStatus {
    let status = shell.status();
    let replay = lock(&shell.warnings).take_replay(webview.label());
    for warning in &replay {
        events::emit_to_label(
            webview.app_handle(),
            webview.label(),
            events::WARNING,
            warning,
        );
    }
    status
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_consent(
    shell: Shared<'_>,
    screen: bool,
    microphone: bool,
) -> Result<HostStatus, BridgeError> {
    let next = Consent { screen, microphone };
    let previous = shell.consent.get();
    let revoking = (previous.screen && !screen) || (previous.microphone && !microphone);
    let host = shell.host.get();
    // A revocation takes effect at once, even if it cannot be saved.
    if revoking && let Some(host) = &host {
        host.set_consent(screen, microphone);
    }
    if let Err(error) = shell.consent.save(next) {
        if revoking {
            shell.consent.set_for_session(next);
            if host.is_none() {
                shell.refresh_offline_consent();
            }
        }
        return Err(error);
    }
    match host {
        Some(host) => {
            if !revoking {
                host.set_consent(screen, microphone);
            }
            Ok(host.status())
        }
        None => Ok(shell.refresh_offline_consent()),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_desktop_config(shell: Shared<'_>) -> DesktopConfig {
    shell.config.get()
}

#[derive(Debug, Serialize)]
pub struct ConfigUpdate {
    config: DesktopConfig,
    hotkey_failures: Vec<HotkeyFailure>,
}

/// A new microphone or speaker is checked against the host's current list before anything is
/// saved; `null` (the system default) is always accepted. The check must have asked the host
/// that is still linked when the settings are saved.
#[tauri::command(rename_all = "snake_case")]
pub async fn set_desktop_config(
    app: AppHandle,
    shell: Shared<'_>,
    patch: Value,
) -> Result<ConfigUpdate, BridgeError> {
    let shell = Arc::clone(shell.inner());
    let host = shell.host.get();
    let snapshot = shell.config.get();
    let preview = config::apply_patch(&snapshot, &patch).map_err(BridgeError::invalid_params)?;
    let checked = audio::check_choices(&snapshot, &preview, |kind| {
        shell.devices.host_listing(host.as_ref(), kind)
    })
    .await?;
    let change = shell.config.update(|current| {
        let next = config::apply_patch(current, &patch)?;
        checked.cover(current, &next)?;
        checked.require_same_host(host.as_ref(), shell.host.get().as_ref())?;
        Ok(next)
    })?;
    let (previous, current) = (change.previous, change.current);
    let hotkey_failures = if previous.hotkeys == current.hotkeys {
        Vec::new()
    } else {
        register_hotkeys(&shell, current.hotkeys.clone()).await
    };
    if let Some(host) = shell.host.get() {
        if previous.capture_target != current.capture_target {
            host.set_capture_target(current.capture_target.clone());
        }
        audio::apply(&host, Some(&previous), &current);
    }
    if previous.language != current.language {
        let (worker_shell, language) = (Arc::clone(&shell), current.language);
        on_blocking_thread(move || tray::relabel(&worker_shell, language)).await;
    }
    if previous.assistant_position != current.assistant_position
        && let Some(position) = current.assistant_position
    {
        on_blocking_thread(move || {
            if let Err(error) = app_windows::move_assistant(&app, position) {
                tracing::warn!("could not move the assistant: {error}");
            }
        })
        .await;
    }
    Ok(ConfigUpdate {
        config: current,
        hotkey_failures,
    })
}

/// The microphones and speakers the person can choose in the settings. Each list is waited for
/// at most `audio::LIST_LIMIT` on its own; a list that cannot be had is `null`, with its reason
/// (`unsupported`, `host_stopped` or `timeout`). It never fails; Tauri needs a `Result` for an
/// async command that borrows its state.
#[tauri::command(rename_all = "snake_case")]
pub async fn audio_devices(shell: Shared<'_>) -> Result<AudioDevices, BridgeError> {
    let host = shell.host.get();
    let (microphones, speakers) = tokio::join!(
        shell
            .devices
            .host_listing(host.as_ref(), DeviceKind::Microphone),
        shell
            .devices
            .host_listing(host.as_ref(), DeviceKind::Speaker),
    );
    Ok(AudioDevices::new(microphones, speakers))
}

/// macOS privacy permissions as they are now; `null` on other systems. The macOS calls run on
/// the main thread (`privacy::MainThread`), whatever thread this command runs on.
#[tauri::command(rename_all = "snake_case")]
pub async fn os_permissions(app: AppHandle) -> Result<Option<OsPermissions>, BridgeError> {
    privacy::current(&app).await
}

/// Shows macOS's own prompt for one permission and returns all of them as they are afterwards.
/// Like `os_permissions`, the macOS calls run on the main thread.
#[tauri::command(rename_all = "snake_case")]
pub async fn request_os_permission(
    app: AppHandle,
    kind: Value,
) -> Result<OsPermissions, BridgeError> {
    let kind = OsPermissionKind::parse(kind)?;
    privacy::request(&app, kind).await
}

/// Opens the System Settings pane of one permission. The address comes from the shell's fixed
/// table; the webview only names the permission.
#[tauri::command(rename_all = "snake_case")]
pub async fn open_os_privacy_settings(kind: Value) -> Result<(), BridgeError> {
    let kind = OsPermissionKind::parse(kind)?;
    privacy::open_settings(kind.settings_url()).await
}

async fn register_hotkeys(shell: &Shell, hotkeys: HotkeyMap) -> Vec<HotkeyFailure> {
    let Some(host) = shell.host.get() else {
        return hotkeys
            .into_iter()
            .map(|(action, combo)| HotkeyFailure {
                action,
                combo,
                message: HOST_NOT_RUNNING.to_string(),
            })
            .collect();
    };
    let requested = hotkeys.clone();
    match tauri::async_runtime::spawn_blocking(move || host.set_hotkeys(hotkeys)).await {
        Ok(failures) => failures,
        Err(error) => requested
            .into_iter()
            .map(|(action, combo)| HotkeyFailure {
                action,
                combo,
                message: format!("the shortcuts could not be registered: {error}"),
            })
            .collect(),
    }
}

#[derive(Debug, Serialize)]
pub struct AppInfo {
    version: String,
    platform: &'static str,
    arch: &'static str,
}

#[tauri::command(rename_all = "snake_case")]
pub fn app_info(app: AppHandle) -> AppInfo {
    let platform = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    AppInfo {
        version: app.package_info().version.to_string(),
        platform,
        arch: std::env::consts::ARCH,
    }
}

fn ui_label(label: &str) -> Result<&'static str, BridgeError> {
    match label {
        MAIN => Ok(MAIN),
        ASSISTANT => Ok(ASSISTANT),
        other => Err(BridgeError::invalid_params(format!(
            "unknown window '{}'",
            echo(other)
        ))),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn show_window(app: AppHandle, label: String) -> Result<(), BridgeError> {
    let label = ui_label(&label)?;
    app_windows::show(&app, label, true).map_err(|e| BridgeError::internal(e.to_string()))
}

#[tauri::command(rename_all = "snake_case")]
pub fn hide_window(app: AppHandle, label: String) -> Result<(), BridgeError> {
    let label = ui_label(&label)?;
    app_windows::hide(&app, label).map_err(|e| BridgeError::internal(e.to_string()))
}

#[tauri::command(rename_all = "snake_case")]
pub fn quit_app(app: AppHandle) {
    crate::lifecycle::request_quit(&app);
}

/// "Retry" when the engine failed: restarts the engine, or starts the host if it never started.
#[tauri::command(rename_all = "snake_case")]
pub async fn restart_engine(app: AppHandle, shell: Shared<'_>) -> Result<(), BridgeError> {
    let shell = Arc::clone(shell.inner());
    if let Some(host) = shell.host.get() {
        host.restart_engine();
        return Ok(());
    }
    host_link::start(&app, &shell).await;
    if shell.host.is_linked() {
        Ok(())
    } else {
        let status = shell.status();
        Err(BridgeError::engine_unavailable(
            status
                .engine
                .message
                .unwrap_or_else(|| HOST_NOT_RUNNING.to_string()),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::BridgeErrorCode;

    #[test]
    fn only_the_visible_focused_dialog_window_may_approve() {
        let may_approve =
            |label, visible, focused| may_act(APPROVING_WINDOWS, label, visible, focused);
        assert!(may_approve("assistant", true, true));
        assert!(may_approve("main", true, true));
        assert!(!may_approve("assistant", false, true), "hidden");
        assert!(
            !may_approve("main", true, false),
            "not the window being used"
        );
        assert!(
            !may_approve("overlay-0", true, true),
            "overlays never answer"
        );
        assert!(!may_approve("Main", true, true));
    }

    #[test]
    fn acting_engine_methods_need_their_window_in_front() {
        let main_only = allowlist::attended_windows("settings.update").unwrap();
        let either = allowlist::attended_windows("plan.approve").unwrap();
        for label in ["main", "assistant", "overlay-0", "Main", ""] {
            for visible in [false, true] {
                for focused in [false, true] {
                    let in_use = visible && focused;
                    assert_eq!(
                        may_act(main_only, label, visible, focused),
                        in_use && label == "main",
                        "main only: {label:?} visible={visible} focused={focused}"
                    );
                    assert_eq!(
                        may_act(either, label, visible, focused),
                        in_use && (label == "main" || label == "assistant"),
                        "main or assistant: {label:?} visible={visible} focused={focused}"
                    );
                }
            }
        }
        assert_eq!(
            in_front("secrets.set", main_only),
            "secrets.set needs the Aeris main window in front"
        );
        assert_eq!(
            in_front("plan.approve", either),
            "plan.approve needs the Aeris main window or assistant in front"
        );
    }

    /// The windows and permissions a capability file grants.
    fn capability(file: &str) -> (Vec<String>, Vec<String>) {
        let parsed: Value = serde_json::from_str(file).unwrap();
        let strings = |key: &str| -> Vec<String> {
            parsed[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect()
        };
        (strings("windows"), strings("permissions"))
    }

    #[test]
    fn device_permission_and_question_commands_reach_only_their_windows() {
        let (main_windows, main) = capability(include_str!("../capabilities/main.json"));
        let (assistant_windows, assistant) =
            capability(include_str!("../capabilities/assistant.json"));
        let (overlay_windows, overlay) = capability(include_str!("../capabilities/overlay.json"));
        assert_eq!(main_windows, vec!["main"]);
        assert_eq!(assistant_windows, vec!["assistant"]);
        assert_eq!(overlay_windows, vec!["overlay-*"]);
        let has = |granted: &[String], permission: &str| granted.iter().any(|p| p == permission);
        for main_only in [
            "allow-audio-devices",
            "allow-os-permissions",
            "allow-request-os-permission",
            "allow-open-os-privacy-settings",
            "allow-set-desktop-config",
            "allow-set-consent",
        ] {
            assert!(has(&main, main_only), "{main_only}");
            assert!(!has(&assistant, main_only), "{main_only}");
            assert!(!has(&overlay, main_only), "{main_only}");
        }
        assert!(has(&main, "allow-pending-questions"));
        assert!(has(&assistant, "allow-pending-questions"));
        assert!(
            overlay.iter().all(|p| p.starts_with("core:")),
            "overlays get no shell command: {overlay:?}"
        );
    }

    #[test]
    fn only_ui_windows_can_be_shown_or_hidden() {
        assert_eq!(ui_label("main").unwrap(), "main");
        assert_eq!(ui_label("assistant").unwrap(), "assistant");
        for bad in ["overlay-0", "Main", "", "main "] {
            assert_eq!(
                ui_label(bad).unwrap_err().code,
                BridgeErrorCode::InvalidParams
            );
        }
    }
}
