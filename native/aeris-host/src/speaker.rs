//! Speech the engine streams as `audio_out` frames, played on the user's speaker. One stream plays
//! at a time: a newer stream cuts the one before (the engine interrupts its own speech before it
//! starts new speech). `audio.stop`, the emergency stop, a lost engine link and shutdown cut
//! playback at once, and frames of a cut stream that are still on their way are ignored. Frames
//! and cuts travel through one queue, so a cut never overtakes the frames sent before it; a cut of
//! everything also applies at once to the frames already queued, even to one whose device is
//! still opening (see [`Speaker::cut`]).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use aeris_platform::SpeakerStream;
use aeris_platform::audio::{SPEAKER_RATES, samples_from_le};
use aeris_protocol::AudioOutHeader;
use aeris_protocol::media::{self, MediaKind};
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio::time::MissedTickBehavior;

use crate::shared::Core;

/// The longest single reply the host queues: a bound on memory whatever the peer sends.
const MAX_SPEECH_SECONDS: u64 = 600;
/// Engine media waiting for the worker (while it opens or closes a device, say). Frames past
/// this are dropped, so a flood cannot exhaust memory.
const MAX_QUEUED_BYTES: usize = 32 * 1024 * 1024;
/// How often an open stream is checked for having played out or gone quiet.
const POLL: Duration = Duration::from_millis(40);
/// After the device took the last sample, how long it may still be sounding (endpoint and
/// Bluetooth latency) before the stream is closed.
const TAIL_GRACE: Duration = Duration::from_millis(200);
/// A stream that played everything and sent nothing for this long frees the device (the engine
/// may have dropped it without a last frame); a later frame opens the device again.
const IDLE_CLOSE: Duration = Duration::from_secs(10);
/// Stopped or finished streams remembered so that their late frames are ignored.
const CUT_KEPT: usize = 16;
/// Longest accepted stream id (as in the protocol).
const MAX_ID_LEN: usize = 64;
/// `host.warning` code when speech cannot be played (no device, device lost).
pub(crate) const SPEAKER_UNAVAILABLE: &str = "speaker_unavailable";

enum Command {
    /// A binary media frame from the engine, with the cut epoch it arrived in.
    Frame(Vec<u8>, u64),
    /// Cut this stream, or whatever plays (`None`).
    Cut(Option<String>),
    /// A new engine link: stream ids start over, so the remembered ones are forgotten.
    Reset,
}

/// The playback queue and the user's choice of device. The worker that plays runs from
/// [`start`] until shutdown.
pub(crate) struct Speaker {
    tx: mpsc::UnboundedSender<Command>,
    rx: Mutex<Option<mpsc::UnboundedReceiver<Command>>>,
    device: Mutex<Option<String>>,
    /// Counts cuts of everything. A frame that arrived before the latest one is never played,
    /// even when the worker reaches it later or is still opening the device for it.
    epoch: AtomicU64,
    /// Bytes of frames waiting for the worker.
    queued: AtomicUsize,
    /// Frames are being dropped because the queue is full (logged once per episode).
    dropping: AtomicBool,
}

impl Default for Speaker {
    fn default() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            tx,
            rx: Mutex::new(Some(rx)),
            device: Mutex::new(None),
            epoch: AtomicU64::new(0),
            queued: AtomicUsize::new(0),
            dropping: AtomicBool::new(false),
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

impl Speaker {
    /// A media frame from the engine; anything but `audio_out` is ignored.
    pub(crate) fn frame(&self, bytes: Vec<u8>) {
        let size = bytes.len();
        if self.queued.load(Ordering::Acquire).saturating_add(size) > MAX_QUEUED_BYTES {
            if !self.dropping.swap(true, Ordering::AcqRel) {
                tracing::warn!("engine speech arrives faster than it can play; dropping frames");
            }
            return;
        }
        self.dropping.store(false, Ordering::Release);
        self.queued.fetch_add(size, Ordering::AcqRel);
        let epoch = self.epoch.load(Ordering::Acquire);
        if self.tx.send(Command::Frame(bytes, epoch)).is_err() {
            self.queued.fetch_sub(size, Ordering::AcqRel);
        }
    }

    /// Stop one stream (`audio.stop`) or whatever plays (`None`). Stopping everything also
    /// discards, at once, every frame already queued.
    pub(crate) fn cut(&self, stream_id: Option<String>) {
        if stream_id.is_none() {
            self.epoch.fetch_add(1, Ordering::AcqRel);
        }
        let _ = self.tx.send(Command::Cut(stream_id));
    }

    /// The engine link ended: once the frames it sent are handled, forget its stream ids (the
    /// next engine numbers its streams from the start again).
    pub(crate) fn reset(&self) {
        let _ = self.tx.send(Command::Reset);
    }

    /// Play on this device (`AudioDevice::id`) from the next stream on; `None` follows the system
    /// default.
    pub(crate) fn set_device(&self, device_id: Option<String>) {
        *locked(&self.device) = device_id;
    }

    fn device(&self) -> Option<String> {
        locked(&self.device).clone()
    }

    fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }
}

struct Playing {
    id: String,
    rate: u32,
    stream: Box<dyn SpeakerStream>,
    next_seq: u64,
    samples: u64,
    /// The last frame arrived: close once everything played.
    complete: bool,
    /// The stream went past MAX_SPEECH_SECONDS: the rest is dropped.
    capped: bool,
    /// When the latest frame of this stream arrived.
    heard: Instant,
    /// Since when the device has taken every sample queued so far.
    drained_since: Option<Instant>,
}

/// What a poll does with an open stream whose samples the device has all taken.
#[derive(Debug, PartialEq, Eq)]
enum AfterDrain {
    Wait,
    /// The whole stream played and its tail had time to sound: close it and remember it.
    Finished,
    /// Nothing arrived for a long time: free the device; a later frame opens it again.
    Idle,
}

fn after_drain(complete: bool, drained_for: Duration, quiet_for: Duration) -> AfterDrain {
    if drained_for < TAIL_GRACE {
        AfterDrain::Wait
    } else if complete {
        AfterDrain::Finished
    } else if quiet_for >= IDLE_CLOSE {
        AfterDrain::Idle
    } else {
        AfterDrain::Wait
    }
}

/// Why a frame is not played, if it is malformed.
fn invalid(header: &AudioOutHeader) -> Option<&'static str> {
    if header.stream_id.is_empty() || header.stream_id.len() > MAX_ID_LEN {
        Some("bad stream id")
    } else if header.channels != 1 {
        Some("only mono audio is played")
    } else if header.encoding != "pcm_s16le" {
        Some("only pcm_s16le audio is played")
    } else if !SPEAKER_RATES.contains(&header.sample_rate) {
        Some("unsupported sample rate")
    } else {
        None
    }
}

fn warn(core: &Core, message: String) {
    core.ui.notify(
        "host.warning",
        &json!({ "code": SPEAKER_UNAVAILABLE, "message": message }),
    );
}

/// Open the chosen speaker for a new stream; on failure the user is told why.
async fn open(core: &Arc<Core>, header: &AudioOutHeader) -> Option<Playing> {
    let desktop = Arc::clone(&core.desktop);
    let device = core.speaker.device();
    let rate = header.sample_rate;
    let opened =
        tokio::task::spawn_blocking(move || desktop.open_speaker(device.as_deref(), rate)).await;
    let message = match opened {
        Ok(Ok(stream)) => {
            return Some(Playing {
                id: header.stream_id.clone(),
                rate,
                stream,
                next_seq: header.seq,
                samples: 0,
                complete: false,
                capped: false,
                heard: Instant::now(),
                drained_since: None,
            });
        }
        Ok(Err(e)) => e.message,
        Err(e) => format!("host worker failed: {e}"),
    };
    tracing::warn!("speech stream {} cannot play: {message}", header.stream_id);
    warn(core, format!("Aeris could not play speech: {message}"));
    None
}

/// Owns the stream that plays. Not shared: it runs inside one task (a speaker stream is `Send`
/// but not `Sync`).
struct Worker {
    core: Arc<Core>,
    playing: Option<Playing>,
    cut: VecDeque<String>,
}

impl Worker {
    fn remember_cut(&mut self, id: String) {
        if self.cut.contains(&id) {
            return;
        }
        if self.cut.len() == CUT_KEPT {
            self.cut.pop_front();
        }
        self.cut.push_back(id);
    }

    /// The frame arrived before the latest cut of everything, so its stream was cut too.
    fn stale(&self, epoch: u64) -> bool {
        epoch != self.core.speaker.epoch()
    }

    /// Stop the current stream now (queued audio is discarded).
    async fn close(&mut self) {
        if let Some(playing) = self.playing.take() {
            let stream = playing.stream;
            // Dropping a stream waits for its playback thread: keep that off the runtime.
            let _ = tokio::task::spawn_blocking(move || drop(stream)).await;
        }
    }

    /// The device failed while playing: drop this stream and tell the user.
    async fn lost(&mut self, reason: String) {
        if let Some(id) = self.playing.as_ref().map(|p| p.id.clone()) {
            tracing::warn!("the speaker stopped during speech stream {id}");
            self.remember_cut(id);
        }
        self.close().await;
        warn(&self.core, reason);
    }

    async fn on_frame(&mut self, bytes: &[u8], epoch: u64) {
        if media::peek_kind(bytes) != Some(MediaKind::AudioOut) {
            tracing::debug!("ignoring {} bytes of engine media", bytes.len());
            return;
        }
        let frame = match media::decode::<AudioOutHeader>(bytes) {
            Ok(frame) => frame,
            Err(e) => {
                tracing::debug!("ignoring a malformed audio_out frame: {e:?}");
                return;
            }
        };
        let header = frame.header;
        if let Some(why) = invalid(&header) {
            tracing::debug!("ignoring an audio_out frame: {why}");
            return;
        }
        if self.cut.contains(&header.stream_id) {
            return; // late audio of a stream that was stopped or already played
        }
        if self.stale(epoch) {
            self.remember_cut(header.stream_id); // its later frames are ignored as well
            return;
        }
        if self.playing.as_ref().map(|p| p.id.as_str()) != Some(header.stream_id.as_str()) {
            if header.last && frame.payload.is_empty() {
                return; // an empty stream: nothing to open the device for
            }
            // Newer speech wins: the stream before is cut, and so are its late frames.
            if let Some(previous) = self.playing.as_ref().map(|p| p.id.clone()) {
                self.remember_cut(previous);
            }
            self.close().await;
            let Some(playing) = open(&self.core, &header).await else {
                self.remember_cut(header.stream_id);
                return;
            };
            self.playing = Some(playing);
            if self.stale(epoch) {
                // Everything was stopped while the device opened: not one sample plays.
                self.remember_cut(header.stream_id);
                self.close().await;
                return;
            }
        }
        let failure = {
            let Some(playing) = self.playing.as_mut() else {
                return;
            };
            playing.heard = Instant::now();
            if header.last {
                playing.complete = true;
            }
            if playing.capped {
                return; // past the length limit: the rest of this stream is dropped
            }
            if header.sample_rate != playing.rate {
                tracing::debug!(
                    "ignoring audio_out frame {} of {}: the sample rate changed",
                    header.seq,
                    playing.id
                );
                return;
            }
            if header.seq != playing.next_seq {
                tracing::debug!(
                    "speech stream {} jumped from frame {} to {}",
                    playing.id,
                    playing.next_seq,
                    header.seq
                );
            }
            playing.next_seq = header.seq.saturating_add(1);
            if frame.payload.len() % 2 == 1 {
                tracing::debug!(
                    "audio_out frame {} of {} has an odd byte count; its last byte is dropped",
                    header.seq,
                    playing.id
                );
            }
            let samples = samples_from_le(frame.payload);
            let total = playing.samples + samples.len() as u64;
            if total > u64::from(playing.rate) * MAX_SPEECH_SECONDS {
                tracing::warn!(
                    "speech stream {} is longer than {MAX_SPEECH_SECONDS} s; the rest is not played",
                    playing.id
                );
                playing.capped = true;
                None
            } else if let Err(e) = playing.stream.play(&samples) {
                Some(e.message)
            } else {
                playing.samples = total;
                if !samples.is_empty() {
                    playing.drained_since = None;
                }
                None
            }
        };
        if let Some(reason) = failure {
            self.lost(reason).await;
        }
    }

    async fn on_cut(&mut self, stream_id: Option<String>) {
        let current = self.playing.as_ref().map(|p| p.id.clone());
        match stream_id {
            Some(id) => {
                let playing_it = current.as_deref() == Some(id.as_str());
                self.remember_cut(id);
                if playing_it {
                    self.close().await;
                }
            }
            None => {
                if let Some(id) = current {
                    self.remember_cut(id);
                }
                self.close().await;
            }
        }
    }

    /// Close a stream that played out or went quiet, or whose device failed.
    async fn poll(&mut self) {
        let Some(playing) = self.playing.as_mut() else {
            return;
        };
        let next = match playing.stream.drained() {
            Err(e) => Err(e.message),
            Ok(false) => {
                playing.drained_since = None;
                Ok(AfterDrain::Wait)
            }
            Ok(true) => {
                let since = *playing.drained_since.get_or_insert_with(Instant::now);
                Ok(after_drain(
                    playing.complete,
                    since.elapsed(),
                    playing.heard.elapsed(),
                ))
            }
        };
        match next {
            Err(reason) => self.lost(reason).await,
            Ok(AfterDrain::Wait) => {}
            Ok(AfterDrain::Finished) => {
                if let Some(id) = self.playing.as_ref().map(|p| p.id.clone()) {
                    // A retransmitted frame of a finished reply must not play it again.
                    self.remember_cut(id);
                }
                self.close().await;
            }
            Ok(AfterDrain::Idle) => {
                tracing::debug!("a speech stream went quiet without ending; the speaker is freed");
                self.close().await;
            }
        }
    }
}

/// Play engine speech until shutdown.
pub(crate) fn start(core: &Arc<Core>, mut shutdown: watch::Receiver<bool>) {
    let Some(mut rx) = locked(&core.speaker.rx).take() else {
        return; // already running
    };
    let mut worker = Worker {
        core: Arc::clone(core),
        playing: None,
        cut: VecDeque::new(),
    };
    tokio::spawn(async move {
        // One interval for the whole loop: a burst of frames cannot keep postponing the poll.
        let mut poll = tokio::time::interval(POLL);
        poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let open = worker.playing.is_some();
            tokio::select! {
                command = rx.recv() => match command {
                    Some(Command::Frame(bytes, epoch)) => {
                        worker.core.speaker.queued.fetch_sub(bytes.len(), Ordering::AcqRel);
                        worker.on_frame(&bytes, epoch).await;
                    }
                    Some(Command::Cut(stream_id)) => worker.on_cut(stream_id).await,
                    Some(Command::Reset) => worker.cut.clear(),
                    None => break,
                },
                _ = poll.tick(), if open => worker.poll().await,
                _ = shutdown.changed() => break,
            }
        }
        worker.close().await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(id: &str, rate: u32, channels: u32, encoding: &str) -> AudioOutHeader {
        AudioOutHeader {
            stream_id: id.into(),
            seq: 0,
            sample_rate: rate,
            channels,
            encoding: encoding.into(),
            last: false,
        }
    }

    #[test]
    fn only_mono_pcm_at_protocol_rates_is_played() {
        assert_eq!(invalid(&header("tts_1", 24_000, 1, "pcm_s16le")), None);
        assert_eq!(invalid(&header("tts_1", 22_050, 1, "pcm_s16le")), None);
        assert!(invalid(&header("tts_1", 8_000, 1, "pcm_s16le")).is_some());
        assert!(invalid(&header("tts_1", 24_000, 2, "pcm_s16le")).is_some());
        assert!(invalid(&header("tts_1", 24_000, 1, "opus")).is_some());
        assert!(invalid(&header("", 24_000, 1, "pcm_s16le")).is_some());
        assert!(invalid(&header(&"x".repeat(65), 24_000, 1, "pcm_s16le")).is_some());
    }

    #[test]
    fn a_stream_closes_only_after_its_tail_sounded_or_after_a_long_silence() {
        let none = Duration::ZERO;
        let tail = TAIL_GRACE;
        let idle = IDLE_CLOSE;
        // The last sample was just taken: the endpoint may still be playing it.
        assert_eq!(after_drain(true, none, none), AfterDrain::Wait);
        assert_eq!(after_drain(true, tail, none), AfterDrain::Finished);
        // Without its last frame a stream stays open through ordinary pauses in the speech...
        assert_eq!(
            after_drain(false, tail, Duration::from_secs(3)),
            AfterDrain::Wait
        );
        // ...and frees the device once nothing arrived for a long time.
        assert_eq!(after_drain(false, tail, idle), AfterDrain::Idle);
        assert_eq!(after_drain(false, none, idle), AfterDrain::Wait);
    }
}
