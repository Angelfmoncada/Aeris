//! The real microphone through WASAPI. Opt-in (`--ignored`): it records from this machine's
//! default microphone for about a second. The audio stays in memory and only its length and level
//! are checked; nothing is saved or sent anywhere. Windows shows its microphone indicator while
//! the test runs.
#![cfg(windows)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stdout
)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aeris_platform::audio::level_db;
use aeris_platform::{Desktop, MicEvent, MicSink};
use aeris_platform_windows::WindowsDesktop;

#[test]
#[ignore = "records from the real microphone; run with --ignored on a machine that has one"]
fn records_mono_pcm_at_the_requested_rate_and_stops_on_drop() {
    let desktop = WindowsDesktop::new().expect("windows desktop");
    let devices = desktop.microphones().expect("microphones");
    println!("microphones: {}", devices.len());
    if devices.is_empty() {
        println!("no microphone connected: nothing to record");
        return;
    }
    assert!(
        devices
            .iter()
            .all(|d| !d.id.is_empty() && !d.name.is_empty())
    );
    assert!(
        devices.iter().filter(|d| d.default).count() <= 1,
        "one default microphone at most"
    );

    for rate in [16_000u32, 48_000] {
        let samples = Arc::new(AtomicUsize::new(0));
        let levels = Arc::new(Mutex::new(Vec::new()));
        let ended = Arc::new(AtomicBool::new(false));
        let (count, seen, gone) = (samples.clone(), levels.clone(), ended.clone());
        let sink: MicSink = Box::new(move |event| match event {
            MicEvent::Audio(chunk) => {
                count.fetch_add(chunk.len(), Ordering::SeqCst);
                seen.lock().unwrap().push(level_db(chunk));
            }
            MicEvent::Ended(_) => gone.store(true, Ordering::SeqCst),
        });
        let started = Instant::now();
        let stream = desktop
            .open_microphone(None, rate, sink)
            .expect("open the default microphone");
        let opened_ms = started.elapsed().as_millis();
        assert!(!stream.device_name().is_empty());
        std::thread::sleep(Duration::from_millis(1000));
        let recorded = samples.load(Ordering::SeqCst);
        let elapsed = started.elapsed().as_secs_f64();
        drop(stream);
        let after_drop = samples.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            samples.load(Ordering::SeqCst),
            after_drop,
            "no audio after the stream is dropped"
        );
        assert!(
            !ended.load(Ordering::SeqCst),
            "the device must not end by itself"
        );
        let expected = f64::from(rate) * elapsed;
        let ratio = recorded as f64 / expected;
        let peak = levels
            .lock()
            .unwrap()
            .iter()
            .copied()
            .fold(f64::MIN, f64::max);
        println!(
            "rate {rate}: opened in {opened_ms} ms, {recorded} samples in {elapsed:.2} s (ratio {ratio:.2}), peak level {peak:.1} dBFS"
        );
        // Opening takes part of the window and WASAPI hands audio in packets: allow slack, but
        // the rate must be the requested one (a wrong rate would be off by 2x or more).
        assert!(
            (0.6..=1.1).contains(&ratio),
            "expected about {expected:.0} samples at {rate} Hz, got {recorded}"
        );
    }
}
