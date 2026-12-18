//! Microphone capture with WASAPI in shared mode. Windows converts whatever the device delivers
//! into mono 16-bit PCM at the rate Aeris asks for (its own resampler and channel mixer), so every
//! microphone looks the same to the host. Windows' privacy settings may keep desktop apps away
//! from the microphone: Aeris reports that and never works around it. While a stream is open
//! Windows also shows its own microphone indicator.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use aeris_platform::audio::{AudioDevice, MIC_RATES, MicEvent, MicSink, MicStream};
use aeris_platform::{ErrorKind, PlatformError};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, HANDLE};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_SERVICE_NOT_RUNNING, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE, EDataFlow, IAudioCaptureClient,
    IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM,
    WAVEFORMATEX, eCapture, eConsole,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToBSTR};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_core::{HRESULT, PCWSTR};

use super::util::wide;

/// Buffer WASAPI keeps for this stream (100-ns units): 200 ms absorbs scheduling hiccups.
const BUFFER_HNS: i64 = 2_000_000;
/// The capture thread wakes at least this often to notice a stop request.
const WAIT_MS: u32 = 50;
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
const UNNAMED: &str = "Microphone";

/// COM for the calling thread while alive. Joining an apartment the thread already has is fine:
/// the device APIs work in both kinds.
pub(super) struct ComScope {
    initialized: bool,
}

impl ComScope {
    pub(super) fn enter() -> Self {
        // SAFETY: initializes COM for this thread; undone in Drop only when this call succeeded.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            initialized: hr.is_ok(),
        }
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: balances the successful CoInitializeEx; the COM objects of this scope were
            // created after it and are already released.
            unsafe { CoUninitialize() };
        }
    }
}

/// Plain-language meaning of the failures a user can do something about.
fn known(code: HRESULT) -> Option<(ErrorKind, &'static str)> {
    match code {
        E_ACCESSDENIED => Some((
            ErrorKind::PermissionDenied,
            "Windows does not let desktop apps use the microphone; allow it in Windows Settings > Privacy > Microphone",
        )),
        AUDCLNT_E_DEVICE_IN_USE => Some((
            ErrorKind::Os,
            "another app is using the microphone exclusively",
        )),
        AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_RESOURCES_INVALIDATED => Some((
            ErrorKind::NotFound,
            "the microphone was disconnected or disabled",
        )),
        AUDCLNT_E_SERVICE_NOT_RUNNING => {
            Some((ErrorKind::Os, "the Windows audio service is not running"))
        }
        _ => None,
    }
}

fn mic_error(step: &str, error: &windows_core::Error) -> PlatformError {
    match known(error.code()) {
        Some((kind, text)) => PlatformError::new(kind, text),
        None => PlatformError::os(format!("microphone ({step}): {}", error.message())),
    }
}

fn ended_reason(error: &windows_core::Error) -> String {
    match known(error.code()) {
        Some((_, text)) => text.to_string(),
        None => format!("the microphone stopped: {}", error.message()),
    }
}

fn enumerator() -> windows_core::Result<IMMDeviceEnumerator> {
    // SAFETY: creates the system's audio device enumerator (an in-process COM object).
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn device_id(device: &IMMDevice) -> Option<String> {
    // SAFETY: GetId returns a CoTaskMem string; it is copied, then freed exactly once.
    unsafe {
        let raw = device.GetId().ok()?;
        let id = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const core::ffi::c_void));
        id
    }
}

pub(super) fn friendly_name(device: &IMMDevice) -> Option<String> {
    // SAFETY: reads one property from the device's read-only store; the PROPVARIANT is cleared.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let mut value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let name = PropVariantToBSTR(&value)
            .ok()
            .map(|b| String::from_utf16_lossy(&b));
        let _ = PropVariantClear(&mut value);
        name.filter(|n| !n.trim().is_empty())
    }
}

/// The active microphones; `default` marks the one Windows uses unless told otherwise.
pub(crate) fn microphones() -> Result<Vec<AudioDevice>, PlatformError> {
    let _com = ComScope::enter();
    endpoints(eCapture, UNNAMED).map_err(|e| mic_error("devices", &e))
}

/// The active endpoints of one direction (`eCapture`, `eRender`); `default` marks the one Windows
/// uses unless told otherwise. Needs COM on the calling thread.
pub(super) fn endpoints(flow: EDataFlow, unnamed: &str) -> windows_core::Result<Vec<AudioDevice>> {
    let enumerator = enumerator()?;
    // SAFETY: plain calls on a live enumerator; every returned object is owned here.
    let default = unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole) }
        .ok()
        .and_then(|d| device_id(&d));
    // SAFETY: as above.
    let collection = unsafe { enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) }?;
    // SAFETY: as above.
    let count = unsafe { collection.GetCount() }?;
    let mut out = Vec::new();
    for index in 0..count {
        // SAFETY: `index` is below the collection's count.
        let Ok(device) = (unsafe { collection.Item(index) }) else {
            continue;
        };
        let Some(id) = device_id(&device) else {
            continue;
        };
        out.push(AudioDevice {
            name: friendly_name(&device).unwrap_or_else(|| unnamed.to_string()),
            default: default.as_deref() == Some(id.as_str()),
            id,
        });
    }
    Ok(out)
}

/// One endpoint of a direction by id, or the Windows default (`None`). Needs COM on the calling
/// thread.
pub(super) fn endpoint(flow: EDataFlow, id: Option<&str>) -> windows_core::Result<IMMDevice> {
    let enumerator = enumerator()?;
    match id {
        Some(id) => {
            let wide_id = wide(id);
            // SAFETY: `wide_id` is NUL-terminated and alive during the call.
            unsafe { enumerator.GetDevice(PCWSTR(wide_id.as_ptr())) }
        }
        // SAFETY: plain call on a live enumerator.
        None => unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole) },
    }
}

fn open_device(id: Option<&str>) -> Result<IMMDevice, PlatformError> {
    endpoint(eCapture, id).map_err(|_| match id {
        Some(_) => PlatformError::not_found("that microphone is not connected"),
        None => PlatformError::not_found("no microphone is connected"),
    })
}

/// An auto-reset event handle, closed on drop.
pub(super) struct Event(pub(super) HANDLE);

impl Event {
    pub(super) fn new() -> windows_core::Result<Self> {
        // SAFETY: an unnamed auto-reset event owned by the returned value.
        unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.map(Self)
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: closes the handle this value owns, once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// One recording, owned by the capture thread. On drop the stream stops first (Drop below),
/// then the COM objects are released, then the event closes (field order).
struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: Event,
}

impl Capture {
    fn open(device: &IMMDevice, rate: u32) -> Result<Self, PlatformError> {
        // SAFETY: activates the audio client of a live device.
        let client: IAudioClient =
            unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|e| mic_error("activate", &e))?;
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
        // converts from the device's own format.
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
        .map_err(|e| mic_error("initialize", &e))?;
        let event = Event::new().map_err(|e| mic_error("event", &e))?;
        // SAFETY: the event outlives the stream (it is dropped after the client stops).
        unsafe { client.SetEventHandle(event.0) }.map_err(|e| mic_error("event", &e))?;
        // SAFETY: the capture service of an initialized client.
        let capture: IAudioCaptureClient =
            unsafe { client.GetService() }.map_err(|e| mic_error("capture", &e))?;
        // SAFETY: starts the initialized stream; it is stopped in Drop.
        unsafe { client.Start() }.map_err(|e| mic_error("start", &e))?;
        Ok(Self {
            client,
            capture,
            event,
        })
    }

    /// Move every packet WASAPI holds into `out`.
    fn drain(&self, out: &mut Vec<i16>) -> windows_core::Result<()> {
        loop {
            // SAFETY: plain call on a started capture client.
            let packet = unsafe { self.capture.GetNextPacketSize() }?;
            if packet == 0 {
                return Ok(());
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let (mut frames, mut flags) = (0u32, 0u32);
            // SAFETY: out pointers to locals; the buffer stays valid until ReleaseBuffer.
            unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
            }?;
            let count = frames as usize;
            if data.is_null() || (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 {
                out.resize(out.len() + count, 0);
            } else {
                // SAFETY: the stream is mono 16-bit PCM, so the buffer holds `frames` * 2 bytes;
                // it is read as bytes (no alignment assumed) before ReleaseBuffer.
                let bytes = unsafe { std::slice::from_raw_parts(data, count * 2) };
                out.extend(
                    bytes
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| i16::from_le_bytes(*b)),
                );
            }
            // SAFETY: releases exactly the frames obtained above.
            unsafe { self.capture.ReleaseBuffer(frames) }?;
        }
    }

    /// Deliver audio until asked to stop. Returns why the device stopped by itself, if it did.
    fn pump(&self, sink: &mut MicSink, stop: &AtomicBool) -> Option<String> {
        let mut samples = Vec::new();
        while !stop.load(Ordering::Acquire) {
            // SAFETY: waits on the event this capture owns.
            unsafe { WaitForSingleObject(self.event.0, WAIT_MS) };
            if let Err(e) = self.drain(&mut samples) {
                return Some(ended_reason(&e));
            }
            if !samples.is_empty() && !stop.load(Ordering::Acquire) {
                sink(MicEvent::Audio(&samples));
            }
            samples.clear();
        }
        None
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: stops the stream started in `open`; a failure (device gone) changes nothing.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

type Ready = mpsc::Sender<Result<String, PlatformError>>;

/// The capture thread: open the device, report back, then record until told to stop.
fn record(
    device: Option<String>,
    rate: u32,
    mut sink: MicSink,
    stop: Arc<AtomicBool>,
    ready: Ready,
) {
    let _com = ComScope::enter();
    let opened = open_device(device.as_deref()).and_then(|d| {
        let name = friendly_name(&d).unwrap_or_else(|| UNNAMED.to_string());
        Capture::open(&d, rate).map(|capture| (name, capture))
    });
    let capture = match opened {
        Ok((name, capture)) => {
            if ready.send(Ok(name)).is_err() {
                return; // the opener stopped waiting: record nothing
            }
            capture
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if let Some(reason) = capture.pump(&mut sink, &stop) {
        tracing::debug!("the microphone ended: {reason}");
        sink(MicEvent::Ended(&reason));
    }
}

/// An open microphone. Dropping it stops the capture thread and waits for it, so the sink is
/// never called afterwards.
pub(crate) struct Mic {
    name: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MicStream for Mic {
    fn device_name(&self) -> &str {
        &self.name
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            // The thread notices the flag within WAIT_MS.
            let _ = thread.join();
        }
    }
}

/// Start recording from a microphone (`None`: the Windows default) at one of [`MIC_RATES`].
pub(crate) fn open(
    device_id: Option<&str>,
    sample_rate: u32,
    sink: MicSink,
) -> Result<Mic, PlatformError> {
    if !MIC_RATES.contains(&sample_rate) {
        return Err(PlatformError::unsupported(format!(
            "unsupported microphone sample rate {sample_rate}"
        )));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel();
    let device = device_id.map(str::to_string);
    let flag = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name("aeris-mic".into())
        .spawn(move || record(device, sample_rate, sink, flag, ready_tx))
        .map_err(|e| PlatformError::os(format!("microphone thread: {e}")))?;
    match ready_rx.recv_timeout(OPEN_TIMEOUT) {
        Ok(Ok(name)) => Ok(Mic {
            name,
            stop,
            thread: Some(thread),
        }),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        }
        Err(_) => {
            // The device did not answer. Do not block the host on it: the thread records nothing
            // once it sees the flag, and ends by itself.
            stop.store(true, Ordering::Release);
            Err(PlatformError::new(
                ErrorKind::Timeout,
                "the microphone did not start",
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
            known(E_ACCESSDENIED).map(|k| k.0),
            Some(ErrorKind::PermissionDenied)
        );
        assert_eq!(
            known(AUDCLNT_E_DEVICE_INVALIDATED).map(|k| k.0),
            Some(ErrorKind::NotFound)
        );
        assert!(known(AUDCLNT_E_DEVICE_IN_USE).is_some());
        assert_eq!(known(HRESULT(0x8000_4005_u32 as i32)), None);
    }

    #[test]
    fn unsupported_rates_are_refused_before_any_device_opens() {
        let sink: MicSink = Box::new(|_| {});
        let refused = open(None, 44_100, sink).err().map(|e| e.kind);
        assert_eq!(refused, Some(ErrorKind::Unsupported));
    }
}
