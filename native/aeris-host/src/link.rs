//! WebSocket link to the engine: loopback only, mutual HMAC handshake, then JSON-RPC both ways
//! plus binary media frames.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use aeris_protocol::rpc::{self, Incoming, RpcError};
use aeris_protocol::{AuthChallenge, ClientInfo, Display, SessionHelloParams, SessionHelloResult};
use aeris_protocol::{PROTOCOL_VERSION, WS_PATH, auth, media, methods};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::api::HostError;

pub(crate) type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;
pub(crate) type WsReader = SplitStream<Ws>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
const OUTBOX: usize = 256;

fn platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

async fn next_text(ws: &mut Ws) -> Result<String, HostError> {
    loop {
        let msg = tokio::time::timeout(HELLO_TIMEOUT, ws.next())
            .await
            .map_err(|_| {
                HostError::EngineUnavailable("the engine did not finish the handshake".into())
            })?;
        match msg {
            Some(Ok(Message::Text(text))) => return Ok(text.as_str().to_owned()),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(_)) => {
                return Err(HostError::EngineUnavailable(
                    "unexpected message during the handshake".into(),
                ));
            }
            Some(Err(e)) => return Err(HostError::EngineUnavailable(format!("engine link: {e}"))),
            None => {
                return Err(HostError::EngineUnavailable(
                    "the engine closed the connection".into(),
                ));
            }
        }
    }
}

/// Connect to the engine on loopback and prove both identities over the engine's nonce.
pub(crate) async fn connect(
    port: u16,
    token: &str,
    capabilities: &[&str],
    displays: Vec<Display>,
) -> Result<(Ws, SessionHelloResult), HostError> {
    let url = format!("ws://127.0.0.1:{port}{WS_PATH}");
    let limit = media::MAX_FRAME_BYTES + 65_536;
    let config = WebSocketConfig::default()
        .max_message_size(Some(limit))
        .max_frame_size(Some(limit));
    let (mut ws, _) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async_with_config(url, Some(config), true),
    )
    .await
    .map_err(|_| HostError::EngineUnavailable("the engine did not accept the connection".into()))?
    .map_err(|e| HostError::EngineUnavailable(format!("could not reach the engine: {e}")))?;

    let challenge = match Incoming::parse(&next_text(&mut ws).await?) {
        Ok(Incoming::Notification { method, params }) if method == methods::AUTH_CHALLENGE => {
            serde_json::from_value::<AuthChallenge>(params).map_err(|_| {
                HostError::EngineUnavailable("the engine sent an invalid challenge".into())
            })?
        }
        _ => {
            return Err(HostError::EngineUnavailable(
                "the engine did not send an authentication challenge".into(),
            ));
        }
    };
    if !auth::is_hex64(&challenge.nonce) {
        return Err(HostError::EngineUnavailable(
            "the engine sent an invalid nonce".into(),
        ));
    }
    if challenge.protocol.min > PROTOCOL_VERSION || challenge.protocol.max < PROTOCOL_VERSION {
        return Err(HostError::EngineUnavailable(format!(
            "the engine speaks protocol {}..{}; this host speaks {PROTOCOL_VERSION}",
            challenge.protocol.min, challenge.protocol.max
        )));
    }
    let hello = SessionHelloParams {
        protocol: PROTOCOL_VERSION,
        role: "host".into(),
        client: ClientInfo {
            name: "aeris-desktop".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            platform: platform().into(),
            arch: Some(std::env::consts::ARCH.into()),
            os_version: None,
        },
        proof: auth::client_proof(token, "host", &challenge.nonce),
        capabilities: capabilities.iter().map(|c| (*c).to_string()).collect(),
        displays,
    };
    let params = serde_json::to_value(&hello).map_err(|e| HostError::Internal(e.to_string()))?;
    ws.send(Message::text(rpc::request(
        0,
        methods::SESSION_HELLO,
        &params,
    )))
    .await
    .map_err(|e| HostError::EngineUnavailable(format!("engine link: {e}")))?;
    let result = match Incoming::parse(&next_text(&mut ws).await?) {
        Ok(Incoming::Response {
            result: Ok(value), ..
        }) => serde_json::from_value::<SessionHelloResult>(value).map_err(|_| {
            HostError::EngineUnavailable("the engine sent an invalid hello result".into())
        })?,
        Ok(Incoming::Response { result: Err(e), .. }) => {
            return Err(HostError::EngineUnavailable(format!(
                "the engine refused this host: {}",
                e.message
            )));
        }
        _ => {
            return Err(HostError::EngineUnavailable(
                "the engine did not answer the hello".into(),
            ));
        }
    };
    if !auth::verify_engine_proof(token, "host", &challenge.nonce, &result.proof) {
        let _ = ws.close(None).await;
        return Err(HostError::EngineUnavailable(
            "the process on the engine port could not prove it is the Aeris engine".into(),
        ));
    }
    Ok((ws, result))
}

type Pending = HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>;

/// One live engine connection: request/response correlation and an ordered outbox.
pub(crate) struct Peer {
    outbox: mpsc::Sender<Message>,
    pending: Mutex<Pending>,
    next_id: AtomicU64,
    closed: AtomicBool,
}

impl Peer {
    /// Splits the socket: the writer runs as its own task; the caller drives the reader.
    pub fn start(ws: Ws) -> (std::sync::Arc<Self>, WsReader) {
        let (sink, reader) = ws.split();
        let (tx, rx) = mpsc::channel(OUTBOX);
        let peer = std::sync::Arc::new(Self {
            outbox: tx,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            closed: AtomicBool::new(false),
        });
        tokio::spawn(write_loop(sink, rx));
        (peer, reader)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    async fn send(&self, msg: Message) -> Result<(), HostError> {
        if self.is_closed() {
            return Err(HostError::EngineUnavailable(
                "the engine is not connected".into(),
            ));
        }
        self.outbox
            .send(msg)
            .await
            .map_err(|_| HostError::EngineUnavailable("the engine is not connected".into()))
    }

    pub async fn request(
        &self,
        method: &str,
        params: &Value,
        timeout: Duration,
    ) -> Result<Value, HostError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        if let Ok(mut pending) = self.pending.lock() {
            pending.insert(id, tx);
        }
        if let Err(e) = self
            .send(Message::text(rpc::request(id, method, params)))
            .await
        {
            self.forget(id);
            return Err(e);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(e))) => Err(HostError::Rpc {
                code: e.code,
                message: e.message,
            }),
            Ok(Err(_)) => Err(HostError::EngineUnavailable(
                "the engine disconnected".into(),
            )),
            Err(_) => {
                self.forget(id);
                Err(HostError::Timeout)
            }
        }
    }

    fn forget(&self, id: u64) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(&id);
        }
    }

    pub async fn notify(&self, method: &str, params: &Value) -> Result<(), HostError> {
        self.send(Message::text(rpc::notification(method, params)))
            .await
    }

    pub async fn respond(&self, id: &Value, result: &Result<Value, RpcError>) {
        if let Err(e) = self.send(Message::text(rpc::response(id, result))).await {
            tracing::debug!("could not answer the engine: {e}");
        }
    }

    pub async fn send_binary(&self, bytes: Vec<u8>) -> Result<(), HostError> {
        self.send(Message::binary(bytes)).await
    }

    /// Route a response to its waiting request.
    pub fn resolve(&self, id: &Value, result: Result<Value, RpcError>) {
        let Some(id) = id.as_u64() else {
            return;
        };
        let waiter = self.pending.lock().ok().and_then(|mut p| p.remove(&id));
        if let Some(tx) = waiter {
            let _ = tx.send(result);
        }
    }

    /// The connection ended: every waiting request fails now instead of timing out.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Ok(mut pending) = self.pending.lock() {
            pending.clear();
        }
    }
}

async fn write_loop(mut sink: SplitSink<Ws, Message>, mut rx: mpsc::Receiver<Message>) {
    while let Some(msg) = rx.recv().await {
        if let Err(e) = sink.send(msg).await {
            tracing::debug!("engine link write failed: {e}");
            break;
        }
    }
    let _ = sink.close().await;
}

/// What arrives from the engine, already classified.
pub(crate) enum Inbound {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Binary(Vec<u8>),
}

/// Read the next useful message; None when the connection is over.
pub(crate) async fn next_inbound(reader: &mut WsReader, peer: &Peer) -> Option<Inbound> {
    loop {
        let msg = match reader.next().await {
            Some(Ok(msg)) => msg,
            Some(Err(e)) => {
                tracing::info!("engine link closed: {e}");
                return None;
            }
            None => return None,
        };
        match msg {
            Message::Text(text) => match Incoming::parse(text.as_str()) {
                Ok(Incoming::Response { id, result }) => peer.resolve(&id, result),
                Ok(Incoming::Request { id, method, params }) => {
                    return Some(Inbound::Request { id, method, params });
                }
                Ok(Incoming::Notification { method, params }) => {
                    return Some(Inbound::Notification { method, params });
                }
                Err(e) => tracing::warn!("ignoring a malformed engine message: {}", e.message),
            },
            Message::Binary(bytes) => return Some(Inbound::Binary(bytes.to_vec())),
            Message::Close(_) => return None,
            Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}
