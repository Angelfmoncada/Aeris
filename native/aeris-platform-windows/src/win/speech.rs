//! Native speech (SAPI) for when no cloud or local voice is configured. Runs on its own thread.

use std::sync::{Mutex, mpsc};
use std::time::Duration;

use aeris_platform::PlatformError;
use windows::Win32::Media::Speech::{
    IEnumSpObjectTokens, ISpObjectToken, ISpObjectTokenCategory, ISpVoice, SPCAT_VOICES, SPF_ASYNC,
    SPF_IS_NOT_XML, SPF_PURGEBEFORESPEAK, SpObjectTokenCategory, SpVoice,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows_core::{PCWSTR, w};

use super::util::wide;

const MAX_TEXT: usize = 5000;

struct Request {
    text: String,
    language: Option<String>,
    voice: Option<String>,
    rate: Option<f64>,
}

enum Command {
    Speak(Request, mpsc::Sender<Result<(), PlatformError>>),
    Stop,
}

pub(crate) struct Speech {
    tx: Mutex<Option<mpsc::Sender<Command>>>,
}

/// Primary language id of an LCID written in hex ("c0a" -> 0x0a Spanish, "409" -> 0x09 English).
fn primary_language(lcid_hex: &str) -> Option<u32> {
    u32::from_str_radix(lcid_hex.trim(), 16)
        .ok()
        .map(|lcid| lcid & 0x3ff)
}

fn wanted_language(code: &str) -> Option<u32> {
    match code
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "es" => Some(0x0a),
        "en" => Some(0x09),
        "fr" => Some(0x0c),
        "de" => Some(0x07),
        "it" => Some(0x10),
        "pt" => Some(0x16),
        _ => None,
    }
}

/// SAPI rate (-10..=10) for a speed factor (1.0 = normal).
fn sapi_rate(rate: Option<f64>) -> i32 {
    rate.filter(|r| r.is_finite())
        .map_or(0, |r| ((r - 1.0) * 10.0).round().clamp(-10.0, 10.0) as i32)
}

struct VoiceInfo {
    token: ISpObjectToken,
    name: String,
    languages: Vec<u32>,
}

fn attribute(token: &ISpObjectToken, name: PCWSTR) -> Option<String> {
    // SAFETY: registry-backed token reads; the returned string is freed with CoTaskMemFree.
    unsafe {
        let attributes = token.OpenKey(w!("Attributes")).ok()?;
        let value = attributes.GetStringValue(name).ok()?;
        let text = value.to_string().ok();
        CoTaskMemFree(Some(value.0 as *const core::ffi::c_void));
        text
    }
}

fn voice_tokens() -> Option<IEnumSpObjectTokens> {
    // SAFETY: SAPI token enumeration on a COM-initialized thread.
    unsafe {
        let category: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).ok()?;
        category.SetId(SPCAT_VOICES, false).ok()?;
        category.EnumTokens(PCWSTR::null(), PCWSTR::null()).ok()
    }
}

fn installed_voices() -> Vec<VoiceInfo> {
    let Some(tokens) = voice_tokens() else {
        return Vec::new();
    };
    let mut count = 0u32;
    // SAFETY: plain count query.
    if unsafe { tokens.GetCount(&mut count) }.is_err() {
        return Vec::new();
    }
    (0..count.min(64))
        // SAFETY: index below the reported count.
        .filter_map(|i| unsafe { tokens.Item(i) }.ok())
        .map(|token| VoiceInfo {
            name: attribute(&token, w!("Name")).unwrap_or_default(),
            languages: attribute(&token, w!("Language"))
                .map(|l| l.split(';').filter_map(primary_language).collect())
                .unwrap_or_default(),
            token,
        })
        .collect()
}

/// A voice by (part of) its name first, else one that speaks the language.
fn pick_voice(voices: &[VoiceInfo], language: Option<&str>, voice: Option<&str>) -> Option<usize> {
    let wanted = voice
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty());
    if let Some(wanted) = wanted
        && let Some(i) = voices
            .iter()
            .position(|v| v.name.to_lowercase().contains(&wanted))
    {
        return Some(i);
    }
    let lang = language.and_then(wanted_language)?;
    voices.iter().position(|v| v.languages.contains(&lang))
}

type Selection = Option<(Option<String>, Option<String>)>;

fn speak(
    voice: &ISpVoice,
    selected: &mut Selection,
    request: Request,
) -> Result<(), PlatformError> {
    let wanted = (request.language.clone(), request.voice.clone());
    if selected.as_ref() != Some(&wanted) {
        let voices = installed_voices();
        if let Some(i) = pick_voice(
            &voices,
            request.language.as_deref(),
            request.voice.as_deref(),
        ) {
            // SAFETY: selecting an installed voice token.
            let _ = unsafe { voice.SetVoice(&voices[i].token) };
        }
        *selected = Some(wanted);
    }
    let flags = (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0 | SPF_IS_NOT_XML.0) as u32;
    let text = wide(&request.text);
    // SAFETY: `text` is NUL-terminated and alive during the call (SAPI copies it for async speech).
    unsafe {
        let _ = voice.SetRate(sapi_rate(request.rate));
        voice.Speak(PCWSTR(text.as_ptr()), flags, None)
    }
    .map(|_| ())
    .map_err(|e| PlatformError::os(format!("speech: {}", e.message())))
}

fn run(rx: mpsc::Receiver<Command>) {
    // SAFETY: COM init for this thread, balanced at the end.
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    {
        // SAFETY: creating the SAPI voice on this thread.
        let voice: Option<ISpVoice> = unsafe { CoCreateInstance(&SpVoice, None, CLSCTX_ALL) }.ok();
        let mut selected: Selection = None;
        while let Ok(command) = rx.recv() {
            match (command, &voice) {
                (Command::Speak(_, reply), None) => {
                    let _ = reply.send(Err(PlatformError::unsupported(
                        "Windows speech is not available",
                    )));
                }
                (Command::Speak(request, reply), Some(v)) => {
                    let _ = reply.send(speak(v, &mut selected, request));
                }
                (Command::Stop, Some(v)) => {
                    let empty = wide("");
                    let flags = (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32;
                    // SAFETY: purging the queue with an empty utterance.
                    let _ = unsafe { v.Speak(PCWSTR(empty.as_ptr()), flags, None) };
                }
                (Command::Stop, None) => {}
            }
        }
    }
    if hr.is_ok() {
        // SAFETY: all COM objects of this thread were dropped above.
        unsafe { CoUninitialize() };
    }
}

impl Speech {
    pub(crate) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("aeris-speech".into())
            .spawn(move || run(rx))
            .is_ok();
        Self {
            tx: Mutex::new(started.then_some(tx)),
        }
    }

    fn send(&self, command: Command) -> Result<(), PlatformError> {
        let guard = self
            .tx
            .lock()
            .map_err(|_| PlatformError::os("speech state poisoned"))?;
        guard
            .as_ref()
            .ok_or_else(|| PlatformError::unsupported("speech thread unavailable"))?
            .send(command)
            .map_err(|_| PlatformError::os("speech thread stopped"))
    }

    pub(crate) fn speak(
        &self,
        text: &str,
        language: Option<&str>,
        voice: Option<&str>,
        rate: Option<f64>,
    ) -> Result<(), PlatformError> {
        let (reply, rx) = mpsc::channel();
        let request = Request {
            text: text.chars().take(MAX_TEXT).collect(),
            language: language.map(str::to_string),
            voice: voice.map(str::to_string),
            rate,
        };
        self.send(Command::Speak(request, reply))?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| PlatformError::os("speech did not start"))?
    }

    pub(crate) fn stop(&self) {
        let _ = self.send(Command::Stop);
    }

    /// Names of the installed Windows voices (diagnostics and the voice picker).
    pub(crate) fn voice_names() -> Vec<String> {
        // SAFETY: COM for the calling thread while enumerating; balanced below.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let names = installed_voices()
            .into_iter()
            .map(|v| v.name)
            .filter(|n| !n.is_empty())
            .collect();
        if hr.is_ok() {
            // SAFETY: the voice tokens were dropped above.
            unsafe { CoUninitialize() };
        }
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_and_rates() {
        assert_eq!(primary_language("c0a"), Some(0x0a));
        assert_eq!(primary_language("409"), Some(0x09));
        assert_eq!(primary_language("zz"), None);
        assert_eq!(wanted_language("es-MX"), Some(0x0a));
        assert_eq!(wanted_language("en"), Some(0x09));
        assert_eq!(wanted_language("xx"), None);
        assert_eq!(sapi_rate(None), 0);
        assert_eq!(sapi_rate(Some(1.5)), 5);
        assert_eq!(sapi_rate(Some(9.0)), 10);
        assert_eq!(sapi_rate(Some(f64::NAN)), 0);
    }

    #[test]
    fn this_machine_has_windows_voices() {
        let names = Speech::voice_names();
        assert!(!names.is_empty(), "no SAPI voices installed");
    }
}
