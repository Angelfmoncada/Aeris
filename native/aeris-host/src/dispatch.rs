//! Requests and notifications from the engine.

use std::sync::Arc;

use aeris_protocol::rpc::{
    INTERNAL_ERROR, INVALID_PARAMS, METHOD_NOT_FOUND, RpcError, UNAVAILABLE,
};
use aeris_protocol::{
    ActRequest, SpeechNativeParams, UiConfirmParams, UiRequestControlParams, methods,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::link::Peer;
use crate::shared::{Core, to_json};
use crate::{executor, perception, ui_flow};

/// Notifications the UI shows as they are.
const UI_NOTIFICATIONS: &[&str] = &[
    methods::AGENT_STATUS,
    methods::TASK_UPDATED,
    methods::TASK_STEP,
    methods::SAY,
    methods::TRANSCRIPT,
    methods::ENGINE_ERROR,
    methods::AUDIO_STOP,
    methods::UI_POINT,
    methods::UI_CLEAR,
];

fn parse<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::new(INVALID_PARAMS, e.to_string()))
}

pub(crate) async fn request(
    core: &Arc<Core>,
    peer: &Peer,
    method: &str,
    params: Value,
) -> Result<Value, RpcError> {
    if matches!(
        method,
        methods::OBSERVE_FRAME
            | methods::OBSERVE_ELEMENTS
            | methods::OBSERVE_SETTLE
            | methods::APPS_LIST
            | methods::ACT_EXECUTE
    ) {
        core.privacy_ready().await?;
    }
    match method {
        methods::OBSERVE_FRAME => perception::observe_frame(core, peer, params).await,
        methods::OBSERVE_ELEMENTS => perception::observe_elements(core, params).await,
        methods::OBSERVE_SETTLE => perception::settle(core, params).await,
        methods::APPS_LIST => perception::apps_list(core).await,
        methods::ACT_EXECUTE => {
            let req: ActRequest = parse(params)?;
            let _one_at_a_time = core.exec_lock.lock().await;
            let worker = Arc::clone(core);
            let result = tokio::task::spawn_blocking(move || executor::execute(&worker, &req))
                .await
                .map_err(|e| RpcError::new(INTERNAL_ERROR, format!("host worker failed: {e}")))?;
            core.publish();
            Ok(to_json(&result))
        }
        methods::UI_CONFIRM => {
            let params: UiConfirmParams = parse(params)?;
            Ok(to_json(&ui_flow::confirm(core, params).await))
        }
        methods::UI_REQUEST_CONTROL => {
            let params: UiRequestControlParams = parse(params)?;
            Ok(to_json(&ui_flow::request_control(core, params).await))
        }
        methods::SPEECH_NATIVE => {
            let p: SpeechNativeParams = parse(params)?;
            let desktop = Arc::clone(&core.desktop);
            tokio::task::spawn_blocking(move || {
                desktop.speak(&p.text, p.language.as_deref(), p.voice.as_deref(), p.rate)
            })
            .await
            .map_err(|e| RpcError::new(INTERNAL_ERROR, format!("host worker failed: {e}")))?
            .map_err(|e| RpcError::new(UNAVAILABLE, e.message))?;
            Ok(json!({ "ok": true }))
        }
        other => Err(RpcError::new(
            METHOD_NOT_FOUND,
            format!("the host does not handle {other}"),
        )),
    }
}

pub(crate) async fn notification(core: &Arc<Core>, method: &str, params: Value) {
    match method {
        methods::TASK_UPDATED => core.on_task_updated(&params).await,
        methods::AUDIO_STOP => {
            let stream_id = params
                .get("stream_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            // Queued behind the frames that came before it: nothing sent earlier plays after.
            core.speaker.cut(stream_id);
            let desktop = Arc::clone(&core.desktop);
            let _ = tokio::task::spawn_blocking(move || desktop.stop_speaking()).await;
        }
        _ => {}
    }
    if UI_NOTIFICATIONS.contains(&method) {
        core.ui.notify(method, &params);
    } else {
        tracing::debug!("ignoring engine notification {method}");
    }
}
