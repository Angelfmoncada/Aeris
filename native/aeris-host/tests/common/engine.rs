//! A scripted engine for the host's integration tests: a real WebSocket with the real mutual
//! HMAC handshake. It answers every host request (`settings.get` excludes `secret.exe`) and keeps
//! what the host sent: notifications, media frames and requests.

use std::time::Duration;

use aeris_platform::audio::pcm_s16le;
use aeris_protocol::rpc::{Incoming, RpcError};
use aeris_protocol::{auth, media, rpc};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

pub const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
pub const NONCE: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
/// Engine speech: 24 kHz, like the engine sends it.
pub const SPEECH_RATE: u32 = 24_000;

/// A request the host sent to the engine, and how many media frames had arrived before it.
pub struct HostRequest {
    pub method: String,
    pub params: Value,
    pub frames_before: usize,
}

pub struct Engine {
    ws: WebSocketStream<TcpStream>,
    pub next_id: u64,
    pub notes: Vec<(String, Value)>,
    pub frames: Vec<(Value, Vec<u8>)>,
    pub caps: Vec<String>,
    pub requests: Vec<HostRequest>,
    /// Errors to answer instead of a result: the next request for that method gets one.
    pub refusals: Vec<(String, RpcError)>,
    pub streams: u32,
}

impl Engine {
    pub async fn accept(listener: &TcpListener, engine_proof: Option<String>) -> Self {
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
            refusals: Vec::new(),
            streams: 0,
        }
    }

    pub fn advertises(&self, capability: &str) -> bool {
        self.caps.iter().any(|c| c == capability)
    }

    /// Handle one message from the host; returns a response if it was one.
    pub async fn pump(&mut self) -> Option<(Value, Result<Value, RpcError>)> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        self.pump_until(deadline)
            .await
            .expect("the host went quiet")
    }

    /// Like `pump`, but `None` when nothing arrived before the deadline. Only the wait for a
    /// message is cut short: a request that arrived is always answered.
    pub async fn pump_until(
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

    pub async fn handle(&mut self, msg: Message) -> Option<(Value, Result<Value, RpcError>)> {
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
                    let reply = match self.refusals.iter().position(|(m, _)| *m == method) {
                        Some(i) => Err(self.refusals.remove(i).1),
                        None => Ok(answer),
                    };
                    self.requests.push(HostRequest {
                        method,
                        params,
                        frames_before: self.frames.len(),
                    });
                    self.ws
                        .send(Message::text(rpc::response(&id, &reply)))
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

    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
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

    pub async fn notify(&mut self, method: &str, params: Value) {
        self.ws
            .send(Message::text(rpc::notification(method, &params)))
            .await
            .unwrap();
    }

    /// The next request the host sent with this method (already answered).
    pub async fn wait_request(&mut self, method: &str) -> HostRequest {
        loop {
            if let Some(i) = self.requests.iter().position(|r| r.method == method) {
                return self.requests.remove(i);
            }
            self.pump().await;
        }
    }

    /// Keep reading until at least `n` media frames arrived.
    pub async fn wait_frames(&mut self, n: usize) {
        while self.frames.len() < n {
            self.pump().await;
        }
    }

    /// Read whatever arrives during `ms` milliseconds.
    pub async fn drain_for(&mut self, ms: u64) {
        let until = tokio::time::Instant::now() + Duration::from_millis(ms);
        while self.pump_until(until).await.is_some() {}
    }

    pub async fn wait_note(&mut self, method: &str) -> Value {
        loop {
            if let Some(i) = self.notes.iter().position(|(m, _)| m == method) {
                return self.notes.remove(i).1;
            }
            self.pump().await;
        }
    }

    /// Stream speech to the host as one audio_out frame.
    pub async fn send_speech(&mut self, header: Value, samples: &[i16]) {
        let bytes =
            media::encode(media::MediaKind::AudioOut, &header, &pcm_s16le(samples)).unwrap();
        self.ws.send(Message::binary(bytes)).await.unwrap();
    }

    pub async fn speak(&mut self, stream_id: &str, seq: u64, samples: &[i16], last: bool) {
        let header = json!({
            "stream_id": stream_id, "seq": seq, "sample_rate": SPEECH_RATE,
            "channels": 1, "encoding": "pcm_s16le", "last": last
        });
        self.send_speech(header, samples).await;
    }

    /// Keep answering the host until `check` holds (five seconds at most).
    pub async fn until(&mut self, what: &str, check: impl Fn() -> bool) {
        for _ in 0..250 {
            if check() {
                return;
            }
            self.drain_for(20).await;
        }
        panic!("timed out waiting until {what}");
    }

    pub async fn act(
        &mut self,
        task: &str,
        mode: &str,
        action: Value,
        guard: Option<Value>,
    ) -> Value {
        let mut params =
            json!({"action_id": "a1", "task_id": task, "mode": mode, "action": action});
        if let Some(guard) = guard {
            params["guard"] = guard;
        }
        self.request("act.execute", params).await.unwrap()
    }
}
