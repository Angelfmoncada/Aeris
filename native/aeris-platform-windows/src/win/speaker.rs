//! Speech playback with WASAPI in shared mode. The engine streams mono 16-bit PCM; Windows
//! converts it to the device's own format (its resampler and channel mixer) and mixes it with
//! other apps. The stream shows in the Windows volume mixer, where the user can turn it down or
//! mute it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use aeris_platform::audio::{AudioDevice, PlaybackQueue, SPEAKER_RATES, SpeakerStream};
use aeris_platform::{ErrorKind, PlatformError};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_SERVICE_NOT_RUNNING, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioRenderClient, IMMDevice,
    WAVE_FORMAT_PCM, WAVEFORMATEX, eRender,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows_core::HRESULT;

use super::audio::{ComScope, Event, endpoint, endpoints, friendly_name};

/// Buffer WASAPI keeps for this stream (100-ns units). Stopping is immediate whatever it holds,
/// so a roomy 200 ms only protects against underruns when the host is busy.
const BUFFER_HNS: i64 = 2_000_000;
/// The playback thread wakes at least this often to notice a stop request.
const WAIT_MS: u32 = 50;
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
const UNNAMED: &str = "Speaker";

/// Plain-language meaning of the failures a user can do something about.
fn known(code: HRESULT) -> Option<(ErrorKind, &'static str)> {
    match code {
        AUDCLNT_E_DEVICE_IN_USE => Some((
            ErrorKind::Os,
            "another app is using the speaker exclusively",
        )),
        AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_RESOURCES_INVALIDATED => Some((
            ErrorKind::NotFound,
            "the speaker was disconnected or disabled",
        )),
        AUDCLNT_E_SERVICE_NOT_RUNNING => {
            Some((ErrorKind::Os, "the Windows audio service is not running"))
        }
        _ => None,
    }
}

fn speaker_error(step: &str, error: &windows_core::Error) -> PlatformError {
    match known(error.code()) {
        Some((kind, text)) => PlatformError::new(kind, text),
        None => PlatformError::os(format!("speaker ({step}): {}", error.message())),
    }
}

fn ended_reason(error: &windows_core::Error) -> String {
    match known(error.code()) {
        Some((_, text)) => text.to_string(),
        None => format!("the speaker stopped: {}", error.message()),
    }
}

/// The active speakers; `default` marks the one Windows uses unless told otherwise.
pub(crate) fn speakers() -> Result<Vec<AudioDevice>, PlatformError> {
    let _com = ComScope::enter();
    endpoints(eRender, UNNAMED).map_err(|e| speaker_error("devices", &e))
}

/// One playback, owned by the playback thread. On drop the stream stops first (Drop below), then
/// the COM objects are released, then the event closes (field order).
struct Render {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: Event,
    /// Size of the device buffer, in samples (mono: one sample per frame).
    capacity: u32,
}

impl Render {
    fn open(device: &IMMDevice, rate: u32) -> Result<Self, PlatformError> {
        // SAFETY: activates the audio client of a live device.
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|e| speaker_error("activate", &e))?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        // SAFETY: `format` describes plain mono PCM and outlives the call; in shared mode Windows
        // converts to the device's own format.
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                BUFFER_HNS,
                0,
                &format,
                None,
            )
        }
        .map_err(|e| speaker_error("initialize", &e))?;
        let event = Event::new().map_err(|e| speaker_error("event", &e))?;
        // SAFETY: the event outlives the stream (it is dropped after the client stops).
        unsafe { client.SetEventHandle(event.0) }.map_err(|e| speaker_error("event", &e))?;
        // SAFETY: plain call on an initialized client.
        let capacity =
            unsafe { client.GetBufferSize() }.map_err(|e| speaker_error("buffer", &e))?;
        // SAFETY: the render service of an initialized client.
        let render: IAudioRenderClient =
            unsafe { client.GetService() }.map_err(|e| speaker_error("render", &e))?;
        // Starting with an empty buffer is fine in shared mode: Windows plays silence until the
        // first samples arrive.
        // SAFETY: starts the initialized stream; it is stopped in Drop.
        unsafe { client.Start() }.map_err(|e| speaker_error("start", &e))?;
        Ok(Self {
            client,
            render,
            event,
            capacity,
        })
    }

    /// Top the device buffer up from the queue, oldest samples first.
    fn fill(&self, queue: &PlaybackQueue, scratch: &mut Vec<i16>) -> windows_core::Result<()> {
        // SAFETY: plain call on a started client.
        let held = unsafe { self.client.GetCurrentPadding() }?;
        let room = self.capacity.saturating_sub(held);
        queue.take(room as usize, held as usize, scratch);
        if scratch.is_empty() {
            return Ok(());
        }
        // `scratch` holds at most `room` samples, so the count fits the u32 it came from.
        let count = scratch.len() as u32;
        // SAFETY: asks for no more frames than the buffer has room for.
        let data = unsafe { self.render.GetBuffer(count) }?;
        if data.is_null() {
            // Never expected after a successful GetBuffer; play silence rather than garbage.
            // SAFETY: releases exactly the frames obtained above, marked silent.
            return unsafe {
                self.render
                    .ReleaseBuffer(count, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
            };
        }
        // SAFETY: GetBuffer returned room for `count` mono 16-bit frames, `count` * 2 bytes,
        // valid until ReleaseBuffer; written as bytes, so no alignment is assumed.
        let bytes = unsafe { std::slice::from_raw_parts_mut(data, scratch.len() * 2) };
        for (out, sample) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(scratch.iter()) {
            *out = sample.to_le_bytes();
        }
        // SAFETY: releases exactly the frames obtained above, all of them written.
        unsafe { self.render.ReleaseBuffer(count, 0) }
    }

    /// Play from the queue until asked to stop. Returns why the device stopped by itself, if it
    /// did.
    fn pump(&self, queue: &PlaybackQueue, stop: &AtomicBool) -> Option<String> {
        let mut scratch = Vec::with_capacity(self.capacity as usize);
        while !stop.load(Ordering::Acquire) {
            // SAFETY: waits on the event this playback owns.
            unsafe { WaitForSingleObject(self.event.0, WAIT_MS) };
            if stop.load(Ordering::Acquire) {
                break;
            }
            if let Err(e) = self.fill(queue, &mut scratch) {
                return Some(ended_reason(&e));
            }
        }
        None
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        // SAFETY: stops the stream started in `open`; what the buffer still holds is discarded
        // with the client. A failure (device gone) changes nothing.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

type Ready = mpsc::Sender<Result<String, PlatformError>>;

/// The playback thread: open the device, report back, then play until told to stop.
fn run(
    device: Option<String>,
    rate: u32,
    queue: Arc<PlaybackQueue>,
    stop: Arc<AtomicBool>,
    ready: Ready,
) {
    let _com = ComScope::enter();
    let opened = endpoint(eRender, device.as_deref())
        .map_err(|_| {
            PlatformError::not_found(if device.is_some() {
                "that speaker is not connected"
            } else {
                "no speaker is connected"
            })
        })
        .and_then(|d| {
            let name = friendly_name(&d).unwrap_or_else(|| UNNAMED.to_string());
            Render::open(&d, rate).map(|render| (name, render))
        });
    let render = match opened {
        Ok((name, render)) => {
            if ready.send(Ok(name)).is_err() {
                return; // the opener stopped waiting: play nothing
            }
            render
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if let Some(reason) = render.pump(&queue, &stop) {
        tracing::debug!("the speaker ended: {reason}");
        queue.end(reason);
    }
}

/// An open speaker. Dropping it stops playback at once and waits for the playback thread.
pub(crate) struct Speaker {
    name: String,
    queue: Arc<PlaybackQueue>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl SpeakerStream for Speaker {
    fn device_name(&self) -> &str {
        &self.name
    }

    fn play(&mut self, samples: &[i16]) -> Result<(), PlatformError> {
        self.queue.push(samples)
    }

    fn drained(&self) -> Result<bool, PlatformError> {
        self.queue.drained()
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            // The thread notices the flag within WAIT_MS.
            let _ = thread.join();
        }
    }
}

/// Open a speaker (`None`: the Windows default) to play mono 16-bit PCM at one of
/// [`SPEAKER_RATES`].
pub(crate) fn open(device_id: Option<&str>, sample_rate: u32) -> Result<Speaker, PlatformError> {
    if !SPEAKER_RATES.contains(&sample_rate) {
        return Err(PlatformError::unsupported(format!(
            "unsupported speech sample rate {sample_rate}"
        )));
    }
    let queue = Arc::new(PlaybackQueue::default());
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel();
    let device = device_id.map(str::to_string);
    let (thread_queue, flag) = (Arc::clone(&queue), Arc::clone(&stop));
    let thread = std::thread::Builder::new()
        .name("aeris-speaker".into())
        .spawn(move || run(device, sample_rate, thread_queue, flag, ready_tx))
        .map_err(|e| PlatformError::os(format!("speaker thread: {e}")))?;
    match ready_rx.recv_timeout(OPEN_TIMEOUT) {
        Ok(Ok(name)) => Ok(Speaker {
            name,
            queue,
            stop,
            thread: Some(thread),
        }),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        }
        Err(_) => {
            // The device did not answer. Do not block the host on it: the thread plays nothing
            // once it sees the flag, and ends by itself.
            stop.store(true, Ordering::Release);
            Err(PlatformError::new(
                ErrorKind::Timeout,
                "the speaker did not start",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_a_user_can_fix_are_explained() {
        assert_eq!(
            known(AUDCLNT_E_DEVICE_INVALIDATED).map(|k| k.0),
            Some(ErrorKind::NotFound)
        );
        assert!(known(AUDCLNT_E_DEVICE_IN_USE).is_some());
        assert_eq!(known(HRESULT(0x8000_4005_u32 as i32)), None);
    }

    #[test]
    fn unsupported_rates_are_refused_before_any_device_opens() {
        let refused = open(None, 8_000).err().map(|e| e.kind);
        assert_eq!(refused, Some(ErrorKind::Unsupported));
    }
}
