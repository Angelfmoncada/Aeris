//! The real speaker through WASAPI. Opt-in (`--ignored`): it opens this machine's default speaker
//! and plays digital silence, so nothing is heard, while checking that the device consumes audio
//! at its real-time pace and that dropping the stream cuts playback at once. Set
//! `AERIS_AUDIBLE_TEST=1` to also hear a short, quiet tone (for a person checking by ear).
#![cfg(windows)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stdout
)]

use std::time::{Duration, Instant};

use aeris_platform::Desktop;
use aeris_platform_windows::WindowsDesktop;

fn wait_drained(stream: &dyn aeris_platform::SpeakerStream, limit: Duration) -> Duration {
    let started = Instant::now();
    while !stream.drained().expect("the speaker is still there") {
        assert!(
            started.elapsed() < limit,
            "playback did not finish in {limit:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    started.elapsed()
}

#[test]
#[ignore = "opens the real speaker (plays silence); run with --ignored on a machine that has one"]
fn plays_at_the_device_pace_and_stops_on_drop() {
    let desktop = WindowsDesktop::new().expect("windows desktop");
    let devices = desktop.speakers().expect("speakers");
    println!("speakers: {}", devices.len());
    if devices.is_empty() {
        println!("no speaker connected: nothing to play");
        return;
    }
    assert!(
        devices
            .iter()
            .all(|d| !d.id.is_empty() && !d.name.is_empty())
    );
    assert!(
        devices.iter().filter(|d| d.default).count() <= 1,
        "one default speaker at most"
    );

    for rate in [24_000_u32, 44_100] {
        let opened_at = Instant::now();
        let mut stream = desktop.open_speaker(None, rate).expect("open speaker");
        let open_ms = opened_at.elapsed().as_millis();
        assert!(
            stream.drained().expect("fresh stream"),
            "nothing queued yet"
        );
        // One second of silence, queued in 100 ms chunks like the engine sends them.
        let chunk = vec![0_i16; rate as usize / 10];
        for _ in 0..10 {
            stream.play(&chunk).expect("queue audio");
        }
        assert!(!stream.drained().expect("still there"));
        let played = wait_drained(stream.as_ref(), Duration::from_secs(5));
        println!(
            "rate {rate}: opened in {open_ms} ms on \"{}\", 1.00 s of audio drained in {:.2} s",
            stream.device_name(),
            played.as_secs_f64()
        );
        // Real-time pace: the device buffer (200 ms) fills at once, the rest plays out.
        assert!(
            played >= Duration::from_millis(700) && played <= Duration::from_millis(1600),
            "1 s of audio should take about 1 s to play, took {played:?}"
        );

        // A stop cuts at once, whatever is still queued.
        let long = vec![0_i16; rate as usize * 5];
        stream.play(&long).expect("queue 5 s");
        std::thread::sleep(Duration::from_millis(150));
        let cut = Instant::now();
        drop(stream);
        let cut_ms = cut.elapsed().as_millis();
        println!("rate {rate}: stopped with 5 s queued in {cut_ms} ms");
        assert!(
            cut_ms < 500,
            "dropping the stream must not wait for the audio"
        );
    }

    if std::env::var("AERIS_AUDIBLE_TEST").as_deref() == Ok("1") {
        let rate = 24_000;
        let mut stream = desktop.open_speaker(None, rate).expect("open speaker");
        // Half a second of 440 Hz at about -26 dBFS.
        let tone: Vec<i16> = (0..rate / 2)
            .map(|i| {
                let t = f64::from(i) / f64::from(rate);
                (1_600.0 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()) as i16
            })
            .collect();
        stream.play(&tone).expect("queue tone");
        wait_drained(stream.as_ref(), Duration::from_secs(3));
        println!("played an audible 440 Hz tone for 0.5 s");
    }
}
