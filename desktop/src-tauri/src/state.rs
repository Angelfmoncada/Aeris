//! Shared state of the shell and its startup sequence.

use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use aeris_host::{Consent, EngineState, EngineStatus, HostHandle, HostStatus};
use serde_json::Value;
use tauri::{App, Manager};
use tokio::sync::mpsc;

use crate::app_windows::{self, AssistantTracker};
use crate::audio::DeviceLists;
use crate::bridge::{self, UiEvent, UiSender};
use crate::error::BridgeError;
use crate::i18n;
use crate::locks::lock;
use crate::overlay_windows::{self, OverlayState};
use crate::pending::PendingRequests;
use crate::ptt::PushToTalk;
use crate::store::{self, ConfigStore, ConsentStore, JsonFile};
use crate::tasks::TaskTracker;
use crate::tray::{self, TrayHandles};
use crate::warnings::{StickyWarnings, Warning};
use crate::{host_link, worker};

const CONFIG_FILE: &str = "desktop-config.json";
const CONSENT_FILE: &str = "consent.json";
pub const HOST_NOT_RUNNING: &str = "the Aeris host is not running";

/// The linked host, shared by commands and background tasks.
#[derive(Default)]
pub struct HostSlot {
    handle: RwLock<Option<Arc<HostHandle>>>,
}

impl HostSlot {
    pub fn get(&self) -> Option<Arc<HostHandle>> {
        self.handle
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn install(&self, handle: HostHandle) -> Arc<HostHandle> {
        let shared = Arc::new(handle);
        *self.handle.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&shared));
        shared
    }

    pub fn take(&self) -> Option<Arc<HostHandle>> {
        self.handle
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    pub fn is_linked(&self) -> bool {
        self.handle
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }
}

pub struct Shell {
    pub config: ConfigStore,
    pub consent: ConsentStore,
    pub host: HostSlot,
    /// Microphone and speaker listings: one of each kind at a time.
    pub devices: DeviceLists,
    pub pending: Arc<PendingRequests>,
    pub events: UiSender,
    pub tasks: Mutex<TaskTracker>,
    pub ptt: Mutex<PushToTalk>,
    pub warnings: Mutex<StickyWarnings>,
    pub overlays: Mutex<OverlayState>,
    pub assistant: Mutex<AssistantTracker>,
    pub tray: Mutex<Option<TrayHandles>>,
    /// Serializes host start attempts (startup and "restart engine").
    pub starting: tokio::sync::Mutex<()>,
    offline: Mutex<HostStatus>,
    quitting: AtomicBool,
}

impl Shell {
    fn new(config: ConfigStore, consent: ConsentStore, events: UiSender) -> Self {
        let offline = offline_status(
            consent.get(),
            EngineState::Starting,
            "starting the Aeris host",
        );
        Self {
            config,
            consent,
            host: HostSlot::default(),
            devices: DeviceLists::default(),
            pending: Arc::new(PendingRequests::default()),
            events,
            tasks: Mutex::default(),
            ptt: Mutex::default(),
            warnings: Mutex::default(),
            overlays: Mutex::default(),
            assistant: Mutex::default(),
            tray: Mutex::default(),
            starting: tokio::sync::Mutex::new(()),
            offline: Mutex::new(offline),
            quitting: AtomicBool::new(false),
        }
    }

    /// The host's status, or the shell's own account of why there is no host.
    pub fn status(&self) -> HostStatus {
        match self.host.get() {
            Some(host) => host.status(),
            None => lock(&self.offline).clone(),
        }
    }

    /// Records (and announces) why no host is linked.
    pub fn set_offline(&self, state: EngineState, message: &str) -> HostStatus {
        let status = {
            let mut offline = lock(&self.offline);
            *offline = offline_status(self.consent.get(), state, message);
            offline.clone()
        };
        if !self.host.is_linked() {
            self.send(UiEvent::HostStatus(Box::new(status.clone())));
        }
        status
    }

    /// The consent changed while no host is linked: the reported status follows it.
    pub fn refresh_offline_consent(&self) -> HostStatus {
        let status = {
            let mut offline = lock(&self.offline);
            offline.consent = self.consent.get();
            offline.clone()
        };
        self.send(UiEvent::HostStatus(Box::new(status.clone())));
        status
    }

    /// Forwards a request to the engine through the host.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, BridgeError> {
        let host = self
            .host
            .get()
            .ok_or_else(|| BridgeError::engine_unavailable(HOST_NOT_RUNNING))?;
        host.call(method, params).await.map_err(BridgeError::from)
    }

    pub fn send(&self, event: UiEvent) {
        bridge::send(&self.events, event);
    }

    pub fn warn(&self, warning: Warning, sticky: bool) {
        self.send(UiEvent::Warning { warning, sticky });
    }

    /// Marks the shutdown as started; true only for the first caller.
    pub fn begin_quit(&self) -> bool {
        !self.quitting.swap(true, Ordering::SeqCst)
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }
}

fn offline_status(consent: Consent, state: EngineState, message: &str) -> HostStatus {
    HostStatus {
        engine: EngineStatus {
            state,
            message: Some(message.to_string()),
            version: None,
        },
        consent,
        capture_active: false,
        mic_active: false,
        control_task_id: None,
        input_monitor_armed: false,
        paused_task_id: None,
        last_interrupt: None,
    }
}

/// Runs window and menu work off the async workers (those calls wait for the UI thread).
pub async fn on_blocking_thread(work: impl FnOnce() + Send + 'static) {
    if let Err(error) = tauri::async_runtime::spawn_blocking(work).await {
        tracing::warn!("a UI task failed: {error}");
    }
}

pub fn setup(app: &mut App) -> Result<(), Box<dyn Error>> {
    let handle = app.handle().clone();
    let dir = app.path().app_config_dir()?;
    let config_file = JsonFile::new(dir.join(CONFIG_FILE));
    let consent_file = JsonFile::new(dir.join(CONSENT_FILE));
    let loaded_config = store::load_config(&config_file);
    let loaded_consent = store::load_consent(&consent_file);

    let (events, receiver) = mpsc::unbounded_channel();
    let shell = Arc::new(Shell::new(
        ConfigStore::new(config_file, loaded_config.value),
        ConsentStore::new(consent_file, loaded_consent.value),
        events,
    ));
    app.manage(Arc::clone(&shell));
    for (code, problem) in [
        ("config_reset", loaded_config.problem),
        ("consent_reset", loaded_consent.problem),
    ] {
        if let Some(problem) = problem {
            shell.warn(Warning::new(code, problem), true);
        }
    }
    tauri::async_runtime::spawn(worker::run(handle.clone(), Arc::clone(&shell), receiver));

    let config = shell.config.get();
    app_windows::create_main(&handle)?;
    app_windows::create_assistant(&handle, &shell, config.assistant_position)?;
    overlay_windows::sync(&handle, &shell)?;
    let tray = tray::create(&handle, i18n::current(config.language))?;
    *lock(&shell.tray) = Some(tray);

    // Setup runs on the main thread, where the macOS adapter must be created.
    host_link::prepare(app);
    host_link::launch(&handle, &shell);
    Ok(())
}
