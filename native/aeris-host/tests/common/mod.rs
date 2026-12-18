//! Test doubles shared by the integration tests: a scripted desktop and a recording UI.
//! Every test binary compiles this module, and none uses all of it.
#![allow(dead_code, clippy::expect_used, clippy::unwrap_used, clippy::panic)]

pub mod engine;

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use aeris_host::{HostStatus, UiBridge, UiFuture};
use aeris_platform::desktop::{ElementOp, EventSink, TreeLimits};
use aeris_platform::{
    AudioDevice, Bgra, Desktop, DesktopEvent, ElementProbe, KeyCombo, MicEvent, MicSink, MicStream,
    PlatformError, SpeakerStream,
};
use aeris_protocol::{
    ActVia, AppIdentity, ConfirmBy, Display, ElementAction, ElementSnapshot, MouseButton, Point,
    Rect, ScrollDirection, UiConfirmParams, UiConfirmResult, UiElement, UiRequestControlParams,
    UiRequestControlResult, WindowCommand, WindowInfo,
};
use serde_json::Value;

pub const GRAY: u8 = 120;

// ---------------------------------------------------------------------------------- desktop
pub fn window(id: &str, pid: u32, process: &str, bounds: Rect) -> WindowInfo {
    WindowInfo {
        window_id: id.into(),
        app: AppIdentity {
            pid,
            process_name: process.into(),
            ..Default::default()
        },
        title: Some(format!("{process} window")),
        bounds,
        display_id: Some("d0".into()),
        focused: Some(id == "w100"),
        minimized: Some(false),
        elevated: Some(false),
    }
}

pub fn notepad() -> WindowInfo {
    window(
        "w100",
        4242,
        "notepad.exe",
        Rect::new(100.0, 100.0, 800.0, 600.0),
    )
}

pub fn secret() -> WindowInfo {
    window(
        "w200",
        777,
        "secret.exe",
        Rect::new(1000.0, 100.0, 400.0, 300.0),
    )
}

pub fn element(
    id: &str,
    role: &str,
    name: &str,
    rect: Rect,
    actions: Vec<ElementAction>,
) -> UiElement {
    UiElement {
        id: id.into(),
        role: role.into(),
        name: Some(name.into()),
        rect,
        enabled: true,
        password: (name == "Password").then_some(true),
        actions,
        ..Default::default()
    }
}

pub fn elements() -> Vec<UiElement> {
    vec![
        element(
            "e1",
            "button",
            "Save",
            Rect::new(200.0, 200.0, 80.0, 30.0),
            vec![ElementAction::Invoke],
        ),
        element(
            "e2",
            "edit",
            "Name",
            Rect::new(200.0, 300.0, 200.0, 30.0),
            vec![ElementAction::SetValue],
        ),
        element(
            "e3",
            "edit",
            "Password",
            Rect::new(200.0, 400.0, 200.0, 30.0),
            vec![],
        ),
    ]
}

/// A scripted microphone: a 440 Hz tone in 10 ms packets while a stream is open.
#[derive(Default)]
pub struct FakeMic {
    /// The adapter can record (otherwise `microphones()` fails like an unsupported platform).
    pub available: AtomicBool,
    /// A stream is recording right now.
    pub live: Arc<AtomicBool>,
    /// Simulate the device being unplugged: the open stream ends by itself.
    pub unplug: Arc<AtomicBool>,
}

struct FakeMicStream {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MicStream for FakeMicStream {
    fn device_name(&self) -> &str {
        "Test microphone"
    }
}

impl Drop for FakeMicStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

/// A scripted speaker: keeps every sample it is asked to play.
#[derive(Default)]
pub struct FakeSpeaker {
    /// The adapter can play (otherwise `speakers()` fails like an unsupported platform).
    pub available: AtomicBool,
    /// Every sample played, in order, across streams.
    pub played: Arc<Mutex<Vec<i16>>>,
    /// "open <device> <rate>" and "close", in order.
    pub events: Arc<Mutex<Vec<String>>>,
    /// Streams open right now.
    pub open: Arc<AtomicUsize>,
    /// The device still holds audio: `drained()` stays false while this is set.
    pub holding: Arc<AtomicBool>,
    /// Simulate the device being unplugged: playing fails from then on.
    pub unplugged: Arc<AtomicBool>,
    /// Times a stream started to open (counted before the delay below).
    pub open_calls: AtomicUsize,
    /// Simulate a slow device: opening a stream takes this many milliseconds.
    pub open_delay_ms: AtomicU64,
}

impl FakeSpeaker {
    pub fn samples(&self) -> Vec<i16> {
        self.played.lock().unwrap().clone()
    }

    pub fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }

    pub fn open_now(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }
}

struct FakeSpeakerStream {
    played: Arc<Mutex<Vec<i16>>>,
    events: Arc<Mutex<Vec<String>>>,
    open: Arc<AtomicUsize>,
    holding: Arc<AtomicBool>,
    unplugged: Arc<AtomicBool>,
}

impl SpeakerStream for FakeSpeakerStream {
    fn device_name(&self) -> &str {
        "Test speaker"
    }

    fn play(&mut self, samples: &[i16]) -> Result<(), PlatformError> {
        if self.unplugged.load(Ordering::SeqCst) {
            return Err(PlatformError::not_found("the test speaker was unplugged"));
        }
        self.played.lock().unwrap().extend_from_slice(samples);
        Ok(())
    }

    fn drained(&self) -> Result<bool, PlatformError> {
        if self.unplugged.load(Ordering::SeqCst) {
            return Err(PlatformError::not_found("the test speaker was unplugged"));
        }
        Ok(!self.holding.load(Ordering::SeqCst))
    }
}

impl Drop for FakeSpeakerStream {
    fn drop(&mut self) {
        self.events.lock().unwrap().push("close".into());
        self.open.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the fake desktop reports as the focused element.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FakeFocus {
    /// The "Name" field (e2).
    #[default]
    Name,
    /// The password field (e3).
    Password,
    /// The focused element cannot be read.
    Unreadable,
}

#[derive(Default)]
pub struct FakeDesktop {
    pub log: Mutex<Vec<String>>,
    pub armed: AtomicBool,
    pub sink: Mutex<Option<EventSink>>,
    /// The hotkey ids registered now (each registration replaces the earlier set).
    pub hotkeys: Mutex<Vec<u32>>,
    pub cursor: Mutex<Point>,
    pub held: Mutex<Vec<String>>,
    pub mic: FakeMic,
    pub speaker: FakeSpeaker,
    pub focus: Mutex<FakeFocus>,
    /// The foreground window cannot be read.
    pub foreground_fails: AtomicBool,
}

impl FakeDesktop {
    pub fn record(&self, entry: impl Into<String>) {
        self.log.lock().unwrap().push(entry.into());
    }

    pub fn entries(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    pub fn emit(&self, event: DesktopEvent) {
        let sink = self.sink.lock().unwrap().clone();
        if let Some(sink) = sink {
            sink(event);
        }
    }
}

pub fn gray(w: f64, h: f64) -> Bgra {
    let (w, h) = (w as u32, h as u32);
    Bgra::new(w, h, [GRAY, GRAY, GRAY, 255].repeat((w * h) as usize)).unwrap()
}

impl Desktop for FakeDesktop {
    fn displays(&self) -> aeris_platform::desktop::Result<Vec<Display>> {
        Ok(vec![Display {
            id: "d0".into(),
            name: None,
            bounds: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            work_area: None,
            scale: 1.0,
            primary: true,
        }])
    }
    fn capture(&self, region: Rect) -> aeris_platform::desktop::Result<Bgra> {
        Ok(gray(region.w, region.h))
    }
    fn capture_window(&self, window_id: &str) -> aeris_platform::desktop::Result<(Bgra, Rect)> {
        let w = self
            .window(window_id)?
            .ok_or_else(|| PlatformError::not_found("gone"))?;
        Ok((gray(w.bounds.w, w.bounds.h), w.bounds))
    }
    fn windows(&self) -> aeris_platform::desktop::Result<Vec<WindowInfo>> {
        Ok(vec![notepad(), secret()])
    }
    fn foreground(&self) -> aeris_platform::desktop::Result<Option<WindowInfo>> {
        if self.foreground_fails.load(Ordering::SeqCst) {
            return Err(PlatformError::os("the foreground window cannot be read"));
        }
        Ok(Some(notepad()))
    }
    fn window(&self, window_id: &str) -> aeris_platform::desktop::Result<Option<WindowInfo>> {
        Ok(self
            .windows()?
            .into_iter()
            .find(|w| w.window_id == window_id))
    }
    fn window_at(&self, p: Point) -> aeris_platform::desktop::Result<Option<WindowInfo>> {
        Ok(self.windows()?.into_iter().find(|w| w.bounds.contains(p)))
    }
    fn activate(&self, window_id: &str) -> aeris_platform::desktop::Result<()> {
        self.record(format!("activate {window_id}"));
        Ok(())
    }
    fn window_command(
        &self,
        window_id: &str,
        command: WindowCommand,
    ) -> aeris_platform::desktop::Result<()> {
        self.record(format!("window {window_id} {command:?}"));
        Ok(())
    }
    fn cursor(&self) -> aeris_platform::desktop::Result<Point> {
        Ok(*self.cursor.lock().unwrap())
    }
    fn snapshot(
        &self,
        _: Option<&str>,
        _: TreeLimits,
    ) -> aeris_platform::desktop::Result<ElementSnapshot> {
        Ok(ElementSnapshot {
            snapshot_id: "s5".into(),
            captured_ms: 1.0,
            window: Some(notepad()),
            elements: elements(),
            truncated: false,
            hidden_password_fields: Some(1),
        })
    }
    fn probe(&self, _: &str, element_id: &str) -> aeris_platform::desktop::Result<ElementProbe> {
        let e = elements()
            .into_iter()
            .find(|e| e.id == element_id)
            .ok_or_else(|| PlatformError::not_found("no element"))?;
        Ok(ElementProbe {
            role: e.role,
            name: e.name,
            automation_id: None,
            rect: e.rect,
            enabled: true,
            password: e.password == Some(true),
            offscreen: false,
            window_id: Some("w100".into()),
        })
    }
    fn focused(&self) -> aeris_platform::desktop::Result<Option<ElementProbe>> {
        match *self.focus.lock().unwrap() {
            FakeFocus::Name => self.probe("s5", "e2").map(Some),
            FakeFocus::Password => self.probe("s5", "e3").map(Some),
            FakeFocus::Unreadable => Err(PlatformError::os("the focused element cannot be read")),
        }
    }
    fn element_op(
        &self,
        _: &str,
        element_id: &str,
        op: ElementOp<'_>,
    ) -> aeris_platform::desktop::Result<ActVia> {
        self.record(format!("op {element_id} {op:?}"));
        Ok(match op {
            ElementOp::Invoke => ActVia::UiaInvoke,
            ElementOp::SetValue(_) | ElementOp::TypeText(_) => ActVia::UiaValue,
            _ => ActVia::UiaFocus,
        })
    }
    fn move_pointer(&self, p: Point) -> aeris_platform::desktop::Result<()> {
        *self.cursor.lock().unwrap() = p;
        self.record(format!("move {},{}", p.x, p.y));
        Ok(())
    }
    fn button(&self, button: MouseButton, down: bool) -> aeris_platform::desktop::Result<()> {
        let name = format!("mouse_{button:?}").to_lowercase();
        let mut held = self.held.lock().unwrap();
        if down {
            held.push(name.clone());
        } else {
            held.retain(|h| *h != name);
        }
        drop(held);
        self.record(format!("{name} {}", if down { "down" } else { "up" }));
        Ok(())
    }
    fn wheel(
        &self,
        direction: ScrollDirection,
        clicks: u32,
    ) -> aeris_platform::desktop::Result<()> {
        self.record(format!("wheel {direction:?} {clicks}"));
        Ok(())
    }
    fn key(&self, combo: &KeyCombo) -> aeris_platform::desktop::Result<()> {
        self.record(format!("key {combo}"));
        Ok(())
    }
    fn type_text(&self, text: &str) -> aeris_platform::desktop::Result<()> {
        self.record(format!("type {text}"));
        Ok(())
    }
    fn release_all(&self) -> Vec<String> {
        std::mem::take(&mut *self.held.lock().unwrap())
    }
    fn open_app(&self, name: &str) -> aeris_platform::desktop::Result<Option<u32>> {
        self.record(format!("open {name}"));
        Ok(Some(4242))
    }
    fn open_url(&self, url: &str) -> aeris_platform::desktop::Result<()> {
        self.record(format!("url {url}"));
        Ok(())
    }
    fn set_event_sink(&self, sink: EventSink) {
        *self.sink.lock().unwrap() = Some(sink);
    }
    fn register_hotkeys(&self, hotkeys: &[(u32, KeyCombo)]) -> Vec<(u32, PlatformError)> {
        for (id, combo) in hotkeys {
            self.record(format!("hotkey {id} {combo}"));
        }
        *self.hotkeys.lock().unwrap() = hotkeys.iter().map(|(id, _)| *id).collect();
        Vec::new()
    }
    fn arm_input_monitor(&self, armed: bool) -> aeris_platform::desktop::Result<()> {
        self.armed.store(armed, Ordering::SeqCst);
        self.record(format!("monitor {armed}"));
        Ok(())
    }
    fn exclude_from_capture(&self, _: isize) -> aeris_platform::desktop::Result<()> {
        Ok(())
    }
    fn speak(
        &self,
        text: &str,
        _: Option<&str>,
        _: Option<&str>,
        _: Option<f64>,
    ) -> aeris_platform::desktop::Result<()> {
        self.record(format!("speak {text}"));
        Ok(())
    }
    fn stop_speaking(&self) {
        self.record("stop speaking");
    }
    fn microphones(&self) -> aeris_platform::desktop::Result<Vec<AudioDevice>> {
        if !self.mic.available.load(Ordering::SeqCst) {
            return Err(PlatformError::unsupported("no microphone support"));
        }
        Ok(vec![AudioDevice {
            id: "mic-a".into(),
            name: "Test microphone".into(),
            default: true,
        }])
    }
    fn open_microphone(
        &self,
        device_id: Option<&str>,
        sample_rate: u32,
        mut sink: MicSink,
    ) -> aeris_platform::desktop::Result<Box<dyn MicStream>> {
        if !self.mic.available.load(Ordering::SeqCst) {
            return Err(PlatformError::unsupported("no microphone support"));
        }
        self.record(format!(
            "mic open {} {sample_rate}",
            device_id.unwrap_or("default")
        ));
        let stop = Arc::new(AtomicBool::new(false));
        let (flag, live, unplug) = (
            Arc::clone(&stop),
            Arc::clone(&self.mic.live),
            Arc::clone(&self.mic.unplug),
        );
        live.store(true, Ordering::SeqCst);
        let thread = std::thread::spawn(move || {
            let packet = (sample_rate / 100) as usize;
            let step = 440.0 * std::f64::consts::TAU / f64::from(sample_rate);
            let mut phase = 0.0f64;
            while !flag.load(Ordering::SeqCst) {
                if unplug.swap(false, Ordering::SeqCst) {
                    sink(MicEvent::Ended("the test microphone was unplugged"));
                    break;
                }
                let samples: Vec<i16> = (0..packet)
                    .map(|_| {
                        phase += step;
                        (phase.sin() * 8000.0) as i16
                    })
                    .collect();
                sink(MicEvent::Audio(&samples));
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            live.store(false, Ordering::SeqCst);
        });
        Ok(Box::new(FakeMicStream {
            stop,
            thread: Some(thread),
        }))
    }
    fn speakers(&self) -> aeris_platform::desktop::Result<Vec<AudioDevice>> {
        if !self.speaker.available.load(Ordering::SeqCst) {
            return Err(PlatformError::unsupported("no speaker support"));
        }
        Ok(vec![AudioDevice {
            id: "spk-a".into(),
            name: "Test speaker".into(),
            default: true,
        }])
    }
    fn open_speaker(
        &self,
        device_id: Option<&str>,
        sample_rate: u32,
    ) -> aeris_platform::desktop::Result<Box<dyn SpeakerStream>> {
        let speaker = &self.speaker;
        if !speaker.available.load(Ordering::SeqCst) {
            return Err(PlatformError::unsupported("no speaker support"));
        }
        if speaker.unplugged.load(Ordering::SeqCst) {
            return Err(PlatformError::not_found("no speaker is connected"));
        }
        speaker.open_calls.fetch_add(1, Ordering::SeqCst);
        let delay = speaker.open_delay_ms.load(Ordering::SeqCst);
        if delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
        speaker.events.lock().unwrap().push(format!(
            "open {} {sample_rate}",
            device_id.unwrap_or("default")
        ));
        speaker.open.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(FakeSpeakerStream {
            played: Arc::clone(&speaker.played),
            events: Arc::clone(&speaker.events),
            open: Arc::clone(&speaker.open),
            holding: Arc::clone(&speaker.holding),
            unplugged: Arc::clone(&speaker.unplugged),
        }))
    }
}

// ---------------------------------------------------------------------------------- UI
#[derive(Default)]
pub struct Ui {
    pub notes: Mutex<Vec<(String, Value)>>,
    pub statuses: Mutex<Vec<HostStatus>>,
    /// None: the person never answers.
    pub confirm_answer: Mutex<Option<bool>>,
    pub confirms: Mutex<Vec<UiConfirmParams>>,
    pub control_requests: Mutex<Vec<UiRequestControlParams>>,
}

impl Ui {
    pub fn noted(&self, method: &str) -> Vec<Value> {
        self.notes
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == method)
            .map(|(_, p)| p.clone())
            .collect()
    }

    pub fn last_status(&self) -> Option<HostStatus> {
        self.statuses.lock().unwrap().last().cloned()
    }
}

impl UiBridge for Ui {
    fn notify(&self, method: &str, params: &Value) {
        self.notes
            .lock()
            .unwrap()
            .push((method.into(), params.clone()));
    }
    fn confirm(&self, params: UiConfirmParams) -> UiFuture<UiConfirmResult> {
        self.confirms.lock().unwrap().push(params);
        match *self.confirm_answer.lock().unwrap() {
            Some(approved) => Box::pin(async move {
                UiConfirmResult {
                    approved,
                    by: ConfirmBy::User,
                }
            }),
            None => Box::pin(std::future::pending()),
        }
    }
    fn request_control(&self, params: UiRequestControlParams) -> UiFuture<UiRequestControlResult> {
        self.control_requests.lock().unwrap().push(params);
        Box::pin(async { UiRequestControlResult { granted: true } })
    }
    fn host_status(&self, status: &HostStatus) {
        self.statuses.lock().unwrap().push(status.clone());
    }
}
