//! Tests of the microphone and speaker choice.

use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;
use tokio::sync::{Barrier, Notify};

use super::*;
use crate::config::apply_patch;
use crate::error::BridgeErrorCode;

fn device(id: &str, default: bool) -> AudioDevice {
    AudioDevice {
        id: id.into(),
        name: format!("Device {id}"),
        default,
    }
}

fn config(microphone: Option<&str>, speaker: Option<&str>) -> DesktopConfig {
    DesktopConfig {
        microphone: microphone.map(String::from),
        speaker: speaker.map(String::from),
        ..DesktopConfig::default()
    }
}

/// A listing that counts its starts and answers at once.
fn quick(
    started: &Arc<AtomicUsize>,
) -> impl FnOnce() -> std::future::Ready<Result<Vec<AudioDevice>, HostError>> {
    let started = Arc::clone(started);
    move || {
        started.fetch_add(1, Ordering::SeqCst);
        std::future::ready(Ok(vec![device("m1", true)]))
    }
}

#[tokio::test]
async fn host_lists_errors_and_slow_answers_are_told_apart() {
    let lists = DeviceLists::default();
    let listed = lists
        .list(
            DeviceKind::Microphone,
            || async { Ok(vec![device("m1", true)]) },
            LIST_LIMIT,
        )
        .await;
    assert_eq!(listed, Listing::Devices(vec![device("m1", true)]));

    let refused = lists
        .list(
            DeviceKind::Speaker,
            || async {
                Err(HostError::Platform(
                    "this platform cannot play streamed speech yet".into(),
                ))
            },
            LIST_LIMIT,
        )
        .await;
    assert_eq!(
        refused,
        Listing::Unavailable("this platform cannot play streamed speech yet".into())
    );

    let slow = lists
        .list(
            DeviceKind::Microphone,
            std::future::pending,
            Duration::from_millis(20),
        )
        .await;
    assert_eq!(slow, Listing::TimedOut);

    assert_eq!(
        lists.host_listing(None, DeviceKind::Speaker).await,
        Listing::NoHost
    );
}

#[test]
fn each_missing_list_says_why() {
    let devices = AudioDevices::new(
        Listing::Devices(vec![device("m1", true), device("m2", false)]),
        Listing::Unavailable("no speakers".into()),
    );
    assert_eq!(
        serde_json::to_value(&devices).unwrap(),
        json!({
            "microphones": [
                {"id": "m1", "name": "Device m1", "default": true},
                {"id": "m2", "name": "Device m2", "default": false}
            ],
            "speakers": null,
            "microphones_reason": null,
            "speakers_reason": "unsupported"
        })
    );
    assert_eq!(
        serde_json::to_value(AudioDevices::new(Listing::NoHost, Listing::TimedOut)).unwrap(),
        json!({
            "microphones": null,
            "speakers": null,
            "microphones_reason": "host_stopped",
            "speakers_reason": "timeout"
        })
    );
}

#[tokio::test]
async fn a_slow_kind_never_hides_the_other() {
    let lists = DeviceLists::default();
    let limit = Duration::from_millis(50);
    let (microphones, speakers) = tokio::join!(
        lists.list(DeviceKind::Microphone, std::future::pending, limit),
        lists.list(
            DeviceKind::Speaker,
            || async { Ok(vec![device("s1", true)]) },
            limit
        ),
    );
    assert_eq!(
        AudioDevices::new(microphones, speakers),
        AudioDevices {
            microphones: None,
            speakers: Some(vec![device("s1", true)]),
            microphones_reason: Some(Missing::Timeout),
            speakers_reason: None,
        }
    );
}

#[tokio::test]
async fn a_stuck_driver_holds_one_listing_per_kind() {
    let lists = DeviceLists::default();
    let started = Arc::new(AtomicUsize::new(0));
    let unblock = Arc::new(Notify::new());
    let stuck = {
        let (started, unblock) = (Arc::clone(&started), Arc::clone(&unblock));
        move || {
            started.fetch_add(1, Ordering::SeqCst);
            async move {
                unblock.notified().await;
                Ok(vec![device("m1", true)])
            }
        }
    };
    let limit = Duration::from_millis(50);
    assert_eq!(
        lists.list(DeviceKind::Microphone, stuck, limit).await,
        Listing::TimedOut
    );
    for _ in 0..3 {
        assert_eq!(
            lists
                .list(DeviceKind::Microphone, quick(&started), limit)
                .await,
            Listing::TimedOut,
            "later calls wait for the stuck listing instead of starting another"
        );
    }
    assert_eq!(
        started.load(Ordering::SeqCst),
        1,
        "one blocking listing only"
    );
    assert_eq!(
        lists
            .list(DeviceKind::Speaker, || async { Ok(Vec::new()) }, limit)
            .await,
        Listing::Devices(Vec::new()),
        "the other kind is not held up"
    );

    unblock.notify_one();
    assert_eq!(
        lists
            .list(DeviceKind::Microphone, quick(&started), LIST_LIMIT)
            .await,
        Listing::Devices(vec![device("m1", true)]),
        "once the stuck listing ends, the next one runs"
    );
    assert_eq!(started.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn calls_that_overlap_take_turns_and_both_get_the_list() {
    let lists = DeviceLists::default();
    let started = Arc::new(AtomicUsize::new(0));
    let slowish = |started: Arc<AtomicUsize>| {
        move || {
            started.fetch_add(1, Ordering::SeqCst);
            async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                Ok(vec![device("m1", true)])
            }
        }
    };
    let (first, second) = tokio::join!(
        lists.list(
            DeviceKind::Microphone,
            slowish(Arc::clone(&started)),
            LIST_LIMIT
        ),
        lists.list(
            DeviceKind::Microphone,
            slowish(Arc::clone(&started)),
            LIST_LIMIT
        ),
    );
    assert_eq!(first, Listing::Devices(vec![device("m1", true)]));
    assert_eq!(second, first);
    assert_eq!(started.load(Ordering::SeqCst), 2);
}

#[test]
fn only_a_listed_device_can_be_chosen() {
    let kind = DeviceKind::Microphone;
    let list = Listing::Devices(vec![device("m1", true), device("m2", false)]);
    assert!(list.require(kind, "m2").is_ok());
    for refused in [
        list.require(kind, "m3"),
        list.require(kind, "M2"),
        Listing::Devices(Vec::new()).require(kind, "m1"),
        Listing::Unavailable("cannot record".into()).require(kind, "m1"),
        Listing::NoHost.require(kind, "m1"),
    ] {
        assert_eq!(refused.unwrap_err().code, BridgeErrorCode::InvalidParams);
    }
    assert!(
        Listing::NoHost
            .require(DeviceKind::Speaker, "s1")
            .unwrap_err()
            .message
            .contains(HOST_NOT_RUNNING)
    );
    assert!(
        Listing::Unavailable("cannot record".into())
            .require(kind, "m1")
            .unwrap_err()
            .message
            .contains("cannot record")
    );
    let slow = Listing::TimedOut.require(kind, "m1").unwrap_err();
    assert_eq!(slow.code, BridgeErrorCode::Timeout);
    assert!(slow.message.contains("microphones"));
}

#[test]
fn only_a_new_device_counts_as_newly_chosen() {
    let none = config(None, None);
    let first = config(Some("m1"), Some("s1"));
    let mic = DeviceKind::Microphone;
    assert_eq!(newly_chosen(mic, &none, &first), Some("m1"));
    assert_eq!(newly_chosen(mic, &first, &first), None, "unchanged");
    assert_eq!(
        newly_chosen(mic, &first, &none),
        None,
        "back to the default"
    );
    assert_eq!(
        newly_chosen(mic, &first, &config(Some("m2"), Some("s1"))),
        Some("m2")
    );
    assert_eq!(
        newly_chosen(DeviceKind::Speaker, &first, &config(Some("m2"), Some("s1"))),
        None
    );
}

#[tokio::test]
async fn new_choices_are_checked_against_the_hosts_lists() {
    let calls = RefCell::new(Vec::new());
    let lister = |kind: DeviceKind| {
        calls.borrow_mut().push(kind);
        let listing = match kind {
            DeviceKind::Microphone => Listing::Devices(vec![device("m1", true)]),
            DeviceKind::Speaker => Listing::Devices(vec![device("s1", false)]),
        };
        async move { listing }
    };
    let current = config(Some("m1"), None);

    let same = apply_patch(&current, &json!({"microphone": "m1", "theme": "dark"})).unwrap();
    let checked = check_choices(&current, &same, lister).await.unwrap();
    assert_eq!(checked, CheckedChoices::default());
    assert!(
        calls.borrow().is_empty(),
        "an unchanged device is not listed"
    );

    let cleared = apply_patch(&current, &json!({"microphone": null})).unwrap();
    check_choices(&current, &cleared, lister).await.unwrap();
    assert!(
        calls.borrow().is_empty(),
        "the system default needs no check"
    );

    let speaker = apply_patch(&current, &json!({"speaker": "s1"})).unwrap();
    let checked = check_choices(&current, &speaker, lister).await.unwrap();
    assert_eq!(*calls.borrow(), vec![DeviceKind::Speaker]);
    assert!(checked.cover(&current, &speaker).is_ok());

    let unknown = apply_patch(&current, &json!({"speaker": "s9"})).unwrap();
    let refused = check_choices(&current, &unknown, lister).await.unwrap_err();
    assert_eq!(refused.code, BridgeErrorCode::InvalidParams);

    let slow = |_kind: DeviceKind| async { Listing::TimedOut };
    let failed = check_choices(&current, &speaker, slow).await.unwrap_err();
    assert_eq!(failed.code, BridgeErrorCode::Timeout, "nothing is saved");
}

#[tokio::test]
async fn both_device_checks_run_at_once() {
    // Each lookup waits for the other: listed one after the other, they would never finish.
    let both_listing = Arc::new(Barrier::new(2));
    let lister = |kind: DeviceKind| {
        let both_listing = Arc::clone(&both_listing);
        async move {
            both_listing.wait().await;
            match kind {
                DeviceKind::Microphone => Listing::Devices(vec![device("m2", false)]),
                DeviceKind::Speaker => Listing::Devices(vec![device("s2", false)]),
            }
        }
    };
    let current = config(Some("m1"), Some("s1"));
    let next = config(Some("m2"), Some("s2"));
    let Ok(checked) = tokio::time::timeout(
        Duration::from_secs(5),
        check_choices(&current, &next, lister),
    )
    .await
    else {
        panic!("the two lookups did not run at the same time");
    };
    assert!(checked.unwrap().cover(&current, &next).is_ok());
}

#[test]
fn a_device_nobody_checked_is_never_saved() {
    let mut checked = CheckedChoices::default();
    checked.insert(DeviceKind::Microphone, "m2");
    let before = config(Some("m1"), Some("s1"));
    assert!(
        checked
            .cover(&before, &config(Some("m2"), Some("s1")))
            .is_ok()
    );
    assert!(
        checked.cover(&before, &config(None, None)).is_ok(),
        "defaults"
    );
    assert!(checked.cover(&before, &before).is_ok(), "nothing changes");
    assert!(
        checked
            .cover(&before, &config(Some("m2"), Some("s2")))
            .unwrap_err()
            .contains("speaker"),
        "the speaker was not checked"
    );
    assert!(
        checked
            .cover(&config(Some("m2"), None), &config(Some("m1"), None))
            .is_err(),
        "the settings changed meanwhile: m1 would be saved unchecked"
    );
}

#[test]
fn a_device_checked_with_a_host_that_restarted_is_not_saved() {
    let host = Arc::new("host");
    let restarted = Arc::new("host");
    let mut checked = CheckedChoices::default();
    assert!(
        checked
            .require_same_host(Some(&host), Some(&restarted))
            .is_ok(),
        "nothing was checked, so nothing depends on the host"
    );
    checked.insert(DeviceKind::Speaker, "s2");
    assert!(checked.require_same_host(Some(&host), Some(&host)).is_ok());
    assert_eq!(
        checked
            .require_same_host(Some(&host), Some(&restarted))
            .unwrap_err(),
        RESTARTED
    );
    assert!(
        checked.require_same_host(Some(&host), None).is_err(),
        "the host stopped meanwhile"
    );
    assert!(checked.require_same_host(None, Some(&host)).is_err());
}

#[test]
fn the_host_gets_every_choice_at_start_and_the_changes_later() {
    let saved = config(Some("m1"), None);
    assert_eq!(
        to_apply(None, &saved),
        vec![
            (DeviceKind::Microphone, Some("m1".to_string())),
            (DeviceKind::Speaker, None)
        ]
    );
    assert_eq!(to_apply(Some(&saved), &saved), Vec::new());
    assert_eq!(
        to_apply(Some(&saved), &config(Some("m1"), Some("s1"))),
        vec![(DeviceKind::Speaker, Some("s1".to_string()))]
    );
    assert_eq!(
        to_apply(Some(&saved), &config(None, None)),
        vec![(DeviceKind::Microphone, None)]
    );
}
