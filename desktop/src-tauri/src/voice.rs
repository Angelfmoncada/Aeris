//! The push-to-talk shortcut as a toggle: one press sends `voice.start`, the next `voice.stop`.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::error::BridgeError;
use crate::locks::lock;
use crate::ptt::PttCommand;
use crate::state::Shell;
use crate::warnings::Warning;

/// The push-to-talk shortcut was pressed.
pub fn toggle(shell: &Arc<Shell>) {
    let command = lock(&shell.ptt).toggle();
    run(shell, command);
}

fn run(shell: &Arc<Shell>, command: PttCommand) {
    match command {
        PttCommand::Start => {
            let shell = Arc::clone(shell);
            tauri::async_runtime::spawn(async move { start(&shell).await });
        }
        PttCommand::Stop(stream_id) => {
            let shell = Arc::clone(shell);
            tauri::async_runtime::spawn(async move { stop(&shell, &stream_id).await });
        }
        PttCommand::Nothing => {}
    }
}

async fn start(shell: &Arc<Shell>) {
    let started = shell
        .call("voice.start", json!({ "mode": "push_to_talk" }))
        .await
        .and_then(|result| stream_id_of(&result));
    match started {
        Ok(stream_id) => {
            let next = lock(&shell.ptt).started(stream_id);
            run(shell, next);
        }
        Err(error) => {
            lock(&shell.ptt).start_failed();
            shell.warn(Warning::new("voice_start_failed", error.message), false);
        }
    }
}

async fn stop(shell: &Shell, stream_id: &str) {
    if let Err(error) = shell
        .call("voice.stop", json!({ "stream_id": stream_id }))
        .await
    {
        shell.warn(Warning::new("voice_stop_failed", error.message), false);
    }
}

fn stream_id_of(result: &Value) -> Result<String, BridgeError> {
    result
        .get("stream_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(String::from)
        .ok_or_else(|| BridgeError::internal("the engine did not return a voice stream id"))
}

/// Keeps the toggle true when the UI itself starts or stops voice through `engine_call`.
pub fn track_ui_call(shell: &Arc<Shell>, method: &str, params: &Value, result: &Value) {
    match method {
        "voice.start" => {
            if let Ok(stream_id) = stream_id_of(result) {
                let next = lock(&shell.ptt).started(stream_id);
                run(shell, next);
            }
        }
        "voice.stop" => {
            if let Some(stream_id) = params.get("stream_id").and_then(Value::as_str) {
                lock(&shell.ptt).stopped(stream_id);
            }
        }
        _ => {}
    }
}
