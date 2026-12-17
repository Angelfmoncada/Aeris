//! Questions only a person may answer: confirmations of risky steps and the Control-mode grant.
//! The host enforces the time limit, ends questions whose task stopped, and never treats
//! anything but an explicit human answer as approval.

use std::sync::Arc;
use std::time::Duration;

use aeris_protocol::{
    ConfirmBy, UiConfirmParams, UiConfirmResult, UiRequestControlParams, UiRequestControlResult,
};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::shared::{Core, Stop};

const CONTROL_TIMEOUT: Duration = Duration::from_secs(120);

/// Resolves when a stop for `task_id` (or for everything) arrives.
async fn stopped(mut rx: broadcast::Receiver<Stop>, core: Arc<Core>, task_id: String) {
    loop {
        match rx.recv().await {
            Ok(Stop::All) => return,
            Ok(Stop::Task(t)) if t == task_id => return,
            Ok(Stop::Task(_)) => {}
            Err(broadcast::error::RecvError::Lagged(_)) => {
                if core.check_task(&task_id).is_err() {
                    return;
                }
            }
            Err(broadcast::error::RecvError::Closed) => std::future::pending::<()>().await,
        }
    }
}

fn dismiss(core: &Core, kind: &str, confirm_id: Option<&str>, task_id: &str) {
    let mut params = json!({ "kind": kind, "task_id": task_id });
    if let (Some(id), Value::Object(map)) = (confirm_id, &mut params) {
        map.insert("confirm_id".into(), Value::String(id.to_string()));
    }
    core.ui.notify("ui.dismiss", &params);
}

pub(crate) async fn confirm(core: &Arc<Core>, params: UiConfirmParams) -> UiConfirmResult {
    let denied = |by| UiConfirmResult {
        approved: false,
        by,
    };
    if core.check_task(&params.task_id).is_err() {
        return denied(ConfirmBy::Stopped);
    }
    let rx = core.stops.subscribe();
    let limit = Duration::from_secs(u64::from(params.timeout_s.clamp(1, 600)));
    let confirm_id = params.confirm_id.clone();
    let task_id = params.task_id.clone();
    let question = core.ui.confirm(params);
    let result = tokio::select! {
        answer = question => answer,
        _ = tokio::time::sleep(limit) => {
            dismiss(core, "confirm", Some(&confirm_id), &task_id);
            denied(ConfirmBy::Timeout)
        }
        _ = stopped(rx, Arc::clone(core), task_id.clone()) => {
            dismiss(core, "confirm", Some(&confirm_id), &task_id);
            denied(ConfirmBy::Stopped)
        }
    };
    // Only an explicit human answer approves, and never for a task stopped meanwhile.
    if result.approved && (result.by != ConfirmBy::User || core.check_task(&task_id).is_err()) {
        return denied(ConfirmBy::Stopped);
    }
    result
}

pub(crate) async fn request_control(
    core: &Arc<Core>,
    params: UiRequestControlParams,
) -> UiRequestControlResult {
    let task_id = params.task_id.clone();
    if core.check_task(&task_id).is_err() {
        return UiRequestControlResult { granted: false };
    }
    if core.control_granted(&task_id) {
        return UiRequestControlResult { granted: true };
    }
    let rx = core.stops.subscribe();
    let question = core.ui.request_control(params);
    let answer = tokio::select! {
        answer = question => answer.granted,
        _ = tokio::time::sleep(CONTROL_TIMEOUT) => {
            dismiss(core, "control", None, &task_id);
            false
        }
        _ = stopped(rx, Arc::clone(core), task_id.clone()) => {
            dismiss(core, "control", None, &task_id);
            false
        }
    };
    if !answer || core.check_task(&task_id).is_err() {
        return UiRequestControlResult { granted: false };
    }
    // Fail closed: Control mode needs the takeover monitor.
    let worker = Arc::clone(core);
    let armed = tokio::task::spawn_blocking(move || worker.set_monitor(true))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    if let Err(e) = armed {
        tracing::warn!("Control mode refused: the input monitor could not start: {e}");
        core.ui.notify(
            "host.warning",
            &json!({
                "code": "input_monitor_failed",
                "message": format!("Control mode is unavailable: {e}"),
            }),
        );
        core.publish();
        return UiRequestControlResult { granted: false };
    }
    core.with(|s| s.interrupts.grant_control(&task_id));
    core.publish();
    core.send_state_now().await;
    UiRequestControlResult { granted: true }
}
