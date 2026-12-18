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
use crate::bridge::UiEvent;
use crate::config::{self, DesktopConfig};
use crate::error::{BridgeError, echo};
use crate::events::{self, ASSISTANT, MAIN};
use crate::host_link;
use crate::locks::lock;
use crate::pending::{AnswerError, PendingKind};
use crate::state::{HOST_NOT_RUNNING, Shell, on_blocking_thread};
use crate::tray;
use crate::voice;

type Shared<'a> = State<'a, Arc<Shell>>;

#[tauri::command(rename_all = "snake_case")]
pub async fn engine_call(
    shell: Shared<'_>,
    method: String,
    params: Option<Value>,
) -> Result<Value, BridgeError> {
    allowlist::check_method(&method)?;
    let params = allowlist::normalize_params(params)?;
    let shell = Arc::clone(shell.inner());
    let result = shell.call(&method, params.clone()).await?;
    voice::track_ui_call(&shell, &method, &params, &result);
    Ok(result)
}

/// Whether a window may approve a question: one of the two windows that show the dialogs,
/// visible and focused, i.e. the one the person is clicking in.
fn may_approve(label: &str, visible: bool, focused: bool) -> bool {
    (label == MAIN || label == ASSISTANT) && visible && focused
}

/// Approvals are checked here, not only in the page: a script in a webview must not be able to
/// approve a question that no person is looking at. Denials are always accepted.
fn require_attended(webview: &Webview) -> Result<(), BridgeError> {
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
    if may_approve(label, visible, focused) {
        Ok(())
    } else {
        tracing::warn!(
            "refused an approval from window {label} (visible={visible}, focused={focused})"
        );
        Err(BridgeError::invalid_params(
            "approve from the Aeris window that shows the question",
        ))
    }
}

fn answer(
    shell: &Shell,
    webview: &Webview,
    kind: PendingKind,
    id: &str,
    yes: bool,
) -> Result<(), BridgeError> {
    if yes {
        require_attended(webview)?;
    }
    match shell.pending.answer(kind, id, yes, Instant::now()) {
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

#[tauri::command(rename_all = "snake_case")]
pub async fn set_desktop_config(
    app: AppHandle,
    shell: Shared<'_>,
    patch: Value,
) -> Result<ConfigUpdate, BridgeError> {
    let shell = Arc::clone(shell.inner());
    let change = shell
        .config
        .update(|current| config::apply_patch(current, &patch))?;
    let (previous, current) = (change.previous, change.current);
    let hotkey_failures = if previous.hotkeys == current.hotkeys {
        Vec::new()
    } else {
        register_hotkeys(&shell, current.hotkeys.clone()).await
    };
    if previous.capture_target != current.capture_target
        && let Some(host) = shell.host.get()
    {
        host.set_capture_target(current.capture_target.clone());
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
