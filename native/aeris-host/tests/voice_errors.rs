//! Why voice.start failed, as the UI sees it: the engine's reason (no speech recognizer it can
//! use) and the host's own (the microphone would not open). The UI keys on the reason, not on
//! the message text or the RPC code, which several causes share.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)] // a panic is the failure report

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use aeris_host::{AttachTo, CaptureTarget, Consent, HostConfig, HostError, HostHandle};
use aeris_protocol::rpc::{RpcError, UNAVAILABLE};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use common::engine::{Engine, TOKEN};
use common::{FakeDesktop, Ui};

struct Setup {
    engine: Engine,
    host: Arc<HostHandle>,
    desktop: Arc<FakeDesktop>,
}

/// A host the user lets use the microphone. `mic`: the fake desktop can record.
async fn setup(mic: bool) -> Setup {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let desktop = Arc::new(FakeDesktop::default());
    desktop.mic.available.store(mic, Ordering::SeqCst);
    let config = HostConfig {
        attach: Some(AttachTo {
            port,
            host_token: TOKEN.into(),
        }),
        consent: Consent {
            screen: false,
            microphone: true,
        },
        capture_target: CaptureTarget::Auto,
        ..Default::default()
    };
    let host =
        aeris_host::start_with_desktop(config, Arc::new(Ui::default()), desktop.clone()).unwrap();
    let mut engine = Engine::accept(&listener, None).await;
    // The host is linked once it has published its state.
    engine.wait_note("host.state").await;
    Setup {
        engine,
        host: Arc::new(host),
        desktop,
    }
}

/// voice.start from the UI; the scripted engine answers everything the host asks meanwhile.
async fn start_voice(engine: &mut Engine, host: &Arc<HostHandle>) -> Result<Value, HostError> {
    let host = Arc::clone(host);
    let mut call = tokio::spawn(async move {
        host.call("voice.start", json!({"mode": "push_to_talk"}))
            .await
    });
    loop {
        tokio::select! {
            done = &mut call => return done.unwrap(),
            _ = engine.pump() => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_engine_says_why_it_cannot_listen() {
    let Setup {
        mut engine,
        host,
        desktop,
    } = setup(true).await;
    engine.refusals.push((
        "voice.start".into(),
        RpcError {
            code: UNAVAILABLE,
            message: "Aeris has no speech recognizer it can use".into(),
            data: Some(json!({"reason": "stt_unconfigured"})),
        },
    ));
    let refused = start_voice(&mut engine, &host).await.unwrap_err();
    assert_eq!(refused.rpc_code(), Some(UNAVAILABLE), "{refused:?}");
    assert_eq!(refused.rpc_reason(), Some("stt_unconfigured"));
    assert!(
        !desktop.entries().iter().any(|e| e.starts_with("mic open")),
        "nothing records when nothing can transcribe"
    );
    assert!(!host.status().mic_active);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_microphone_that_will_not_open_has_its_own_reason() {
    let Setup {
        mut engine, host, ..
    } = setup(false).await;
    let refused = start_voice(&mut engine, &host).await.unwrap_err();
    assert_eq!(refused.rpc_code(), Some(UNAVAILABLE), "{refused:?}");
    assert_eq!(refused.rpc_reason(), Some("microphone_unavailable"));
    assert!(
        refused
            .to_string()
            .starts_with("the microphone could not be opened")
    );
    assert!(!host.status().mic_active);
}
