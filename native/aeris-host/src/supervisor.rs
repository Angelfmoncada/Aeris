//! Engine lifecycle: start the sidecar (or attach), connect, serve the link, and recover with
//! backoff when the engine stops. Everything the engine asked for ends when the link ends.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use aeris_protocol::methods::capability;
use tokio::sync::{Notify, watch};

use crate::api::{EngineState, HostError};
use crate::config::HostConfig;
use crate::dispatch;
use crate::link::{self, Inbound, Peer, WsReader};
use crate::shared::{Core, Privacy};
use crate::sidecar::{self, Sidecar};

/// Consecutive failed starts before the host gives up and waits for a restart request.
const MAX_FAILURES: u32 = 6;
const RECONNECTS_PER_PROCESS: u32 = 3;

pub(crate) const CAPABILITIES: &[&str] = &[
    capability::CAPTURE,
    capability::CAPTURE_WINDOW,
    capability::ELEMENTS,
    capability::INPUT,
    capability::INPUT_BACKGROUND,
    capability::SPEECH_NATIVE,
    capability::OVERLAY,
    capability::CONFIRM,
];

pub(crate) struct Control {
    pub shutdown: watch::Receiver<bool>,
    pub restart: Arc<Notify>,
}

enum Ended {
    Shutdown,
    Disconnected(String),
}

async fn serve(
    core: &Arc<Core>,
    peer: Arc<Peer>,
    mut reader: WsReader,
    shutdown: &mut watch::Receiver<bool>,
) -> Ended {
    core.privacy.send_replace(Privacy::Pending);
    core.set_peer(Some(Arc::clone(&peer)));
    core.send_state_now().await;
    {
        // The engine's privacy settings decide which apps stay hidden from it.
        let core = Arc::clone(core);
        let peer = Arc::clone(&peer);
        tokio::spawn(async move {
            match peer
                .request(
                    "settings.get",
                    &serde_json::json!({}),
                    Duration::from_secs(10),
                )
                .await
            {
                Ok(settings) => {
                    crate::handle::apply_settings(&core, &settings);
                    core.privacy.send_replace(Privacy::Ready);
                }
                Err(e) => {
                    tracing::warn!("could not read the engine's privacy settings: {e}");
                    core.privacy.send_replace(Privacy::Failed);
                }
            }
        });
    }
    let ended = loop {
        let inbound = tokio::select! {
            inbound = link::next_inbound(&mut reader, &peer) => inbound,
            _ = shutdown.changed() => break Ended::Shutdown,
        };
        match inbound {
            Some(Inbound::Request { id, method, params }) => {
                let core = Arc::clone(core);
                let peer = Arc::clone(&peer);
                tokio::spawn(async move {
                    let result = dispatch::request(&core, &peer, &method, params).await;
                    if let Err(e) = &result {
                        tracing::debug!("{method} failed: {}", e.message);
                    }
                    peer.respond(&id, &result).await;
                });
            }
            Some(Inbound::Notification { method, params }) => {
                dispatch::notification(core, &method, params).await;
            }
            Some(Inbound::Binary(bytes)) => core.speaker.frame(bytes),
            None => break Ended::Disconnected("the engine connection closed".into()),
        }
    };
    peer.close();
    core.set_peer(None);
    core.privacy.send_replace(Privacy::Pending);
    core.on_disconnected().await;
    ended
}

async fn connect(
    core: &Arc<Core>,
    port: u16,
    token: &str,
) -> Result<(Arc<Peer>, WsReader), HostError> {
    let desktop = Arc::clone(&core.desktop);
    let (displays, microphone, speaker) = tokio::task::spawn_blocking(move || {
        (
            desktop.displays().unwrap_or_default(),
            desktop.microphones().is_ok(),
            desktop.speakers().is_ok(),
        )
    })
    .await
    .unwrap_or_default();
    let mut capabilities = CAPABILITIES.to_vec();
    if microphone {
        // The adapter can record: voice.start opens the microphone and sends audio_in frames.
        capabilities.push(capability::AUDIO_IN);
    }
    if speaker {
        // The adapter can play: the engine may stream its speech as audio_out frames.
        capabilities.push(capability::AUDIO_OUT);
    }
    let (ws, hello) = link::connect(port, token, &capabilities, displays).await?;
    let (peer, reader) = Peer::start(ws);
    core.set_engine(EngineState::Connected, None, Some(hello.engine_version));
    tracing::info!(session = %hello.session_id, "linked with the engine");
    Ok((peer, reader))
}

/// Wait for `work` unless shutdown comes first (None). Dropping `work` then also kills an engine
/// process that is still starting: its child is `kill_on_drop`.
async fn unless_shutdown<T>(
    shutdown: &mut watch::Receiver<bool>,
    work: impl Future<Output = T>,
) -> Option<T> {
    if *shutdown.borrow() {
        return None;
    }
    tokio::select! {
        out = work => Some(out),
        // A dropped sender means the handle is gone: that is a shutdown too.
        _ = shutdown.changed() => None,
    }
}

/// Sleep unless shutdown or a restart request comes first. Returns false on shutdown.
async fn wait(control: &mut Control, delay: Option<Duration>) -> bool {
    let restart = Arc::clone(&control.restart);
    match delay {
        Some(delay) => tokio::select! {
            _ = tokio::time::sleep(delay) => true,
            _ = restart.notified() => true,
            _ = control.shutdown.changed() => false,
        },
        None => tokio::select! {
            _ = restart.notified() => true,
            _ = control.shutdown.changed() => false,
        },
    }
}

pub(crate) async fn run(core: Arc<Core>, config: HostConfig, mut control: Control) {
    let mut failures = 0u32;
    loop {
        if *control.shutdown.borrow() {
            break;
        }
        let state = if failures == 0 {
            EngineState::Starting
        } else {
            EngineState::Reconnecting
        };
        core.set_engine(state, None, None);
        let outcome = match &config.attach {
            Some(attach) => attached(&core, attach.port, &attach.host_token, &mut control).await,
            None => spawned(&core, &config, &mut control).await,
        };
        match outcome {
            Ok(Ended::Shutdown) => break,
            Ok(Ended::Disconnected(why)) => {
                failures = 1;
                tracing::warn!("engine link lost: {why}");
                core.set_engine(EngineState::Reconnecting, Some(why), None);
            }
            Err(e) => {
                failures += 1;
                tracing::warn!("engine start failed ({failures}): {e}");
                let state = if failures >= MAX_FAILURES {
                    EngineState::Failed
                } else {
                    EngineState::Reconnecting
                };
                core.set_engine(state, Some(e.to_string()), None);
            }
        }
        let delay = (failures < MAX_FAILURES).then(|| sidecar::backoff(failures));
        if !wait(&mut control, delay).await {
            break;
        }
        if failures >= MAX_FAILURES {
            failures = 0;
        }
    }
    core.set_engine(EngineState::Stopped, None, None);
}

async fn attached(
    core: &Arc<Core>,
    port: u16,
    token: &str,
    control: &mut Control,
) -> Result<Ended, HostError> {
    let Some(connected) = unless_shutdown(&mut control.shutdown, connect(core, port, token)).await
    else {
        return Ok(Ended::Shutdown);
    };
    let (peer, reader) = connected?;
    Ok(serve(core, peer, reader, &mut control.shutdown).await)
}

async fn spawned(
    core: &Arc<Core>,
    config: &HostConfig,
    control: &mut Control,
) -> Result<Ended, HostError> {
    let token = sidecar::new_token()?;
    let starting = Sidecar::spawn(&config.engine, config.data_dir.as_deref(), &token);
    let Some(started) = unless_shutdown(&mut control.shutdown, starting).await else {
        return Ok(Ended::Shutdown);
    };
    let mut process = started?;
    core.with(|s| s.policy.add_own_pid(process.ready.pid));
    let port = process.ready.port;
    let mut result = Err(HostError::EngineUnavailable(
        "the engine is not reachable".into(),
    ));
    for attempt in 0..RECONNECTS_PER_PROCESS {
        if attempt > 0 {
            if process.exited().is_some() || !wait(control, Some(Duration::from_millis(400))).await
            {
                break;
            }
            core.set_engine(EngineState::Reconnecting, None, None);
        }
        let Some(connected) =
            unless_shutdown(&mut control.shutdown, connect(core, port, &token)).await
        else {
            process.stop().await;
            return Ok(Ended::Shutdown);
        };
        match connected {
            Ok((peer, reader)) => {
                let ended = serve(core, peer, reader, &mut control.shutdown).await;
                if matches!(ended, Ended::Shutdown) {
                    process.stop().await;
                    return Ok(Ended::Shutdown);
                }
                result = Ok(ended);
            }
            Err(e) => result = Err(e),
        }
    }
    if let Some(status) = process.exited() {
        tracing::warn!("the engine exited ({status})");
    }
    process.stop().await;
    result
}
