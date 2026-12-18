//! Microphone streams for the engine. `voice.start` from the desktop UI opens the microphone only
//! with the user's consent and only after the engine accepted the stream; the audio reaches the
//! engine as `audio_in` frames. The microphone closes on `voice.stop`, the emergency stop, a
//! withdrawn consent, a lost engine link, shutdown, or when the device itself goes away. The host
//! status says `mic_active` from before the device opens until after it closed, so the UI's
//! indicator always covers the recording.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use aeris_platform::audio::{Framer, MIC_RATES, MicEvent, MicSink, MicStream, level_db, pcm_s16le};
use aeris_protocol::AudioInHeader;
use aeris_protocol::media::{self, MediaKind};
use aeris_protocol::rpc::{FORBIDDEN, UNAVAILABLE};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::api::HostError;
use crate::link::Peer;
use crate::shared::{Core, now_ms};

/// Audio goes to the engine in frames of this length (one frame of its voice detector).
const FRAME_MS: u32 = 20;
/// Frames that may wait for the engine link (5 s); newer audio is dropped beyond that.
const QUEUE_FRAMES: usize = 250;
/// Rate used when the UI does not ask for one.
const DEFAULT_RATE: u32 = 16_000;
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// Ending a stream waits for the last transcription, which a cloud service may take long to do.
const STOP_TIMEOUT: Duration = Duration::from_secs(45);
pub(crate) const MICROPHONE_LOST: &str = "microphone_lost";

/// One frame on its way to the engine.
struct Frame {
    samples: Vec<i16>,
    captured_ms: f64,
}

struct Session {
    stream_id: String,
    stream: Box<dyn MicStream>,
    pump: JoinHandle<()>,
    /// Set when the host itself closes the stream, so the pump knows the end was asked for.
    closing: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
}

/// The microphone side of the host: at most one stream at a time.
#[derive(Default)]
pub(crate) struct Voice {
    session: Mutex<Option<Session>>,
    /// Bumped by every abort, so a start that was already under way gives up.
    generation: AtomicU64,
    /// One start or stop from the UI at a time (an abort never waits for it).
    serial: tokio::sync::Mutex<()>,
    /// The microphone the user chose (None: the system default).
    device: Mutex<Option<String>>,
}

impl Voice {
    fn slot(&self) -> MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn take(&self) -> Option<Session> {
        self.slot().take()
    }

    fn take_if(&self, stream_id: &str) -> Option<Session> {
        let mut slot = self.slot();
        if slot.as_ref().is_some_and(|s| s.stream_id == stream_id) {
            slot.take()
        } else {
            None
        }
    }

    pub(crate) fn device(&self) -> Option<String> {
        self.device
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub(crate) fn set_device(&self, device_id: Option<String>) {
        *self.device.lock().unwrap_or_else(|p| p.into_inner()) = device_id;
    }
}

/// `HostError::Rpc::reason` when the microphone could not be opened.
const REASON_MIC_UNAVAILABLE: &str = "microphone_unavailable";
/// `HostError::Rpc::reason` when Aeris was stopped before the microphone opened.
const REASON_STOPPED: &str = "stopped";

fn forbidden() -> HostError {
    HostError::Rpc {
        code: FORBIDDEN,
        message: "the user has not allowed Aeris to use the microphone".into(),
        reason: None,
    }
}

fn mic_allowed(core: &Core) -> bool {
    core.with(|s| s.consent.microphone)
}

/// Why a start gave up after an abort or a withdrawn consent.
fn interrupted(core: &Core) -> HostError {
    if mic_allowed(core) {
        HostError::Rpc {
            code: UNAVAILABLE,
            message: "Aeris was stopped before the microphone opened".into(),
            reason: Some(REASON_STOPPED.into()),
        }
    } else {
        forbidden()
    }
}

async fn set_indicator(core: &Arc<Core>, active: bool) {
    core.with(|s| s.mic_active = active);
    core.publish();
    core.send_state_now().await;
}

/// Runs on the adapter's capture thread: cut the audio into frames and queue them, never block.
fn sink(
    rate: u32,
    tx: mpsc::Sender<Frame>,
    ended: Arc<Mutex<Option<String>>>,
    dropped: Arc<AtomicU64>,
) -> MicSink {
    let mut framer = Framer::new(rate, FRAME_MS);
    Box::new(move |event| match event {
        MicEvent::Audio(samples) => framer.push(samples, |frame| {
            let frame = Frame {
                samples: frame.to_vec(),
                captured_ms: now_ms(),
            };
            if tx.try_send(frame).is_err() {
                dropped.fetch_add(1, Ordering::Relaxed);
            }
        }),
        MicEvent::Ended(reason) => {
            *ended.lock().unwrap_or_else(|p| p.into_inner()) = Some(reason.to_string());
        }
    })
}

struct Pump {
    core: Arc<Core>,
    peer: Arc<Peer>,
    stream_id: String,
    rate: u32,
    closing: Arc<AtomicBool>,
    ended: Arc<Mutex<Option<String>>>,
}

impl Pump {
    /// Send every frame in order. When the frames stop without the host asking, the device went
    /// away: end the stream. A failed link is not handled here; its disconnect closes the stream.
    async fn run(self, mut rx: mpsc::Receiver<Frame>) {
        let mut seq = 0u64;
        let mut link_failed = false;
        while let Some(frame) = rx.recv().await {
            let header = AudioInHeader {
                stream_id: self.stream_id.clone(),
                seq,
                ts_ms: frame.captured_ms,
                sample_rate: self.rate,
                channels: 1,
                encoding: "pcm_s16le".into(),
                level_db: Some(level_db(&frame.samples)),
            };
            let bytes = match media::encode(MediaKind::AudioIn, &header, &pcm_s16le(&frame.samples))
            {
                Ok(bytes) => bytes,
                Err(e) => {
                    tracing::warn!("could not encode microphone audio: {e}");
                    break;
                }
            };
            if self.peer.send_binary(bytes).await.is_err() {
                link_failed = true;
                break;
            }
            seq += 1;
        }
        if !link_failed && !self.closing.load(Ordering::Acquire) {
            let reason = self
                .ended
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
                .unwrap_or_else(|| "the microphone stopped".into());
            tokio::spawn(lost(self.core, self.stream_id, reason));
        }
    }
}

/// Open the device and start sending its audio for an engine stream.
async fn open(
    core: &Arc<Core>,
    peer: &Arc<Peer>,
    stream_id: &str,
    rate: u32,
) -> Result<Session, HostError> {
    let (tx, rx) = mpsc::channel(QUEUE_FRAMES);
    let ended = Arc::new(Mutex::new(None));
    let dropped = Arc::new(AtomicU64::new(0));
    let closing = Arc::new(AtomicBool::new(false));
    let sink = sink(rate, tx, Arc::clone(&ended), Arc::clone(&dropped));
    let desktop = Arc::clone(&core.desktop);
    let device = core.voice.device();
    let stream =
        tokio::task::spawn_blocking(move || desktop.open_microphone(device.as_deref(), rate, sink))
            .await
            .map_err(|e| HostError::Internal(format!("host worker failed: {e}")))?
            .map_err(|e| HostError::Rpc {
                code: UNAVAILABLE,
                message: format!("the microphone could not be opened: {}", e.message),
                reason: Some(REASON_MIC_UNAVAILABLE.into()),
            })?;
    let pump = Pump {
        core: Arc::clone(core),
        peer: Arc::clone(peer),
        stream_id: stream_id.to_string(),
        rate,
        closing: Arc::clone(&closing),
        ended,
    };
    Ok(Session {
        stream_id: stream_id.to_string(),
        stream,
        pump: tokio::spawn(pump.run(rx)),
        closing,
        dropped,
    })
}

/// Close the device (its capture thread ends), then let the frames already captured reach the
/// engine, or drop them when `discard`. The indicator goes off only after the device closed.
async fn close(core: &Arc<Core>, session: Session, discard: bool) {
    let Session {
        stream_id,
        stream,
        pump,
        closing,
        dropped,
    } = session;
    closing.store(true, Ordering::Release);
    if discard {
        pump.abort();
    }
    // Dropping the stream joins the capture thread: a blocking wait of a few milliseconds.
    if tokio::task::spawn_blocking(move || drop(stream))
        .await
        .is_err()
    {
        tracing::warn!("the microphone did not close cleanly");
    }
    let _ = pump.await;
    let lost = dropped.load(Ordering::Relaxed);
    if lost > 0 {
        tracing::warn!("voice stream {stream_id} dropped {lost} audio frames");
    }
    set_indicator(core, false).await;
}

/// Tell the engine a stream is over. `cancel` discards what was heard.
async fn end_in_engine(core: &Core, stream_id: &str, cancel: bool) {
    let Some(peer) = core.peer() else {
        return;
    };
    let params = json!({ "stream_id": stream_id, "cancel": cancel });
    if let Err(e) = peer.request("voice.stop", &params, STOP_TIMEOUT).await {
        tracing::debug!("the engine did not end voice stream {stream_id}: {e}");
    }
}

/// The device went away by itself: end the stream, keep what was said, and tell the user.
async fn lost(core: Arc<Core>, stream_id: String, reason: String) {
    let Some(session) = core.voice.take_if(&stream_id) else {
        return; // already closed by the host
    };
    tracing::warn!("the microphone stopped during voice stream {stream_id}");
    close(&core, session, false).await;
    core.ui.notify(
        "host.warning",
        &json!({ "code": MICROPHONE_LOST, "message": reason }),
    );
    end_in_engine(&core, &stream_id, false).await;
}

fn sample_rate(params: &Value) -> Result<u32, HostError> {
    match params.get("sample_rate") {
        None | Some(Value::Null) => Ok(DEFAULT_RATE),
        Some(value) => value
            .as_u64()
            .and_then(|r| u32::try_from(r).ok())
            .filter(|r| MIC_RATES.contains(r))
            .ok_or_else(|| {
                HostError::InvalidParams("sample_rate must be 16000, 24000 or 48000".into())
            }),
    }
}

/// `voice.start` from the UI: the engine names the stream, then the microphone opens.
pub(crate) async fn start(core: &Arc<Core>, params: Value) -> Result<Value, HostError> {
    if !mic_allowed(core) {
        return Err(forbidden());
    }
    let rate = sample_rate(&params)?;
    let Value::Object(mut fields) = params else {
        return Err(HostError::InvalidParams(
            "voice.start needs an object".into(),
        ));
    };
    fields.insert("sample_rate".into(), json!(rate));
    let params = Value::Object(fields);

    let _serial = core.voice.serial.lock().await;
    let generation = core.voice.generation.load(Ordering::SeqCst);
    if let Some(previous) = core.voice.take() {
        // A new stream replaces the old one, which ends without being transcribed.
        let id = previous.stream_id.clone();
        close(core, previous, true).await;
        end_in_engine(core, &id, true).await;
    }
    let peer = core
        .peer()
        .ok_or_else(|| HostError::EngineUnavailable("the engine is not connected".into()))?;
    let result = peer.request("voice.start", &params, START_TIMEOUT).await?;
    let stream_id = result
        .get("stream_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 64)
        .map(str::to_string)
        .ok_or_else(|| HostError::Internal("the engine did not name the voice stream".into()))?;
    let stopped = || core.voice.generation.load(Ordering::SeqCst) != generation;
    if !mic_allowed(core) || stopped() {
        end_in_engine(core, &stream_id, true).await;
        return Err(interrupted(core));
    }
    // The indicator goes on before the device opens.
    set_indicator(core, true).await;
    let session = match open(core, &peer, &stream_id, rate).await {
        Ok(session) => session,
        Err(e) => {
            set_indicator(core, false).await;
            end_in_engine(core, &stream_id, true).await;
            return Err(e);
        }
    };
    let refused = {
        let mut slot = core.voice.slot();
        if stopped() || !mic_allowed(core) {
            Some(session)
        } else {
            *slot = Some(session);
            None
        }
    };
    if let Some(session) = refused {
        // Stopped (or consent withdrawn) while the device was opening.
        close(core, session, true).await;
        end_in_engine(core, &stream_id, true).await;
        return Err(interrupted(core));
    }
    tracing::info!("voice stream {stream_id} recording at {rate} Hz");
    Ok(result)
}

/// `voice.stop` from the UI: the microphone closes, every captured frame reaches the engine, and
/// only then does the engine hear that the stream ended.
pub(crate) async fn stop(core: &Arc<Core>, params: Value) -> Result<Value, HostError> {
    let stream_id = params
        .get("stream_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| HostError::InvalidParams("voice.stop needs a stream_id".into()))?;
    let cancel = params
        .get("cancel")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let _serial = core.voice.serial.lock().await;
    if let Some(session) = core.voice.take_if(&stream_id) {
        close(core, session, cancel).await;
    }
    let peer = core
        .peer()
        .ok_or_else(|| HostError::EngineUnavailable("the engine is not connected".into()))?;
    peer.request("voice.stop", &params, STOP_TIMEOUT).await
}

/// Close the microphone now and drop what was not sent yet: emergency stop, withdrawn consent,
/// lost engine link, shutdown. Never waits for a start that is under way; that start gives up.
pub(crate) async fn abort(core: &Arc<Core>) {
    core.voice.generation.fetch_add(1, Ordering::SeqCst);
    let Some(session) = core.voice.take() else {
        return;
    };
    let stream_id = session.stream_id.clone();
    close(core, session, true).await;
    let core = Arc::clone(core);
    tokio::spawn(async move { end_in_engine(&core, &stream_id, true).await });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_rates_follow_the_protocol() {
        assert_eq!(
            sample_rate(&json!({"mode": "push_to_talk"})).ok(),
            Some(16_000)
        );
        assert_eq!(
            sample_rate(&json!({"sample_rate": 48000})).ok(),
            Some(48_000)
        );
        assert!(sample_rate(&json!({"sample_rate": 44100})).is_err());
        assert!(sample_rate(&json!({"sample_rate": "16000"})).is_err());
    }

    #[test]
    fn the_sink_frames_audio_and_records_why_the_device_ended() {
        let (tx, mut rx) = mpsc::channel(4);
        let ended = Arc::new(Mutex::new(None));
        let dropped = Arc::new(AtomicU64::new(0));
        let mut sink = sink(16_000, tx, Arc::clone(&ended), Arc::clone(&dropped));
        sink(MicEvent::Audio(&[1; 500]));
        sink(MicEvent::Audio(&[2; 1500]));
        let mut lengths = Vec::new();
        while let Ok(frame) = rx.try_recv() {
            lengths.push(frame.samples.len());
        }
        assert_eq!(
            lengths,
            vec![320; 4],
            "2000 samples: 4 full frames queued, the rest waits"
        );
        assert_eq!(
            dropped.load(Ordering::Relaxed),
            2,
            "a full queue drops, never blocks"
        );
        sink(MicEvent::Ended("unplugged"));
        assert_eq!(
            ended.lock().ok().and_then(|e| e.clone()).as_deref(),
            Some("unplugged")
        );
    }
}
