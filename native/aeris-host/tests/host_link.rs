//! The host against a scripted engine (real WebSocket, real mutual HMAC) and a fake desktop:
//! handshake, privacy settings, perception, the executor's guards, Control grants, stop,
//! takeover, confirmations and task lifecycle. No real input reaches the OS.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)] // a panic is the failure report

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use aeris_host::{
    AttachTo, CaptureTarget, Consent, EngineState, HostConfig, HostError, HostHandle,
};
use aeris_platform::DesktopEvent;
use aeris_platform::audio::pcm_s16le;
use aeris_protocol::rpc::{Incoming, RpcError};
use aeris_protocol::{auth, media, rpc};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use common::{FakeDesktop, GRAY, Ui};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const NONCE: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
/// Speech in the speaker test: 24 kHz, sent in 100 ms frames like the engine does.
const SPEECH_RATE: u32 = 24_000;
const SPEECH_CHUNK: usize = 2_400;

// ---------------------------------------------------------------------------------- engine
/// A request the host sent to the engine, and how many media frames had arrived before it.
struct HostRequest {
    method: String,
    params: Value,
    frames_before: usize,
}

struct Engine {
    ws: WebSocketStream<TcpStream>,
    next_id: u64,
    notes: Vec<(String, Value)>,
    frames: Vec<(Value, Vec<u8>)>,
    caps: Vec<String>,
    requests: Vec<HostRequest>,
    streams: u32,
}

impl Engine {
    async fn accept(listener: &TcpListener, engine_proof: Option<String>) -> Self {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let challenge = rpc::notification(
            "auth.challenge",
            &json!({"nonce": NONCE, "engine_version": "test", "protocol": {"min": 1, "max": 1}}),
        );
        ws.send(Message::text(challenge)).await.unwrap();
        let hello = match ws.next().await {
            Some(Ok(Message::Text(text))) => Incoming::parse(text.as_str()).unwrap(),
            other => panic!("expected hello, got {other:?}"),
        };
        let Incoming::Request { id, method, params } = hello else {
            panic!("hello must be a request");
        };
        assert_eq!(method, "session.hello");
        assert_eq!(params["role"], "host");
        assert_eq!(params["proof"], auth::client_proof(TOKEN, "host", NONCE));
        let caps: Vec<String> = params["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        assert!(caps.iter().any(|c| c == "capture") && caps.iter().any(|c| c == "confirm"));
        let proof = engine_proof.unwrap_or_else(|| auth::engine_proof(TOKEN, "host", NONCE));
        let result = json!({"session_id": "s1", "engine_version": "test", "proof": proof, "capabilities": []});
        ws.send(Message::text(rpc::response(&id, &Ok(result))))
            .await
            .unwrap();
        Self {
            ws,
            next_id: 100,
            notes: Vec::new(),
            frames: Vec::new(),
            caps,
            requests: Vec::new(),
            streams: 0,
        }
    }

    fn advertises(&self, capability: &str) -> bool {
        self.caps.iter().any(|c| c == capability)
    }

    /// Handle one message from the host; returns a response if it was one.
    async fn pump(&mut self) -> Option<(Value, Result<Value, RpcError>)> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        self.pump_until(deadline)
            .await
            .expect("the host went quiet")
    }

    /// Like `pump`, but `None` when nothing arrived before the deadline. Only the wait for a
    /// message is cut short: a request that arrived is always answered.
    async fn pump_until(
        &mut self,
        deadline: tokio::time::Instant,
    ) -> Option<Option<(Value, Result<Value, RpcError>)>> {
        let msg = tokio::time::timeout_at(deadline, self.ws.next())
            .await
            .ok()?
            .expect("the host closed the link")
            .unwrap();
        Some(self.handle(msg).await)
    }

    async fn handle(&mut self, msg: Message) -> Option<(Value, Result<Value, RpcError>)> {
        match msg {
            Message::Text(text) => match Incoming::parse(text.as_str()).unwrap() {
                Incoming::Response { id, result } => return Some((id, result)),
                Incoming::Request { id, method, params } => {
                    let answer = match method.as_str() {
                        "settings.get" => json!({"privacy": {"excluded_apps": ["secret.exe"]}}),
                        "voice.start" => {
                            self.streams += 1;
                            json!({"stream_id": format!("mic_{}", self.streams)})
                        }
                        _ => json!({"ok": true}),
                    };
                    self.requests.push(HostRequest {
                        method,
                        params,
                        frames_before: self.frames.len(),
                    });
                    self.ws
                        .send(Message::text(rpc::response(&id, &Ok(answer))))
                        .await
                        .unwrap();
                }
                Incoming::Notification { method, params } => self.notes.push((method, params)),
            },
            Message::Binary(bytes) => {
                let frame = media::decode::<Value>(&bytes).unwrap();
                self.frames.push((frame.header, frame.payload.to_vec()));
            }
            _ => {}
        }
        None
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.next_id += 1;
        let id = self.next_id;
        self.ws
            .send(Message::text(rpc::request(id, method, &params)))
            .await
            .unwrap();
        loop {
            if let Some((rid, result)) = self.pump().await
                && rid == json!(id)
            {
                return result;
            }
        }
    }

    async fn notify(&mut self, method: &str, params: Value) {
        self.ws
            .send(Message::text(rpc::notification(method, &params)))
            .await
            .unwrap();
    }

    /// The next request the host sent with this method (already answered).
    async fn wait_request(&mut self, method: &str) -> HostRequest {
        loop {
            if let Some(i) = self.requests.iter().position(|r| r.method == method) {
                return self.requests.remove(i);
            }
            self.pump().await;
        }
    }

    /// Keep reading until at least `n` media frames arrived.
    async fn wait_frames(&mut self, n: usize) {
        while self.frames.len() < n {
            self.pump().await;
        }
    }

    /// Read whatever arrives during `ms` milliseconds.
    async fn drain_for(&mut self, ms: u64) {
        let until = tokio::time::Instant::now() + Duration::from_millis(ms);
        while self.pump_until(until).await.is_some() {}
    }

    async fn wait_note(&mut self, method: &str) -> Value {
        loop {
            if let Some(i) = self.notes.iter().position(|(m, _)| m == method) {
                return self.notes.remove(i).1;
            }
            self.pump().await;
        }
    }

    /// Stream speech to the host as one audio_out frame.
    async fn send_speech(&mut self, header: Value, samples: &[i16]) {
        let bytes =
            media::encode(media::MediaKind::AudioOut, &header, &pcm_s16le(samples)).unwrap();
        self.ws.send(Message::binary(bytes)).await.unwrap();
    }

    async fn speak(&mut self, stream_id: &str, seq: u64, samples: &[i16], last: bool) {
        let header = json!({
            "stream_id": stream_id, "seq": seq, "sample_rate": SPEECH_RATE,
            "channels": 1, "encoding": "pcm_s16le", "last": last
        });
        self.send_speech(header, samples).await;
    }

    /// Keep answering the host until `check` holds (five seconds at most).
    async fn until(&mut self, what: &str, check: impl Fn() -> bool) {
        for _ in 0..250 {
            if check() {
                return;
            }
            self.drain_for(20).await;
        }
        panic!("timed out waiting until {what}");
    }

    async fn act(&mut self, task: &str, mode: &str, action: Value, guard: Option<Value>) -> Value {
        let mut params =
            json!({"action_id": "a1", "task_id": task, "mode": mode, "action": action});
        if let Some(guard) = guard {
            params["guard"] = guard;
        }
        self.request("act.execute", params).await.unwrap()
    }
}

struct Setup {
    engine: Engine,
    host: HostHandle,
    desktop: Arc<FakeDesktop>,
    ui: Arc<Ui>,
    /// Where the host reconnects when the scripted engine drops its link.
    listener: TcpListener,
}

async fn setup(consent: bool) -> Setup {
    setup_with(consent, false, false).await
}

/// `mic`: the fake desktop can record, so the host advertises audio input. `speaker`: it can
/// play, so the host advertises audio output.
async fn setup_with(consent: bool, mic: bool, speaker: bool) -> Setup {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let desktop = Arc::new(FakeDesktop::default());
    desktop.mic.available.store(mic, Ordering::SeqCst);
    desktop.speaker.available.store(speaker, Ordering::SeqCst);
    let ui = Arc::new(Ui::default());
    let config = HostConfig {
        attach: Some(AttachTo {
            port,
            host_token: TOKEN.into(),
        }),
        consent: Consent {
            screen: consent,
            microphone: false,
        },
        capture_target: CaptureTarget::Auto,
        ..Default::default()
    };
    let host = aeris_host::start_with_desktop(config, ui.clone(), desktop.clone()).unwrap();
    let mut engine = Engine::accept(&listener, None).await;
    assert_eq!(
        engine.advertises("audio.in"),
        mic,
        "audio input is advertised exactly when the adapter can record"
    );
    assert_eq!(
        engine.advertises("audio.out"),
        speaker,
        "audio output is advertised exactly when the adapter can play"
    );
    let state = engine.wait_note("host.state").await;
    if consent {
        assert_eq!(state["foreground"]["window_id"], "w100");
    } else {
        assert_eq!(
            state["foreground"],
            Value::Null,
            "no foreground details without consent"
        );
    }
    Setup {
        engine,
        host,
        desktop,
        ui,
        listener,
    }
}

fn status(result: &Value) -> (&str, &str) {
    (
        result["status"].as_str().unwrap_or(""),
        result["error"]["code"].as_str().unwrap_or(""),
    )
}

async fn grant(engine: &mut Engine, task: &str) {
    let granted = engine
        .request(
            "ui.request_control",
            json!({"task_id": task, "reason": "test"}),
        )
        .await
        .unwrap();
    assert_eq!(granted, json!({"granted": true}));
}

// ---------------------------------------------------------------------------------- tests
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn perception_respects_consent_and_excluded_apps() {
    let mut s = setup(true).await;
    // The host asked for the privacy settings on connect; secret.exe is now excluded.
    let apps = s.engine.request("apps.list", json!({})).await.unwrap();
    let ids: Vec<&str> = apps["windows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w["window_id"].as_str())
        .collect();
    assert_eq!(ids, ["w100"]);

    let reply = s
        .engine
        .request("observe.frame", json!({"max_edge": 960, "format": "png"}))
        .await
        .unwrap();
    let frame_id = reply["frame_id"].as_str().unwrap().to_string();
    while s.engine.frames.is_empty() {
        s.engine.pump().await;
    }
    let (header, payload) = s.engine.frames.remove(0);
    assert_eq!(header["frame_id"], frame_id.as_str());
    assert_eq!(
        header["region"],
        json!({"x": 0.0, "y": 0.0, "w": 1920.0, "h": 1080.0})
    );
    assert_eq!(
        (header["width"].as_u64(), header["height"].as_u64()),
        (Some(960), Some(540))
    );
    let img = image::load_from_memory(&payload).unwrap().to_rgb8();
    // secret.exe (1000,100 400x300 physical) is painted over; the rest is the real gray.
    assert_eq!(img.get_pixel(600, 125).0, [48, 48, 48]);
    assert_eq!(img.get_pixel(100, 300).0, [GRAY, GRAY, GRAY]);

    let snap = s
        .engine
        .request("observe.elements", json!({}))
        .await
        .unwrap();
    assert_eq!(snap["snapshot_id"], "s5");
    assert_eq!(snap["elements"].as_array().map(Vec::len), Some(3));
    let hidden = s
        .engine
        .request("observe.elements", json!({"window_id": "w200"}))
        .await
        .unwrap();
    assert_eq!(hidden["elements"], json!([]));
    assert!(
        hidden["window"].get("title").is_none(),
        "excluded app titles stay private"
    );

    let settled = s
        .engine
        .request(
            "observe.settle",
            json!({"since_ms": 1.0, "timeout_ms": 1000, "quiet_ms": 100}),
        )
        .await
        .unwrap();
    assert_eq!(
        (settled["settled"].as_bool(), settled["changed"].as_bool()),
        (Some(true), Some(false))
    );
    assert!(
        s.ui.last_status().is_some_and(|st| st.capture_active),
        "the UI must show capture activity"
    );

    // Consent revoked: nothing more is read.
    s.host.set_consent(false, false);
    let refused = s
        .engine
        .request("observe.frame", json!({}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, aeris_protocol::rpc::FORBIDDEN);
    let refused = s.engine.request("apps.list", json!({})).await.unwrap_err();
    assert_eq!(refused.code, aeris_protocol::rpc::FORBIDDEN);
    s.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_executor_applies_modes_grants_and_guards() {
    let mut s = setup(true).await;
    s.engine
        .request("observe.elements", json!({}))
        .await
        .unwrap();
    s.engine.request("observe.frame", json!({})).await.unwrap();
    let click_e1 = json!({"op": "click", "target": {"element": "e1", "snapshot": "s5"}});
    let point = json!({"op": "click", "target": {"point": {"x": 0.2, "y": 0.5}, "frame": "f1"}});

    let r = s.engine.act("t1", "guide", click_e1.clone(), None).await;
    assert_eq!(status(&r), ("refused", "mode_forbidden"));
    let r = s.engine.act("t1", "background", point.clone(), None).await;
    assert_eq!(status(&r), ("needs_control", "mode_forbidden"));
    // A plain click on an invokable element works in the background through accessibility.
    let r = s
        .engine
        .act("t1", "background", click_e1.clone(), None)
        .await;
    assert_eq!(
        (r["status"].as_str(), r["via"].as_str()),
        (Some("ok"), Some("uia_invoke"))
    );
    let r = s
        .engine
        .act(
            "t1",
            "background",
            json!({"op": "set_value", "target": {"element": "e3", "snapshot": "s5"}, "text": "x"}),
            None,
        )
        .await;
    assert_eq!(status(&r), ("refused", "password_field"));
    let r = s
        .engine
        .act(
            "t1",
            "background",
            json!({"op": "set_value", "target": {"element": "e9", "snapshot": "s5"}, "text": "x"}),
            None,
        )
        .await;
    assert_eq!(status(&r), ("stale", "stale_target"));
    let r = s
        .engine
        .act(
            "t1",
            "background",
            json!({"op": "open_app", "name": "Secret"}),
            None,
        )
        .await;
    assert_eq!(status(&r), ("refused", "excluded_app"));

    let r = s.engine.act("t1", "control", point.clone(), None).await;
    assert_eq!(status(&r), ("refused", "control_not_authorized"));
    grant(&mut s.engine, "t1").await;
    assert!(
        s.desktop.armed.load(Ordering::SeqCst),
        "Control mode arms the takeover monitor"
    );
    let r = s
        .engine
        .act(
            "t1",
            "control",
            point.clone(),
            Some(json!({"allowed_processes": ["notepad.exe"]})),
        )
        .await;
    assert_eq!(status(&r).0, "ok", "{r}");
    let log = s.desktop.entries();
    let tail: Vec<&str> = log.iter().rev().take(3).map(String::as_str).collect();
    assert_eq!(tail, ["mouse_left up", "mouse_left down", "move 384,540"]);

    let r = s
        .engine
        .act(
            "t1",
            "control",
            point.clone(),
            Some(json!({"allowed_processes": ["calc.exe"]})),
        )
        .await;
    assert_eq!(status(&r), ("refused", "off_target"));
    let r = s
        .engine
        .act(
            "t1",
            "control",
            json!({"op": "key", "keys": "ctrl+alt+delete"}),
            None,
        )
        .await;
    assert_eq!(status(&r), ("refused", "invalid_action"));
    let r = s
        .engine
        .act(
            "t1",
            "control",
            json!({"op": "type", "text": "hola ñ"}),
            None,
        )
        .await;
    assert_eq!(status(&r).0, "ok", "{r}");
    assert!(s.desktop.entries().contains(&"type hola ñ".to_string()));
    // Another task does not inherit the grant.
    let r = s.engine.act("t2", "control", point, None).await;
    assert_eq!(status(&r), ("refused", "control_not_authorized"));

    // The task ends: its grant and the monitor go away.
    s.engine.notify("task.updated", json!({"task_id": "t1", "text": "x", "mode": "control", "state": "completed", "steps": 1, "created_ms": 1, "updated_ms": 2})).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!s.desktop.armed.load(Ordering::SeqCst));
    assert_eq!(s.host.status().control_task_id, None);
    assert!(
        !s.ui.noted("task.updated").is_empty(),
        "task updates reach the UI"
    );
    s.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_and_takeover_interrupt_the_task() {
    let mut s = setup(true).await;
    s.engine.request("observe.frame", json!({})).await.unwrap();
    let point = json!({"op": "click", "target": {"point": {"x": 0.2, "y": 0.5}, "frame": "f1"}});
    grant(&mut s.engine, "t1").await;

    // The user takes the mouse back: the task pauses, Aeris actions are refused.
    s.desktop.emit(DesktopEvent::UserInput { keyboard: false });
    let interrupt = s.engine.wait_note("user.interrupt").await;
    assert_eq!(interrupt["kind"], "takeover");
    let r = s.engine.act("t1", "control", point.clone(), None).await;
    assert_eq!(status(&r), ("failed", "user_interrupted"));
    assert_eq!(s.host.status().paused_task_id.as_deref(), Some("t1"));

    // A person resumes from the UI (the host forwards task.resume to the engine).
    let host = Arc::new(s.host);
    let caller = Arc::clone(&host);
    let call =
        tokio::spawn(async move { caller.call("task.resume", json!({"task_id": "t1"})).await });
    while !call.is_finished() {
        tokio::select! {
            _ = s.engine.pump() => {}
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
    }
    assert_eq!(call.await.unwrap().unwrap(), json!({"ok": true}));
    let r = s.engine.act("t1", "control", point.clone(), None).await;
    assert_eq!(status(&r).0, "ok", "{r}");

    // Emergency stop from the UI: engine told, input released, grant revoked, task latched.
    host.emergency_stop();
    let interrupt = s.engine.wait_note("user.interrupt").await;
    assert_eq!(interrupt["kind"], "stop_hotkey");
    let r = s.engine.act("t1", "control", point.clone(), None).await;
    assert_eq!(status(&r), ("failed", "emergency_stopped"));
    let st = host.status();
    assert_eq!(st.control_task_id, None);
    assert_eq!(
        st.last_interrupt.map(|i| i.kind),
        Some("stop_button".to_string())
    );
    assert!(!s.desktop.armed.load(Ordering::SeqCst));
    assert!(s.desktop.entries().contains(&"stop speaking".to_string()));

    // Escape twice (physical) also stops.
    s.desktop.emit(DesktopEvent::EscapeTwice);
    let interrupt = s.engine.wait_note("user.interrupt").await;
    assert_eq!(interrupt["kind"], "escape");

    // The UI may not call control-only methods.
    let err = host.call("action.execute", json!({})).await.unwrap_err();
    assert_eq!(err.bridge_code(), "forbidden_method");
    let err = host
        .call("voice.start", json!({"mode": "push_to_talk"}))
        .await
        .unwrap_err();
    assert_eq!(err.rpc_code(), Some(aeris_protocol::rpc::FORBIDDEN));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn confirmations_time_out_and_stop_and_need_a_person() {
    let mut s = setup(true).await;
    let ask = |id: &str, task: &str, timeout: u32| {
        json!({"confirm_id": id, "task_id": task, "title": "Send", "summary": "Send the message",
               "risk": "high", "timeout_s": timeout})
    };
    let r = s
        .engine
        .request("ui.confirm", ask("c1", "t1", 1))
        .await
        .unwrap();
    assert_eq!(r, json!({"approved": false, "by": "timeout"}));
    let dismissed = s.ui.noted("ui.dismiss");
    assert_eq!(
        dismissed.last().map(|d| d["confirm_id"].clone()),
        Some(json!("c1"))
    );

    *s.ui.confirm_answer.lock().unwrap() = Some(true);
    let r = s
        .engine
        .request("ui.confirm", ask("c2", "t1", 30))
        .await
        .unwrap();
    assert_eq!(r, json!({"approved": true, "by": "user"}));

    // A question for a stopped task ends as stopped.
    *s.ui.confirm_answer.lock().unwrap() = None;
    let next = s.engine.request("ui.confirm", ask("c3", "t1", 30));
    let stop = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        s.host.emergency_stop();
    };
    let (r, ()) = tokio::join!(next, stop);
    assert_eq!(r.unwrap(), json!({"approved": false, "by": "stopped"}));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_impostor_engine_is_rejected() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let ui = Arc::new(Ui::default());
    let config = HostConfig {
        attach: Some(AttachTo {
            port,
            host_token: TOKEN.into(),
        }),
        ..Default::default()
    };
    let host = aeris_host::start_with_desktop(config, ui.clone(), Arc::new(FakeDesktop::default()))
        .unwrap();
    let wrong = auth::engine_proof(
        "1111111111111111111111111111111111111111111111111111111111111111",
        "host",
        NONCE,
    );
    let _engine = Engine::accept(&listener, Some(wrong)).await;
    let mut rejected = false;
    for _ in 0..50 {
        let st = host.status();
        if st.engine.state == EngineState::Reconnecting
            && st
                .engine
                .message
                .as_deref()
                .is_some_and(|m| m.contains("could not prove"))
        {
            rejected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(rejected, "{:?}", host.status());
    host.shutdown().await;
}

/// Start a UI call to the host; the engine side keeps reading while it runs.
fn spawn_call(
    host: &Arc<HostHandle>,
    method: &'static str,
    params: Value,
) -> tokio::task::JoinHandle<Result<Value, HostError>> {
    let host = Arc::clone(host);
    tokio::spawn(async move { host.call(method, params).await })
}

/// voice.start from the UI, answered by the scripted engine; returns the stream id.
async fn start_voice(engine: &mut Engine, host: &Arc<HostHandle>) -> String {
    let call = spawn_call(host, "voice.start", json!({"mode": "push_to_talk"}));
    let request = engine.wait_request("voice.start").await;
    assert_eq!(
        request.params["sample_rate"], 16000,
        "the host names the rate it records at"
    );
    let started = call.await.unwrap().unwrap();
    assert!(
        host.status().mic_active,
        "the indicator is on while the microphone records"
    );
    started["stream_id"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_microphone_follows_consent_stops_and_the_device() {
    let Setup {
        mut engine,
        host,
        desktop,
        ui,
        ..
    } = setup_with(true, true, false).await;
    let host = Arc::new(host);
    let opened = || {
        desktop
            .entries()
            .iter()
            .filter(|e| e.starts_with("mic open"))
            .count()
    };

    // Without the user's consent nothing opens and the engine is not asked.
    let refused = host
        .call("voice.start", json!({"mode": "push_to_talk"}))
        .await;
    assert_eq!(
        refused.err().and_then(|e| e.rpc_code()),
        Some(rpc::FORBIDDEN)
    );
    assert_eq!(opened(), 0);
    assert!(engine.requests.iter().all(|r| r.method != "voice.start"));

    // With consent: the engine names the stream, then the default microphone opens at 16 kHz.
    host.set_consent(true, true);
    assert_eq!(start_voice(&mut engine, &host).await, "mic_1");
    assert!(
        desktop
            .entries()
            .contains(&"mic open default 16000".to_string())
    );
    loop {
        let state = engine.wait_note("host.state").await;
        if state.get("mic_active") == Some(&json!(true)) {
            break;
        }
    }

    // Audio arrives as numbered 20 ms frames of 16 kHz mono pcm_s16le.
    engine.wait_frames(10).await;

    // voice.stop: the device closes, every captured frame reaches the engine, then the stop.
    let call = spawn_call(&host, "voice.stop", json!({"stream_id": "mic_1"}));
    let stop = engine.wait_request("voice.stop").await;
    assert!(
        !desktop.mic.live.load(Ordering::SeqCst),
        "the device closed before the engine heard the end"
    );
    assert_eq!(stop.params, json!({"stream_id": "mic_1"}));
    assert_eq!(call.await.unwrap().unwrap(), json!({"ok": true}));
    assert!(!host.status().mic_active);
    engine.drain_for(200).await;
    let sent = stop.frames_before;
    assert!(sent >= 10);
    assert_eq!(engine.frames.len(), sent, "no audio after the stream ended");
    for (i, (header, payload)) in engine.frames.iter().enumerate() {
        assert_eq!(header["stream_id"], "mic_1");
        assert_eq!(header["seq"], json!(i), "frames are numbered without gaps");
        assert_eq!(header["sample_rate"], 16000);
        assert_eq!(header["channels"], 1);
        assert_eq!(header["encoding"], "pcm_s16le");
        assert_eq!(payload.len(), 640, "20 ms of 16-bit mono at 16 kHz");
        let level = header["level_db"].as_f64().unwrap();
        assert!(
            (-16.5..=-14.0).contains(&level),
            "a tone of amplitude 8000 is about -15.3 dBFS, got {level}"
        );
    }

    // The emergency stop closes the microphone and the engine discards the utterance.
    assert_eq!(start_voice(&mut engine, &host).await, "mic_2");
    engine.wait_frames(sent + 3).await;
    host.emergency_stop();
    let stop = engine.wait_request("voice.stop").await;
    assert_eq!(stop.params, json!({"stream_id": "mic_2", "cancel": true}));
    assert!(!desktop.mic.live.load(Ordering::SeqCst));
    assert!(!host.status().mic_active);

    // Withdrawing consent closes it as well.
    assert_eq!(start_voice(&mut engine, &host).await, "mic_3");
    host.set_consent(true, false);
    let stop = engine.wait_request("voice.stop").await;
    assert_eq!(stop.params, json!({"stream_id": "mic_3", "cancel": true}));
    assert!(!desktop.mic.live.load(Ordering::SeqCst));
    assert!(!host.status().mic_active);

    // The device goes away: the stream ends, what was said is kept, and the user is told.
    host.set_consent(true, true);
    assert_eq!(start_voice(&mut engine, &host).await, "mic_4");
    desktop.mic.unplug.store(true, Ordering::SeqCst);
    let stop = engine.wait_request("voice.stop").await;
    assert_eq!(stop.params, json!({"stream_id": "mic_4", "cancel": false}));
    assert!(!host.status().mic_active);
    let warnings = ui.noted("host.warning");
    assert!(
        warnings
            .iter()
            .any(|w| w["code"] == "microphone_lost" && w["message"].as_str().is_some()),
        "{warnings:?}"
    );
    assert_eq!(opened(), 4, "one device open per stream");
}

/// 100 ms of distinct samples for frame `seq`, so order and loss show in the played audio.
fn speech(seq: u64) -> Vec<i16> {
    (0..SPEECH_CHUNK)
        .map(|i| (seq as i16) * 100 + (i % 50) as i16)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engine_speech_plays_in_order_and_stops_when_told() {
    let Setup {
        mut engine,
        host,
        desktop,
        ui,
        ..
    } = setup_with(true, false, true).await;
    let speaker = &desktop.speaker;

    // A whole reply plays in order, and the device closes once it has played out.
    speaker.holding.store(true, Ordering::SeqCst);
    let mut expected = Vec::new();
    for seq in 0..5 {
        expected.extend(speech(seq));
        engine.speak("tts_1", seq, &speech(seq), seq == 4).await;
    }
    engine
        .until("the reply is queued", || {
            speaker.samples().len() == expected.len()
        })
        .await;
    assert_eq!(speaker.samples(), expected, "every sample, in order");
    engine.drain_for(150).await;
    assert_eq!(
        speaker.open_now(),
        1,
        "stays open while the device still holds audio"
    );
    speaker.holding.store(false, Ordering::SeqCst);
    engine
        .until("it closes after playing out", || speaker.open_now() == 0)
        .await;
    assert_eq!(speaker.events(), ["open default 24000", "close"]);

    // audio.stop cuts at once, and late frames of that stream are ignored. The chosen device is
    // used from the next stream on.
    speaker.holding.store(true, Ordering::SeqCst);
    host.set_speaker(Some("spk-a".into()));
    engine.speak("tts_2", 0, &speech(0), false).await;
    engine
        .until("tts_2 plays", || speaker.open_now() == 1)
        .await;
    engine
        .notify("audio.stop", json!({"stream_id": "tts_2"}))
        .await;
    engine
        .until("audio.stop closes it", || speaker.open_now() == 0)
        .await;
    let played = speaker.samples().len();
    engine.speak("tts_2", 1, &speech(1), true).await;
    engine.drain_for(200).await;
    assert_eq!(
        speaker.samples().len(),
        played,
        "late frames of a stopped stream are ignored"
    );
    assert_eq!(speaker.events()[2..], ["open spk-a 24000", "close"]);

    // Newer speech cuts the stream before it.
    engine.speak("tts_3", 0, &speech(0), false).await;
    engine
        .until("tts_3 plays", || speaker.open_now() == 1)
        .await;
    engine.speak("tts_4", 0, &speech(0), false).await;
    engine
        .until("tts_4 replaces it", || speaker.events().len() == 7)
        .await;
    assert_eq!(
        speaker.events()[4..],
        ["open spk-a 24000", "close", "open spk-a 24000"]
    );
    assert_eq!(speaker.open_now(), 1, "one stream at a time");

    // The emergency stop cuts whatever plays; late frames of that stream are ignored.
    host.emergency_stop();
    engine
        .until("the emergency stop closes it", || speaker.open_now() == 0)
        .await;
    let played = speaker.samples().len();
    engine.speak("tts_4", 1, &speech(1), false).await;
    engine.drain_for(200).await;
    assert_eq!(speaker.samples().len(), played);

    // Frames the protocol does not allow are not played.
    let opened = speaker.events().len();
    let base = json!({
        "stream_id": "tts_5", "seq": 0, "sample_rate": SPEECH_RATE,
        "channels": 1, "encoding": "pcm_s16le", "last": false
    });
    for (field, value) in [
        ("sample_rate", json!(8_000)),
        ("channels", json!(2)),
        ("encoding", json!("opus")),
        ("stream_id", json!("")),
    ] {
        let mut header = base.clone();
        header[field] = value;
        engine.send_speech(header, &speech(0)).await;
    }
    engine.drain_for(200).await;
    assert_eq!(speaker.events().len(), opened, "no device opened for them");

    // A speaker that goes away ends the stream, and the user is told.
    engine.speak("tts_6", 0, &speech(0), false).await;
    engine
        .until("tts_6 plays", || speaker.open_now() == 1)
        .await;
    speaker.unplugged.store(true, Ordering::SeqCst);
    engine.speak("tts_6", 1, &speech(1), false).await;
    engine
        .until("the lost device is closed", || speaker.open_now() == 0)
        .await;
    let warnings = ui.noted("host.warning");
    assert!(
        warnings
            .iter()
            .any(|w| w["code"] == "speaker_unavailable" && w["message"].as_str().is_some()),
        "{warnings:?}"
    );

    // Speakers are listed for the settings screen.
    let speakers = host.speakers().await.unwrap();
    assert_eq!(speakers.len(), 1);
    assert_eq!(speakers[0].id, "spk-a");
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stop_while_the_speaker_opens_plays_nothing() {
    let Setup {
        mut engine,
        host,
        desktop,
        ..
    } = setup_with(true, false, true).await;
    let speaker = &desktop.speaker;
    speaker.holding.store(true, Ordering::SeqCst);
    speaker.open_delay_ms.store(400, Ordering::SeqCst);
    engine.speak("tts1", 0, &speech(0), false).await;
    engine
        .until("the host starts opening the slow device", || {
            speaker.open_calls.load(Ordering::SeqCst) == 1
        })
        .await;
    host.emergency_stop();
    engine.speak("tts1", 1, &speech(1), true).await;
    engine
        .until("the device that finished opening is closed again", || {
            speaker.events() == ["open default 24000", "close"]
        })
        .await;
    engine.drain_for(150).await;
    assert!(
        speaker.samples().is_empty(),
        "not one sample of the stopped speech plays"
    );
    assert_eq!(speaker.open_now(), 0);

    // Speech that starts after the stop plays as usual.
    speaker.open_delay_ms.store(0, Ordering::SeqCst);
    speaker.holding.store(false, Ordering::SeqCst);
    engine.speak("tts2", 0, &speech(2), true).await;
    engine
        .until("new speech plays", || speaker.samples() == speech(2))
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restarted_engine_can_reuse_its_stream_ids() {
    let Setup {
        mut engine,
        host: _host,
        desktop,
        listener,
        ..
    } = setup_with(true, false, true).await;
    let speaker = &desktop.speaker;
    let opens = || {
        speaker
            .events()
            .iter()
            .filter(|e| e.starts_with("open"))
            .count()
    };
    // The first engine is stopped while it speaks.
    speaker.holding.store(true, Ordering::SeqCst);
    engine.speak("tts1", 0, &speech(0), false).await;
    engine.until("tts1 plays", || speaker.open_now() == 1).await;
    engine
        .notify("audio.stop", json!({"stream_id": "tts1"}))
        .await;
    engine
        .until("audio.stop closes it", || speaker.open_now() == 0)
        .await;

    // The engine restarts. Its counter starts over, so it speaks as tts1 again: that must play.
    drop(engine);
    let mut engine = Engine::accept(&listener, None).await;
    engine.wait_note("host.state").await;
    speaker.holding.store(false, Ordering::SeqCst);
    engine.speak("tts1", 0, &speech(1), true).await;
    engine
        .until("the new engine's tts1 plays", || {
            speaker.samples().ends_with(&speech(1))
        })
        .await;
    engine
        .until("it closes after playing out", || speaker.open_now() == 0)
        .await;
    assert_eq!(opens(), 2);

    // A retransmitted frame of a reply that already played does not play it again.
    engine.speak("tts1", 0, &speech(1), true).await;
    engine.drain_for(300).await;
    assert_eq!(opens(), 2, "a finished reply is not replayed");
}
