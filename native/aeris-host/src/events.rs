//! OS events (global hotkeys, the user taking over, Esc twice, display changes) and the periodic
//! refresh of host.state and the capture indicator.

use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use aeris_platform::{DesktopEvent, KeyCombo};
use aeris_protocol::InterruptKind;
use serde_json::json;
use tokio::sync::{mpsc, watch};

use crate::api::{HotkeyAction, HotkeyFailure, HotkeyMap};
use crate::shared::Core;

const STATE_EVERY: Duration = Duration::from_millis(500);

/// Route OS events to a task: the sink runs inside input hooks and must return at once.
pub(crate) fn start(core: &Arc<Core>, mut shutdown: watch::Receiver<bool>) {
    let (tx, mut rx) = mpsc::unbounded_channel::<DesktopEvent>();
    core.desktop.set_event_sink(Arc::new(move |event| {
        let _ = tx.send(event);
    }));
    let worker = Arc::clone(core);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                event = rx.recv() => match event {
                    Some(event) => handle(&worker, event).await,
                    None => break,
                },
                _ = shutdown.changed() => break,
            }
        }
    });
}

async fn handle(core: &Arc<Core>, event: DesktopEvent) {
    match event {
        DesktopEvent::Hotkey(id) => match HotkeyAction::from_id(id) {
            Some(HotkeyAction::EmergencyStop) => {
                core.emergency_stop(InterruptKind::StopHotkey, "stop_hotkey")
                    .await;
            }
            Some(HotkeyAction::Pause) => core.toggle_pause().await,
            Some(action @ (HotkeyAction::PushToTalk | HotkeyAction::ToggleAssistant)) => {
                // Platform hotkeys report presses only.
                core.ui.notify(
                    "host.hotkey",
                    &json!({ "action": action.name(), "pressed": true }),
                );
            }
            None => tracing::debug!("unknown hotkey id {id}"),
        },
        DesktopEvent::UserInput { .. } => core.on_user_input().await,
        DesktopEvent::EscapeTwice => core.emergency_stop(InterruptKind::Escape, "escape").await,
        DesktopEvent::DisplaysChanged => core.send_state_now().await,
    }
}

/// Keep host.state and the capture indicator current while the host runs.
pub(crate) fn start_ticker(core: &Arc<Core>, mut shutdown: watch::Receiver<bool>) {
    let worker = Arc::clone(core);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(STATE_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    worker.publish();
                    worker.send_state_now().await;
                }
                _ = shutdown.changed() => break,
            }
        }
    });
}

/// Parse and register the global shortcuts; returns what could not be registered.
pub(crate) fn register_hotkeys(core: &Core, map: &HotkeyMap) -> Vec<HotkeyFailure> {
    let mut failures = Vec::new();
    let mut combos = Vec::new();
    for (action, combo) in map {
        match KeyCombo::from_str(combo) {
            Ok(parsed) if parsed.key.is_some() && !parsed.modifiers.is_empty() => {
                combos.push((action.id(), parsed));
            }
            Ok(_) => failures.push(HotkeyFailure {
                action: *action,
                combo: combo.clone(),
                message: "a shortcut needs at least one modifier and one key".into(),
            }),
            Err(e) => failures.push(HotkeyFailure {
                action: *action,
                combo: combo.clone(),
                message: e.to_string(),
            }),
        }
    }
    for (id, error) in core.desktop.register_hotkeys(&combos) {
        if let Some(action) = HotkeyAction::from_id(id) {
            failures.push(HotkeyFailure {
                action,
                combo: map.get(&action).cloned().unwrap_or_default(),
                message: error.message,
            });
        }
    }
    failures
}
