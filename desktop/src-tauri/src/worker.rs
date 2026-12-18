//! The UI worker: the single, ordered consumer of everything the host reports (and of the
//! shell's own events). It routes notifications to the right windows, drives the overlays,
//! acts on shortcuts and keeps the tray menu current.

use std::sync::Arc;

use serde_json::Value;
use tauri::AppHandle;

use crate::app_windows;
use crate::bridge::{UiEvent, UiReceiver};
use crate::events::{self, ASSISTANT, ConfirmPayload, ControlPayload, MethodPayload};
use crate::host_link;
use crate::locks::lock;
use crate::overlay_windows;
use crate::pending::{Dismissal, PendingKind};
use crate::state::{Shell, on_blocking_thread};
use crate::tray;
use crate::voice;
use crate::warnings::Warning;

/// Engine notifications the UI receives as they are (`aeris://notify`).
const FORWARDED: [&str; 6] = [
    "agent.status",
    "task.step",
    "say",
    "transcript",
    "engine.error",
    "audio.stop",
];

pub async fn run(app: AppHandle, shell: Arc<Shell>, mut events: UiReceiver) {
    while let Some(event) = events.recv().await {
        handle(&app, &shell, event).await;
    }
    tracing::debug!("the UI worker stopped");
}

async fn handle(app: &AppHandle, shell: &Arc<Shell>, event: UiEvent) {
    match event {
        UiEvent::Notify { method, params } => on_notify(app, shell, &method, params).await,
        UiEvent::Confirm(params) => {
            events::emit_ui(
                app,
                events::CONFIRM,
                ConfirmPayload {
                    params: params.as_ref(),
                },
            );
            reveal_assistant(app).await;
            shell
                .pending
                .mark_shown(PendingKind::Confirm, &params.confirm_id);
        }
        UiEvent::Control { request_id, params } => {
            events::emit_ui(
                app,
                events::CONTROL,
                ControlPayload {
                    request_id: &request_id,
                    params: &params,
                },
            );
            reveal_assistant(app).await;
            shell.pending.mark_shown(PendingKind::Control, &request_id);
        }
        UiEvent::Resolved(resolved) => events::emit_ui(app, events::RESOLVED, &resolved),
        UiEvent::HostStatus(status) => {
            lock(&shell.ptt).mic_changed(status.mic_active);
            events::emit_all(app, events::HOST_STATUS, status.as_ref());
        }
        UiEvent::Warning { warning, sticky } => deliver_warning(app, shell, &warning, sticky),
        UiEvent::OverlayExpired { index, generation } => {
            let (app, shell) = (app.clone(), Arc::clone(shell));
            on_blocking_thread(move || overlay_windows::expire(&app, &shell, index, generation))
                .await;
        }
    }
}

async fn on_notify(app: &AppHandle, shell: &Arc<Shell>, method: &str, params: Value) {
    match method {
        "ui.point" => point(app, shell, params).await,
        "ui.clear" => {
            let (app, shell) = (app.clone(), Arc::clone(shell));
            on_blocking_thread(move || overlay_windows::clear(&app, &shell, &params)).await;
        }
        "ui.dismiss" => dismiss(app, shell, &params),
        "host.warning" => deliver_warning(app, shell, &Warning::from_host(&params), false),
        "host.hotkey" => {
            forward(app, method, &params);
            on_hotkey(app, shell, &params).await;
        }
        "task.updated" => {
            let pausable = lock(&shell.tasks).update(&params);
            forward(app, method, &params);
            let worker_shell = Arc::clone(shell);
            on_blocking_thread(move || tray::set_pausable(&worker_shell, pausable)).await;
        }
        _ if FORWARDED.contains(&method) => forward(app, method, &params),
        _ => tracing::debug!("notification {method} is not for the UI"),
    }
}

fn forward(app: &AppHandle, method: &str, params: &Value) {
    events::emit_ui(app, events::NOTIFY, MethodPayload { method, params });
}

async fn point(app: &AppHandle, shell: &Arc<Shell>, params: Value) {
    let (worker_app, worker_shell) = (app.clone(), Arc::clone(shell));
    let pointed = tauri::async_runtime::spawn_blocking(move || {
        overlay_windows::point(&worker_app, &worker_shell, &params)
    })
    .await;
    match pointed {
        Ok(Ok(created)) => host_link::exclude_windows(app, shell, created),
        Ok(Err(reason)) => tracing::warn!("ui.point not shown: {reason}"),
        Err(error) => tracing::warn!("ui.point failed: {error}"),
    }
}

/// The host ended a question (timeout or task stopped): close its dialog everywhere.
fn dismiss(app: &AppHandle, shell: &Shell, params: &Value) {
    match serde_json::from_value::<Dismissal>(params.clone()) {
        Ok(dismissal) => {
            for resolved in shell.pending.dismiss(&dismissal) {
                events::emit_ui(app, events::RESOLVED, &resolved);
            }
        }
        Err(error) => tracing::warn!("malformed ui.dismiss: {error}"),
    }
}

/// `host.hotkey` always arrives with `pressed: true`.
async fn on_hotkey(app: &AppHandle, shell: &Arc<Shell>, params: &Value) {
    match params.get("action").and_then(Value::as_str) {
        Some("toggle_assistant") => {
            let app = app.clone();
            on_blocking_thread(move || {
                if let Err(error) = app_windows::toggle_assistant(&app) {
                    tracing::warn!("could not toggle the assistant: {error}");
                }
            })
            .await;
        }
        Some("push_to_talk") => voice::toggle(shell),
        other => tracing::debug!("shortcut {other:?} is handled by the host"),
    }
}

/// A question for the person: show the assistant without taking the focus, so a keystroke
/// meant for another app can never answer it.
async fn reveal_assistant(app: &AppHandle) {
    let app = app.clone();
    on_blocking_thread(move || {
        if let Err(error) = app_windows::show(&app, ASSISTANT, false) {
            tracing::warn!("could not show the assistant: {error}");
        }
    })
    .await;
}

fn deliver_warning(app: &AppHandle, shell: &Shell, warning: &Warning, sticky: bool) {
    tracing::warn!(code = %warning.code, "{}", warning.message);
    if sticky {
        let labels = lock(&shell.warnings).add(warning.clone());
        for label in labels {
            events::emit_to_label(app, &label, events::WARNING, warning);
        }
    } else {
        events::emit_ui(app, events::WARNING, warning);
    }
}
