//! Native speech (AVSpeechSynthesizer) on its own thread, which owns the synthesizer. A new
//! utterance interrupts the previous one; the voice is picked by name or language.

use std::sync::{Mutex, mpsc};
use std::time::Duration;

use aeris_platform::PlatformError;
use objc2::rc::Retained;
use objc2_avf_audio::{
    AVSpeechBoundary, AVSpeechSynthesisVoice, AVSpeechSynthesizer, AVSpeechUtterance,
    AVSpeechUtteranceDefaultSpeechRate, AVSpeechUtteranceMaximumSpeechRate,
    AVSpeechUtteranceMinimumSpeechRate,
};
use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
use objc2_foundation::NSString;

use crate::speech_rules::{MAX_TEXT, VoiceInfo, av_rate, language_tag, pick_voice};

const START_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the speech thread lets its run loop work while idle.
const PUMP_EVERY: Duration = Duration::from_millis(50);

struct Request {
    text: String,
    language: Option<String>,
    voice: Option<String>,
    rate: Option<f64>,
}

enum Command {
    Speak(Request, mpsc::SyncSender<Result<(), PlatformError>>),
    Stop,
}

pub(crate) fn installed_voices() -> Vec<VoiceInfo> {
    // SAFETY: listing the installed voices has no preconditions.
    let voices = unsafe { AVSpeechSynthesisVoice::speechVoices() };
    voices
        .to_vec()
        .iter()
        .map(|v| {
            // SAFETY: plain property reads of a voice object.
            unsafe {
                VoiceInfo {
                    identifier: v.identifier().to_string(),
                    name: v.name().to_string(),
                    language: v.language().to_string(),
                    quality: v.quality().0 as i64,
                }
            }
        })
        .collect()
}

fn voice_for(request: &Request) -> Option<Retained<AVSpeechSynthesisVoice>> {
    let voices = installed_voices();
    if let Some(v) = pick_voice(
        &voices,
        request.language.as_deref(),
        request.voice.as_deref(),
    )
    .and_then(|i| voices.get(i))
    {
        // SAFETY: looking a voice up by an identifier macOS just listed.
        return unsafe {
            AVSpeechSynthesisVoice::voiceWithIdentifier(&NSString::from_str(&v.identifier))
        };
    }
    let tag = request.language.as_deref().and_then(language_tag)?;
    // SAFETY: looking a voice up by a BCP 47 tag (nil when none is installed).
    unsafe { AVSpeechSynthesisVoice::voiceWithLanguage(Some(&NSString::from_str(&tag))) }
}

fn speak(synth: &AVSpeechSynthesizer, request: &Request) -> Result<(), PlatformError> {
    let text = request.text.trim();
    // SAFETY: stopping the synthesizer this thread owns.
    let _ = unsafe { synth.stopSpeakingAtBoundary(AVSpeechBoundary::Immediate) };
    if text.is_empty() {
        return Ok(());
    }
    // SAFETY: creating and configuring an utterance this thread owns; the rate stays within the
    // synthesizer's documented range.
    unsafe {
        let utterance = AVSpeechUtterance::speechUtteranceWithString(&NSString::from_str(text));
        utterance.setVoice(voice_for(request).as_deref());
        utterance.setRate(av_rate(
            request.rate,
            AVSpeechUtteranceMinimumSpeechRate,
            AVSpeechUtteranceMaximumSpeechRate,
            AVSpeechUtteranceDefaultSpeechRate,
        ));
        synth.speakUtterance(&utterance);
    }
    Ok(())
}

fn run(rx: mpsc::Receiver<Command>) {
    // SAFETY: a synthesizer owned and used by this thread only.
    let synth = unsafe { AVSpeechSynthesizer::new() };
    loop {
        match rx.recv_timeout(PUMP_EVERY) {
            Ok(Command::Speak(request, reply)) => {
                let result = speak(&synth, &request);
                if let Err(e) = &result {
                    tracing::debug!("speech failed: {e}");
                }
                let _ = reply.send(result);
            }
            Ok(Command::Stop) => {
                // SAFETY: stopping the synthesizer this thread owns.
                let _ = unsafe { synth.stopSpeakingAtBoundary(AVSpeechBoundary::Immediate) };
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        // Work the synthesizer scheduled on this thread's run loop (if any) runs here.
        // SAFETY: reading an immutable constant exported by CoreFoundation.
        let mode = unsafe { kCFRunLoopDefaultMode };
        let _ = CFRunLoop::run_in_mode(mode, 0.0, true);
    }
}

pub(crate) struct Speech {
    tx: Mutex<Option<mpsc::Sender<Command>>>,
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
        let (reply, answer) = mpsc::sync_channel(1);
        let request = Request {
            text: text.chars().take(MAX_TEXT).collect(),
            language: language.map(str::to_string),
            voice: voice.map(str::to_string),
            rate,
        };
        self.send(Command::Speak(request, reply))?;
        answer
            .recv_timeout(START_TIMEOUT)
            .map_err(|_| PlatformError::os("speech did not start"))?
    }

    pub(crate) fn stop(&self) {
        let _ = self.send(Command::Stop);
    }
}
