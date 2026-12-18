//! Audio as every adapter handles it: mono signed 16-bit PCM at a rate the protocol allows.
//! Microphone audio is handed to a sink on the adapter's capture thread; speech to play is queued
//! on a [`SpeakerStream`] whose playback thread drains a [`PlaybackQueue`]. Also the pure helpers
//! the host uses on that audio (fixed-length frames, level meter, wire encoding). The OS capture
//! and playback themselves live in each adapter.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};

use crate::desktop::{ErrorKind, PlatformError};

/// Microphone sample rates allowed by the protocol (`AudioInHeader.sample_rate`).
pub const MIC_RATES: [u32; 3] = [16_000, 24_000, 48_000];

/// Sample rates allowed for speech the engine streams to the host (`AudioOutHeader.sample_rate`).
pub const SPEAKER_RATES: [u32; 5] = [16_000, 22_050, 24_000, 44_100, 48_000];

/// Level reported for silence (and the floor of [`level_db`]).
pub const SILENCE_DB: f64 = -100.0;

/// A microphone or speaker the user can choose.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AudioDevice {
    /// Opaque id for `Desktop::open_microphone` or `Desktop::open_speaker`. It stays on this
    /// machine.
    pub id: String,
    /// Name to show the user.
    pub name: String,
    /// The operating system's default device of its kind.
    pub default: bool,
}

/// What an open microphone reports, on the adapter's capture thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicEvent<'a> {
    /// Mono 16-bit samples at the rate that was asked for. Any count, including zero.
    Audio(&'a [i16]),
    /// The device stopped by itself (unplugged, disabled, access withdrawn). Nothing follows.
    Ended(&'a str),
}

/// Receives microphone events. It runs on the adapter's capture thread, so it must return quickly
/// (e.g. by sending to a channel) and must never call back into the adapter.
pub type MicSink = Box<dyn FnMut(MicEvent<'_>) + Send + 'static>;

/// An open microphone. Dropping it closes the device and stops its capture thread: once the drop
/// returns, the sink is never called again.
pub trait MicStream: Send {
    /// Name of the device being recorded.
    fn device_name(&self) -> &str;
}

/// An open speaker playing one stream of mono 16-bit PCM at the rate it was opened with.
/// Dropping it stops at once: queued audio is discarded, the device closes and the playback
/// thread ends before the drop returns.
pub trait SpeakerStream: Send {
    /// Name of the device playing.
    fn device_name(&self) -> &str;
    /// Queue samples after those already queued. Never blocks. Fails once the device stopped by
    /// itself (unplugged, disabled), with the reason; nothing plays after that.
    fn play(&mut self, samples: &[i16]) -> Result<(), PlatformError>;
    /// Whether everything queued so far has been played. Fails like [`play`](Self::play).
    fn drained(&self) -> Result<bool, PlatformError>;
}

#[derive(Debug, Default)]
struct Pending {
    samples: VecDeque<i16>,
    /// Samples handed to the device that it has not played yet.
    in_device: usize,
    ended: Option<String>,
}

/// What a speaker's owner and its playback thread share: samples waiting for the device, what
/// the device still holds, and why the device ended, if it did.
#[derive(Debug, Default)]
pub struct PlaybackQueue {
    pending: Mutex<Pending>,
}

impl PlaybackQueue {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        // A poisoned lock only means a playback thread panicked mid-update: the data is still
        // plain samples, so keep using it.
        self.pending.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn ended(reason: &str) -> PlatformError {
        PlatformError::new(ErrorKind::NotFound, reason)
    }

    /// Owner side: queue samples to play.
    pub fn push(&self, samples: &[i16]) -> Result<(), PlatformError> {
        let mut pending = self.lock();
        if let Some(reason) = &pending.ended {
            return Err(Self::ended(reason));
        }
        pending.samples.extend(samples);
        Ok(())
    }

    /// Owner side: everything queued has been played.
    pub fn drained(&self) -> Result<bool, PlatformError> {
        let pending = self.lock();
        match &pending.ended {
            Some(reason) => Err(Self::ended(reason)),
            None => Ok(pending.samples.is_empty() && pending.in_device == 0),
        }
    }

    /// Playback side: the device still holds `in_device` unplayed samples and has room for
    /// `room` more. Moves up to `room` of the oldest queued samples into `out` (cleared first);
    /// from then on they count as held by the device. Both change under one lock, so the owner
    /// never sees the queue drained while samples are on their way to the device.
    pub fn take(&self, room: usize, in_device: usize, out: &mut Vec<i16>) {
        out.clear();
        let mut pending = self.lock();
        let count = room.min(pending.samples.len());
        out.extend(pending.samples.drain(..count));
        pending.in_device = in_device + count;
    }

    /// Playback side: the device stopped by itself; queued audio is dropped.
    pub fn end(&self, reason: impl Into<String>) {
        let mut pending = self.lock();
        pending.samples.clear();
        pending.in_device = 0;
        pending.ended = Some(reason.into());
    }
}

/// Cuts a stream of samples into frames of equal length. An unfinished frame waits for more.
#[derive(Debug, Clone)]
pub struct Framer {
    size: usize,
    pending: Vec<i16>,
}

impl Framer {
    /// Frames of `frame_ms` milliseconds at `sample_rate` (never shorter than one sample).
    pub fn new(sample_rate: u32, frame_ms: u32) -> Self {
        let samples = u64::from(sample_rate) * u64::from(frame_ms) / 1000;
        let size = usize::try_from(samples).unwrap_or(usize::MAX).max(1);
        Self {
            size,
            pending: Vec::with_capacity(size),
        }
    }

    /// Samples per frame.
    pub fn frame_len(&self) -> usize {
        self.size
    }

    /// Add samples; `emit` receives every frame they complete, in order.
    pub fn push(&mut self, samples: &[i16], mut emit: impl FnMut(&[i16])) {
        let mut rest = samples;
        if !self.pending.is_empty() {
            let take = (self.size - self.pending.len()).min(rest.len());
            self.pending.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.pending.len() < self.size {
                return;
            }
            emit(&self.pending);
            self.pending.clear();
        }
        let mut frames = rest.chunks_exact(self.size);
        for frame in &mut frames {
            emit(frame);
        }
        self.pending.extend_from_slice(frames.remainder());
    }

    /// The samples of the unfinished frame, if any (when the stream ends).
    pub fn take_rest(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.pending)
    }
}

/// RMS level in dBFS, between [`SILENCE_DB`] and 0: the measure the engine's voice detector uses.
pub fn level_db(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return SILENCE_DB;
    }
    let sum: f64 = samples
        .iter()
        .map(|&s| {
            let v = f64::from(s);
            v * v
        })
        .sum();
    let mean = sum / samples.len() as f64;
    if mean <= 0.0 {
        return SILENCE_DB;
    }
    (10.0 * (mean / (32_768.0 * 32_768.0)).log10()).clamp(SILENCE_DB, 0.0)
}

/// The samples as `pcm_s16le` bytes, the protocol's audio encoding.
pub fn pcm_s16le(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

/// `pcm_s16le` bytes as samples. A trailing odd byte (never sent by a well-formed peer) is
/// dropped.
pub fn samples_from_le(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames_of(framer: &mut Framer, input: &[i16]) -> Vec<Vec<i16>> {
        let mut out = Vec::new();
        framer.push(input, |f| out.push(f.to_vec()));
        out
    }

    #[test]
    fn frames_have_a_fixed_length_whatever_the_packet_sizes() {
        let mut framer = Framer::new(16_000, 20);
        assert_eq!(framer.frame_len(), 320);
        let input: Vec<i16> = (0..1000).map(|i| i as i16).collect();
        let mut frames = frames_of(&mut framer, &input[..100]);
        assert!(frames.is_empty(), "100 samples do not complete a frame");
        frames.extend(frames_of(&mut framer, &input[100..700]));
        frames.extend(frames_of(&mut framer, &input[700..]));
        assert_eq!(frames.len(), 3);
        assert!(frames.iter().all(|f| f.len() == 320));
        let joined: Vec<i16> = frames.concat();
        assert_eq!(joined, input[..960].to_vec(), "no sample lost or reordered");
        assert_eq!(framer.take_rest(), input[960..].to_vec());
        assert!(framer.take_rest().is_empty());
    }

    #[test]
    fn frame_lengths_follow_the_rate() {
        assert_eq!(Framer::new(48_000, 20).frame_len(), 960);
        assert_eq!(Framer::new(24_000, 10).frame_len(), 240);
        assert_eq!(Framer::new(16_000, 0).frame_len(), 1);
    }

    #[test]
    fn levels_match_the_engine_meter() {
        assert_eq!(level_db(&[]), SILENCE_DB);
        assert_eq!(level_db(&[0; 320]), SILENCE_DB);
        assert_eq!(level_db(&[i16::MIN; 4]), 0.0);
        // A full-scale square wave of +-16384 is 6.02 dB below full scale.
        let half: Vec<i16> = (0..320)
            .map(|i| if i % 2 == 0 { 16_384 } else { -16_384 })
            .collect();
        assert!((level_db(&half) + 6.0206).abs() < 0.001);
        assert!(level_db(&[1]) >= SILENCE_DB);
    }

    #[test]
    fn samples_encode_as_little_endian() {
        assert_eq!(
            pcm_s16le(&[1, -2, 0x1234]),
            vec![1, 0, 0xfe, 0xff, 0x34, 0x12]
        );
        assert!(pcm_s16le(&[]).is_empty());
    }

    #[test]
    fn samples_decode_from_little_endian() {
        assert_eq!(
            samples_from_le(&[1, 0, 0xfe, 0xff, 0x34, 0x12]),
            vec![1, -2, 0x1234]
        );
        assert_eq!(samples_from_le(&pcm_s16le(&[7, -7])), vec![7, -7]);
        assert_eq!(samples_from_le(&[1, 0, 9]), vec![1], "odd byte dropped");
        assert!(samples_from_le(&[]).is_empty());
    }

    #[test]
    fn the_playback_queue_hands_samples_over_in_order_and_knows_when_all_played() {
        let queue = PlaybackQueue::default();
        assert_eq!(queue.drained(), Ok(true), "nothing queued is drained");
        assert!(queue.push(&[1, 2, 3]).is_ok());
        assert!(queue.push(&[4, 5]).is_ok());
        assert_eq!(queue.drained(), Ok(false));
        let mut out = vec![99];
        queue.take(4, 0, &mut out);
        assert_eq!(
            out,
            vec![1, 2, 3, 4],
            "oldest first, at most `room`, `out` cleared"
        );
        assert_eq!(
            queue.drained(),
            Ok(false),
            "samples on their way to the device still count"
        );
        queue.take(10, 3, &mut out);
        assert_eq!(out, vec![5]);
        assert_eq!(queue.drained(), Ok(false), "the device still holds samples");
        queue.take(10, 0, &mut out);
        assert!(out.is_empty());
        assert_eq!(queue.drained(), Ok(true), "all played");
    }

    #[test]
    fn a_device_that_ended_refuses_more_audio_with_the_reason() {
        let queue = PlaybackQueue::default();
        assert!(queue.push(&[1; 100]).is_ok());
        queue.end("the speaker was unplugged");
        let refused = queue.push(&[1]).err();
        assert_eq!(
            refused.as_ref().map(|e| e.message.as_str()),
            Some("the speaker was unplugged")
        );
        assert_eq!(refused.map(|e| e.kind), Some(ErrorKind::NotFound));
        assert!(queue.drained().is_err());
        let mut out = Vec::new();
        queue.take(10, 0, &mut out);
        assert!(out.is_empty(), "queued audio was dropped");
    }
}
