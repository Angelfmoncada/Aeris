//! The host against the real Aeris Engine: the Python sidecar started the way Aeris Desktop
//! starts it (token on stdin, `AERIS_READY` on stdout, mutual HMAC), with a scripted planner
//! (`--mock-script`) instead of a model. It checks that:
//! - the engine accepts everything the host sends (host.state, frames, element snapshots, settle
//!   and act results): the engine validates them against the schema and logs any violation;
//! - scripted actions reach the desktop only through the host's modes, grants and guards;
//! - task notifications and speech reach the UI, and the engine stops with the host.
//!
//! The desktop is a fake: no real input reaches the OS. Needs the engine's environment
//! (`uv sync` in `engine/`, honouring `UV_PROJECT_ENVIRONMENT`), so it is not part of the default
//! run: `cargo test -p aeris-host --test engine_e2e -- --ignored`.
//! `AERIS_ENGINE_PROGRAM` runs another engine build instead (for example the bundled executable).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)] // a panic is the failure report

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aeris_host::{Consent, EngineLaunch, EngineState, HostConfig, HostHandle};
use serde_json::json;

use common::{FakeDesktop, Ui};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the crate lives in native/aeris-host")
        .to_path_buf()
}

fn scratch_dir() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aeris-e2e-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn launch(script: &Path) -> EngineLaunch {
    let serve = [
        "serve",
        "--mock-script",
        &script.display().to_string(),
        "--log-level",
        "INFO",
    ]
    .map(String::from);
    match std::env::var("AERIS_ENGINE_PROGRAM") {
        Ok(program) => EngineLaunch {
            program: program.into(),
            args: serve.to_vec(),
            cwd: None,
            env: Vec::new(),
        },
        Err(_) => EngineLaunch {
            program: "uv".into(),
            args: ["run", "--offline", "--no-sync", "aeris-engine"]
                .map(String::from)
                .into_iter()
                .chain(serve)
                .collect(),
            cwd: Some(repo_root().join("engine")),
            env: Vec::new(),
        },
    }
}

/// Poll until `done` holds; the panic message carries `context()` for the failure report.
async fn until(what: &str, limit: Duration, done: impl Fn() -> bool, context: impl Fn() -> String) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < limit,
            "timed out waiting for {what}: {}",
            context()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn task_state(ui: &Ui, task_id: &str) -> Option<String> {
    ui.noted("task.updated")
        .iter()
        .rev()
        .find(|t| t["task_id"] == task_id)
        .and_then(|t| t["state"].as_str().map(String::from))
}

async fn run_task(host: &HostHandle, ui: &Ui, desktop: &FakeDesktop, text: &str, mode: &str) {
    let started = host
        .call("task.start", json!({"text": text, "mode": mode}))
        .await
        .unwrap();
    let task_id = started["task_id"].as_str().unwrap().to_string();
    until(
        &format!("task {task_id} ({mode}) to end"),
        Duration::from_secs(60),
        || {
            task_state(ui, &task_id)
                .is_some_and(|s| ["completed", "failed", "cancelled"].contains(&s.as_str()))
        },
        || {
            format!(
                "desktop {:?}; ui {:?}",
                desktop.entries(),
                ui.notes.lock().unwrap()
            )
        },
    )
    .await;
    assert_eq!(
        task_state(ui, &task_id).as_deref(),
        Some("completed"),
        "{:?}",
        ui.noted("task.updated")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "starts the real engine: needs `uv sync` in engine/ (run with --ignored)"]
async fn the_real_engine_drives_the_host_end_to_end() {
    let dir = scratch_dir();
    let script = dir.join("script.json");
    // One planner reply per item: two for the background task, two for the Control task.
    let replies = json!([
        [{"op": "click", "target": "e1", "why": "save the form"}],
        [
            {"op": "type", "text": "hola", "target": "e2"},
            {"op": "done", "summary": "Formulario listo.", "success": true}
        ],
        [{"op": "click", "target": "e1"}],
        {"op": "done", "summary": "Hecho con el ratón.", "success": true}
    ]);
    std::fs::write(&script, replies.to_string()).unwrap();

    let desktop = Arc::new(FakeDesktop::default());
    let ui = Arc::new(Ui::default());
    *ui.confirm_answer.lock().unwrap() = Some(true);
    let config = HostConfig {
        engine: launch(&script),
        data_dir: Some(dir.join("home")),
        consent: Consent {
            screen: true,
            microphone: false,
        },
        ..Default::default()
    };
    let host = aeris_host::start_with_desktop(config, ui.clone(), desktop.clone()).unwrap();
    until(
        "the engine to connect (is the engine environment ready? `uv sync` in engine/)",
        Duration::from_secs(120),
        || host.status().engine.state == EngineState::Connected,
        || format!("{:?}", host.status().engine),
    )
    .await;
    assert!(host.status().engine.version.is_some());

    // The settings document is loosely typed in the schema: check that the real engine's has
    // the privacy list where the host reads it, and turn on spoken replies (native speech).
    let settings = host.call("settings.get", json!({})).await.unwrap();
    let excluded = settings
        .pointer("/privacy/excluded_apps")
        .and_then(|v| v.as_array())
        .unwrap_or_else(|| panic!("no privacy.excluded_apps in {settings}"));
    assert!(excluded.iter().any(|a| a == "keepass.exe"), "{excluded:?}");
    let updated = host
        .call(
            "settings.update",
            json!({"patch": {"voice": {"speak_replies": true}}}),
        )
        .await
        .unwrap();
    assert_eq!(updated["voice"]["speak_replies"], true);

    // Background: element actions through UI Automation, no pointer, no grant.
    run_task(
        &host,
        &ui,
        &desktop,
        "Rellena el formulario de prueba",
        "background",
    )
    .await;
    let log = desktop.entries();
    assert!(log.contains(&"op e1 Invoke".to_string()), "{log:?}");
    assert!(
        log.contains(&"op e2 TypeText(\"hola\")".to_string()),
        "{log:?}"
    );
    assert!(
        !log.iter()
            .any(|e| e.starts_with("move ") || e.starts_with("mouse_")),
        "background mode never moves the real pointer: {log:?}"
    );

    // Control: the person grants it in the host UI, the host arms the takeover monitor, the
    // click lands on the element's verified centre, and completion revokes the grant.
    run_task(&host, &ui, &desktop, "Pulsa el botón de guardar", "control").await;
    assert_eq!(ui.control_requests.lock().unwrap().len(), 1);
    let log = desktop.entries();
    let clicks: Vec<&str> = log
        .iter()
        .map(String::as_str)
        .skip_while(|e| *e != "monitor true")
        .collect();
    assert!(
        clicks
            .windows(3)
            .any(|w| w == ["move 240,215", "mouse_left down", "mouse_left up"]),
        "{log:?}"
    );
    until(
        "the grant to end with the task",
        Duration::from_secs(5),
        || {
            let status = host.status();
            status.control_task_id.is_none() && !status.input_monitor_armed
        },
        || format!("{:?}", host.status()),
    )
    .await;
    assert!(!desktop.armed.load(Ordering::SeqCst));

    // Notifications and speech reached the UI and the desktop.
    let said: Vec<String> = ui
        .noted("say")
        .iter()
        .filter_map(|p| p["text"].as_str().map(String::from))
        .collect();
    assert!(
        said.iter().any(|t| t.contains("Formulario listo")),
        "{said:?}"
    );
    assert!(!ui.noted("agent.status").is_empty());
    assert!(
        ui.confirms.lock().unwrap().is_empty(),
        "nothing here needs a confirmation"
    );
    let spoken: Vec<String> = desktop
        .entries()
        .into_iter()
        .filter(|e| e.starts_with("speak "))
        .collect();
    assert!(
        spoken.iter().any(|e| e.contains("Formulario listo")),
        "spoken replies go through the host's native speech: {spoken:?}"
    );

    // The engine stops with the host: closing its stdin ends it and it removes its control file.
    host.shutdown().await;
    let control_file = dir.join("home").join("data").join("control.json");
    until(
        "the engine to exit",
        Duration::from_secs(15),
        || !control_file.exists(),
        || "control.json is still there".into(),
    )
    .await;

    // Nothing the host sent broke the contract: the engine logs every schema violation.
    let engine_log =
        std::fs::read_to_string(dir.join("home").join("logs").join("engine.log")).unwrap();
    let problems: Vec<&str> = engine_log
        .lines()
        .filter(|l| {
            l.contains(" ERROR ")
                || l.contains("Traceback")
                || l.contains("from the peer at")
                || l.contains("dropping notification")
        })
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
    let warnings: Vec<&str> = engine_log
        .lines()
        .filter(|l| l.contains(" WARNING "))
        .collect();
    eprintln!("desktop calls: {:#?}", desktop.entries());
    eprintln!("engine warnings: {warnings:#?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_launch_runs_the_engine_from_the_repository() {
    let launch = launch(Path::new("script.json"));
    if std::env::var("AERIS_ENGINE_PROGRAM").is_err() {
        assert_eq!(launch.program, PathBuf::from("uv"));
        assert_eq!(launch.cwd, Some(repo_root().join("engine")));
        assert!(launch.cwd.as_ref().unwrap().join("pyproject.toml").exists());
    }
    let tail: Vec<&str> = launch.args.iter().map(String::as_str).collect();
    assert!(tail.ends_with(&[
        "serve",
        "--mock-script",
        "script.json",
        "--log-level",
        "INFO"
    ]));
}
