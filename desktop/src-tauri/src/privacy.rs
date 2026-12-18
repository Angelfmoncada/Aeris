//! macOS privacy permissions (docs/ui-bridge.md §3.1): reading them, showing the system prompt
//! when the person asks for it, and opening the exact System Settings pane. Aeris never works
//! around them. The pane's address comes from a fixed table here, never from the webview. Other
//! systems have no such permissions: there is nothing to read and nothing to ask for.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Runtime};
use tokio::sync::oneshot;

use crate::error::{BridgeError, echo};

mod opener;

pub use platform::{current, open_settings, request};

/// Longest wait for the main thread to answer: reading or requesting a permission returns at
/// once, so only a stuck event loop gets near it.
// Only macOS hands work to the main thread.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAIN_THREAD_LIMIT: Duration = Duration::from_secs(10);

/// A macOS privacy permission Aeris needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsPermissionKind {
    /// Screen & System Audio Recording: screen capture and window titles.
    ScreenRecording,
    /// Accessibility: reading and operating apps, sending mouse and keyboard input.
    Accessibility,
    /// Input Monitoring: noticing the person taking over (required for Control mode).
    InputMonitoring,
}

impl OsPermissionKind {
    /// The webview's `kind`. Anything but the three names above is `invalid_params`.
    pub fn parse(kind: Value) -> Result<Self, BridgeError> {
        Self::deserialize(&kind).map_err(|_| {
            BridgeError::invalid_params(format!(
                "kind must be screen_recording, accessibility or input_monitoring, not {}",
                echo(&kind.to_string())
            ))
        })
    }

    /// The System Settings pane (Privacy & Security) where the person grants this permission.
    pub fn settings_url(self) -> &'static str {
        match self {
            Self::ScreenRecording => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            Self::InputMonitoring => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
            }
        }
    }
}

/// What macOS currently allows Aeris to do.
// Only macOS builds one; on other systems `os_permissions` answers `null`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct OsPermissions {
    pub screen_recording: bool,
    pub accessibility: bool,
    pub input_monitoring: bool,
}

/// Runs work on the app's main thread: Tauri's app handle in the shell, stand-ins in tests.
pub trait MainThread {
    /// Queues `work` on the main thread (Tauri runs it at once when called from there).
    fn run(&self, work: Box<dyn FnOnce() + Send>) -> Result<(), String>;
}

impl<R: Runtime> MainThread for AppHandle<R> {
    fn run(&self, work: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        self.run_on_main_thread(work)
            .map_err(|error| error.to_string())
    }
}

/// Runs `work` on the main thread and waits at most `limit` for its answer, without blocking
/// the calling thread. The macOS permission calls go through here, so they run on the main
/// thread whatever thread the command that needs them runs on (sync or async).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
async fn on_main_thread<T, F>(
    main: &impl MainThread,
    work: F,
    limit: Duration,
) -> Result<T, BridgeError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (answer, answered) = oneshot::channel();
    main.run(Box::new(move || {
        // Fails only when the caller stopped waiting: then nobody needs the answer.
        let _ = answer.send(work());
    }))
    .map_err(|error| BridgeError::internal(format!("the main thread is not available: {error}")))?;
    match tokio::time::timeout(limit, answered).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(_)) => Err(BridgeError::internal("the main thread dropped the request")),
        Err(_) => Err(BridgeError::timeout(
            "the main thread did not answer in time",
        )),
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use aeris_platform_macos::{MacDesktop, Permissions};
    use tokio::process::Command;

    use super::{
        MAIN_THREAD_LIMIT, MainThread, OsPermissionKind, OsPermissions, on_main_thread, opener,
    };
    use crate::error::BridgeError;

    /// The system's `open` tool, by absolute path so nothing on `PATH` can stand in for it.
    const OPEN: &str = "/usr/bin/open";
    /// `open` hands the address to System Settings and returns; this only guards against a hang.
    const OPEN_LIMIT: Duration = Duration::from_secs(10);
    /// Set while System Settings is being opened: one opener at a time.
    static OPENING: AtomicBool = AtomicBool::new(false);

    impl From<Permissions> for OsPermissions {
        fn from(permissions: Permissions) -> Self {
            Self {
                screen_recording: permissions.screen_recording,
                accessibility: permissions.accessibility,
                input_monitoring: permissions.input_monitoring,
            }
        }
    }

    pub async fn current(main: &impl MainThread) -> Result<Option<OsPermissions>, BridgeError> {
        let read = || Some(OsPermissions::from(MacDesktop::permissions()));
        on_main_thread(main, read, MAIN_THREAD_LIMIT).await
    }

    /// Shows the system prompt for one permission, then reads them all again. macOS shows each
    /// prompt once per install; after that only the settings pane can change the answer.
    pub async fn request(
        main: &impl MainThread,
        kind: OsPermissionKind,
    ) -> Result<OsPermissions, BridgeError> {
        let ask = move || {
            let granted = match kind {
                OsPermissionKind::ScreenRecording => MacDesktop::request_screen_recording(),
                OsPermissionKind::Accessibility => MacDesktop::request_accessibility(),
                OsPermissionKind::InputMonitoring => MacDesktop::request_input_monitoring(),
            };
            tracing::info!(?kind, granted, "asked macOS for a privacy permission");
            OsPermissions::from(MacDesktop::permissions())
        };
        on_main_thread(main, ask, MAIN_THREAD_LIMIT).await
    }

    /// Opens one of the fixed System Settings addresses of [`OsPermissionKind::settings_url`].
    pub async fn open_settings(url: &'static str) -> Result<(), BridgeError> {
        let mut command = Command::new(OPEN);
        command.arg(url);
        opener::run(&OPENING, command, OPEN_LIMIT).await
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::{MainThread, OsPermissionKind, OsPermissions};
    use crate::error::BridgeError;

    /// The answer outside macOS to a request or to opening its settings.
    pub const ONLY_ON_MACOS: &str = "system permissions exist only on macOS";

    /// `null`: there are no system permissions to show.
    pub async fn current(_main: &impl MainThread) -> Result<Option<OsPermissions>, BridgeError> {
        Ok(None)
    }

    pub async fn request(
        _main: &impl MainThread,
        _kind: OsPermissionKind,
    ) -> Result<OsPermissions, BridgeError> {
        Err(BridgeError::invalid_params(ONLY_ON_MACOS))
    }

    pub async fn open_settings(_url: &'static str) -> Result<(), BridgeError> {
        Err(BridgeError::invalid_params(ONLY_ON_MACOS))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::json;

    use super::*;
    use crate::error::BridgeErrorCode;

    const KINDS: [OsPermissionKind; 3] = [
        OsPermissionKind::ScreenRecording,
        OsPermissionKind::Accessibility,
        OsPermissionKind::InputMonitoring,
    ];

    /// Stand-ins for the main thread.
    enum FakeMain {
        /// Runs the work at once, like Tauri when called on the main thread.
        Inline,
        /// Runs the work on another thread, like the event loop picking it up later.
        Elsewhere,
        /// The event loop is gone.
        Closed,
        /// Takes the work and drops it unrun.
        Drops,
        /// Keeps the work without running it (a stuck event loop).
        Stuck(Mutex<Vec<Box<dyn FnOnce() + Send>>>),
    }

    impl MainThread for FakeMain {
        fn run(&self, work: Box<dyn FnOnce() + Send>) -> Result<(), String> {
            match self {
                Self::Inline => work(),
                Self::Elsewhere => {
                    std::thread::spawn(work);
                }
                Self::Closed => return Err("the event loop is closed".into()),
                Self::Drops => drop(work),
                Self::Stuck(kept) => kept.lock().unwrap().push(work),
            }
            Ok(())
        }
    }

    #[test]
    fn only_the_three_known_kinds_parse() {
        for (name, kind) in ["screen_recording", "accessibility", "input_monitoring"]
            .into_iter()
            .zip(KINDS)
        {
            assert_eq!(OsPermissionKind::parse(json!(name)).unwrap(), kind);
        }
        for bad in [
            json!("screen"),
            json!("Screen_Recording"),
            json!("microphone"),
            json!(""),
            json!(" accessibility"),
            json!(42),
            json!(null),
            json!(["accessibility"]),
            json!({"kind": "accessibility"}),
        ] {
            let error = OsPermissionKind::parse(bad.clone()).unwrap_err();
            assert_eq!(error.code, BridgeErrorCode::InvalidParams, "{bad}");
        }
        let flood = OsPermissionKind::parse(json!("x".repeat(10_000))).unwrap_err();
        assert!(flood.message.chars().count() < 200, "the echo is clipped");
    }

    #[test]
    fn each_kind_opens_its_own_fixed_settings_pane() {
        assert_eq!(
            OsPermissionKind::ScreenRecording.settings_url(),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        );
        assert_eq!(
            OsPermissionKind::Accessibility.settings_url(),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        );
        assert_eq!(
            OsPermissionKind::InputMonitoring.settings_url(),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
        );
        for kind in KINDS {
            let url = kind.settings_url();
            assert!(
                url.starts_with("x-apple.systempreferences:com.apple.preference.security?Privacy_")
            );
            assert!(url.is_ascii() && !url.contains(char::is_whitespace));
        }
    }

    #[test]
    fn permissions_serialize_like_the_contract() {
        let permissions = OsPermissions {
            screen_recording: true,
            accessibility: false,
            input_monitoring: true,
        };
        assert_eq!(
            serde_json::to_value(permissions).unwrap(),
            json!({"screen_recording": true, "accessibility": false, "input_monitoring": true})
        );
    }

    #[tokio::test]
    async fn work_for_the_main_thread_runs_there_and_is_bounded() {
        let limit = Duration::from_secs(5);
        let inline = on_main_thread(&FakeMain::Inline, || 7, limit).await;
        assert_eq!(inline.unwrap(), 7);
        let elsewhere = on_main_thread(&FakeMain::Elsewhere, || 7, limit).await;
        assert_eq!(elsewhere.unwrap(), 7);

        let closed = on_main_thread(&FakeMain::Closed, || 7, limit)
            .await
            .unwrap_err();
        assert_eq!(closed.code, BridgeErrorCode::Internal);
        assert!(closed.message.contains("not available"));
        let dropped = on_main_thread(&FakeMain::Drops, || 7, limit)
            .await
            .unwrap_err();
        assert_eq!(dropped.code, BridgeErrorCode::Internal);

        let stuck = FakeMain::Stuck(Mutex::default());
        let late = on_main_thread(&stuck, || 7, Duration::from_millis(20))
            .await
            .unwrap_err();
        assert_eq!(late.code, BridgeErrorCode::Timeout);
        if let FakeMain::Stuck(kept) = &stuck {
            // The work still runs when the loop gets to it; its answer just goes nowhere.
            for work in kept.lock().unwrap().drain(..) {
                work();
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn other_systems_have_no_permissions_to_read_ask_or_open() {
        assert_eq!(current(&FakeMain::Inline).await.unwrap(), None);
        for kind in KINDS {
            let refused = request(&FakeMain::Inline, kind).await.unwrap_err();
            assert_eq!(refused.code, BridgeErrorCode::InvalidParams);
            assert_eq!(refused.message, platform::ONLY_ON_MACOS);
            let refused = open_settings(kind.settings_url()).await.unwrap_err();
            assert_eq!(refused.code, BridgeErrorCode::InvalidParams);
            assert_eq!(refused.message, platform::ONLY_ON_MACOS);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_permissions_map_field_by_field() {
        let mapped = OsPermissions::from(aeris_platform_macos::Permissions {
            screen_recording: false,
            accessibility: true,
            input_monitoring: false,
        });
        assert_eq!(
            mapped,
            OsPermissions {
                screen_recording: false,
                accessibility: true,
                input_monitoring: false
            }
        );
    }
}
