//! One desktop adapter shared by consecutive hosts, as the macOS shell does (one adapter per
//! process): what a host registers on the adapter ends with it, and a host that finishes stopping
//! late never undoes what the host that replaced it registered.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)] // a panic is the failure report

mod common;

use std::sync::Arc;
use std::time::Duration;

use aeris_host::{AttachTo, HostConfig, HostHandle, HotkeyAction, HotkeyMap};
use aeris_platform::DesktopEvent;
use tokio::net::TcpListener;

use common::{FakeDesktop, Ui};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// The adapter id the host gives push-to-talk (`HotkeyAction::PushToTalk`).
const PUSH_TO_TALK: u32 = 3;

/// A host whose engine never answers: these tests only look at the adapter.
fn start(port: u16, ui: &Arc<Ui>, desktop: &Arc<FakeDesktop>) -> HostHandle {
    let config = HostConfig {
        attach: Some(AttachTo {
            port,
            host_token: TOKEN.into(),
        }),
        ..Default::default()
    };
    aeris_host::start_with_desktop(config, ui.clone(), desktop.clone()).unwrap()
}

fn push_to_talk(combo: &str) -> HotkeyMap {
    HotkeyMap::from([(HotkeyAction::PushToTalk, combo.to_string())])
}

fn presses(ui: &Ui) -> usize {
    ui.noted("host.hotkey").len()
}

/// Press push-to-talk on the adapter and wait until `ui` hears it.
async fn press_reaches(ui: &Ui, desktop: &FakeDesktop) {
    let before = presses(ui);
    desktop.emit(DesktopEvent::Hotkey(PUSH_TO_TALK));
    for _ in 0..100 {
        if presses(ui) > before {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the hotkey press never reached the host's UI");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_host_takes_its_registrations_off_the_adapter() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let desktop = Arc::new(FakeDesktop::default());
    let ui = Arc::new(Ui::default());
    let host = start(port, &ui, &desktop);
    assert!(host.set_hotkeys(push_to_talk("ctrl+alt+v")).is_empty());
    assert_eq!(*desktop.hotkeys.lock().unwrap(), [PUSH_TO_TALK]);
    press_reaches(&ui, &desktop).await;

    host.shutdown().await;

    assert!(
        desktop.hotkeys.lock().unwrap().is_empty(),
        "no shortcut of a stopped host stays registered with the OS"
    );
    assert!(desktop.entries().iter().any(|e| e == "monitor false"));
    let before = presses(&ui);
    desktop.emit(DesktopEvent::Hotkey(PUSH_TO_TALK));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(presses(&ui), before, "a stopped host hears nothing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_is_prompt_while_the_engine_never_answers() {
    // The listener never accepts: the connection waits in the backlog for an HTTP upgrade
    // answer that never comes, as with an engine that hangs while starting.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = start(
        port,
        &Arc::new(Ui::default()),
        &Arc::new(FakeDesktop::default()),
    );
    tokio::time::sleep(Duration::from_millis(300)).await;

    let started = std::time::Instant::now();
    host.shutdown().await;
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(2),
        "shutdown waited {took:?} for an engine that never answered"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_that_stops_late_leaves_its_successor_alone() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let desktop = Arc::new(FakeDesktop::default());
    let (old_ui, new_ui) = (Arc::new(Ui::default()), Arc::new(Ui::default()));
    let old = start(port, &old_ui, &desktop);
    assert!(old.set_hotkeys(push_to_talk("ctrl+alt+v")).is_empty());

    // The replacement starts before the old host has finished stopping.
    let new = start(port, &new_ui, &desktop);
    assert!(new.set_hotkeys(push_to_talk("ctrl+alt+b")).is_empty());
    let mark = desktop.entries().len();
    old.shutdown().await;

    assert_eq!(
        *desktop.hotkeys.lock().unwrap(),
        [PUSH_TO_TALK],
        "the successor's shortcuts stay registered"
    );
    assert!(
        !desktop.entries()[mark..]
            .iter()
            .any(|e| e.starts_with("monitor")),
        "the old host does not touch the successor's input monitor: {:?}",
        &desktop.entries()[mark..]
    );
    press_reaches(&new_ui, &desktop).await;
    assert!(
        old_ui.noted("host.hotkey").is_empty(),
        "the old host hears nothing"
    );

    new.shutdown().await;
    assert!(desktop.hotkeys.lock().unwrap().is_empty());
}
