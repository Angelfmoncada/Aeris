//! The host against a scripted engine (real WebSocket, real mutual HMAC) and a fake desktop:
//! handshake, privacy settings, perception, the executor's guards, Control grants, stop,
//! takeover, confirmations and task lifecycle. No real input reaches the OS.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)] // a panic is the failure report

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use aeris_host::{AttachTo, CaptureTarget, Consent, EngineState, HostConfig, HostHandle};
use aeris_platform::DesktopEvent;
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

// ---------------------------------------------------------------------------------- engine
struct Engine {
    ws: WebSocketStream<TcpStream>,
    next_id: u64,
    notes: Vec<(String, Value)>,
    frames: Vec<(Value, Vec<u8>)>,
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
        let caps: Vec<&str> = params["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(caps.contains(&"capture") && caps.contains(&"confirm"));
        assert!(
            !caps.contains(&"audio.in"),
            "audio is not implemented: it must not be advertised"
        );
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
        }
    }

    /// Handle one message from the host; returns a response if it was one.
    async fn pump(&mut self) -> Option<(Value, Result<Value, RpcError>)> {
        let msg = tokio::time::timeout(Duration::from_secs(10), self.ws.next())
            .await
            .expect("the host went quiet")
            .expect("the host closed the link")
            .unwrap();
        match msg {
            Message::Text(text) => match Incoming::parse(text.as_str()).unwrap() {
                Incoming::Response { id, result } => return Some((id, result)),
                Incoming::Request { id, method, .. } => {
                    let answer = if method == "settings.get" {
                        json!({"privacy": {"excluded_apps": ["secret.exe"]}})
                    } else {
                        json!({"ok": true})
                    };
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

    async fn wait_note(&mut self, method: &str) -> Value {
        loop {
            if let Some(i) = self.notes.iter().position(|(m, _)| m == method) {
                return self.notes.remove(i).1;
            }
            self.pump().await;
        }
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
}

async fn setup(consent: bool) -> Setup {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let desktop = Arc::new(FakeDesktop::default());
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
