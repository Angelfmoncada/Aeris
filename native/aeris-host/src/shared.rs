//! Shared host state and the reactions that must stay consistent across the engine link, the
//! executor, the UI and the OS event thread (stop, pause, takeover, task lifecycle).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use aeris_platform::store::{IdGen, Recent};
use aeris_platform::{Desktop, HostPolicy, InterruptState, Refusal};
use aeris_protocol::rpc::{RpcError, UNAVAILABLE};
use aeris_protocol::{ElementSnapshot, InterruptKind, Mode, UserInterrupt, methods};
use serde_json::{Map, Value};
use tokio::sync::{broadcast, watch};

use crate::api::{
    CaptureTarget, Consent, EngineState, EngineStatus, HostStatus, LastInterrupt, UiBridge,
};
use crate::link::Peer;
use crate::perception::{Baseline, FrameRecord};

/// The screen counts as "being captured" for this long after the last capture.
pub(crate) const CAPTURE_INDICATOR_MS: f64 = 3000.0;
const FRAMES_KEPT: usize = 12;
const SNAPSHOTS_KEPT: usize = 8;
const BASELINES_KEPT: usize = 16;

pub(crate) fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Pending questions to the user end when this arrives.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Stop {
    All,
    Task(String),
}

/// Whether the engine's privacy settings (excluded apps) are known for this connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Privacy {
    Pending,
    Ready,
    Failed,
}

const PRIVACY_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ActiveTask {
    pub task_id: String,
    pub mode: Mode,
}

pub(crate) struct State {
    pub policy: HostPolicy,
    pub interrupts: InterruptState,
    pub consent: Consent,
    pub capture_target: CaptureTarget,
    pub frames: Recent<FrameRecord>,
    pub frame_ids: IdGen,
    pub snapshots: Recent<ElementSnapshot>,
    pub baselines: VecDeque<Baseline>,
    pub last_capture_ms: f64,
    /// Some Aeris window could not be excluded from capture: mask Aeris windows in frames.
    pub exclusion_failed: bool,
    pub active: Option<ActiveTask>,
    pub monitor_armed: bool,
    pub engine: EngineStatus,
    pub mic_active: bool,
    pub last_interrupt: Option<LastInterrupt>,
    published: Option<HostStatus>,
    /// Last host.state fields sent to the engine (only changes are sent).
    pub sent_state: Map<String, Value>,
}

impl State {
    pub fn capture_active(&self, now: f64) -> bool {
        self.last_capture_ms > 0.0 && now - self.last_capture_ms < CAPTURE_INDICATOR_MS
    }

    pub fn status(&self, now: f64) -> HostStatus {
        HostStatus {
            engine: self.engine.clone(),
            consent: self.consent,
            capture_active: self.capture_active(now),
            mic_active: self.mic_active,
            control_task_id: self.interrupts.control_task().map(str::to_string),
            input_monitor_armed: self.monitor_armed,
            paused_task_id: self.interrupts.paused_task().map(str::to_string),
            last_interrupt: self.last_interrupt.clone(),
        }
    }

    pub fn push_baseline(&mut self, baseline: Baseline) {
        self.baselines.push_back(baseline);
        while self.baselines.len() > BASELINES_KEPT {
            self.baselines.pop_front();
        }
    }
}

pub(crate) struct Core {
    pub desktop: Arc<dyn Desktop>,
    pub ui: Arc<dyn UiBridge>,
    state: Mutex<State>,
    link: Mutex<Option<Arc<Peer>>>,
    /// One action at a time: real input must never interleave.
    pub exec_lock: tokio::sync::Mutex<()>,
    pub stops: broadcast::Sender<Stop>,
    pub privacy: watch::Sender<Privacy>,
    /// Serializes arming/disarming the input monitor (blocking calls).
    monitor_lock: Mutex<()>,
    /// The microphone stream, if one is open.
    pub voice: crate::voice::Voice,
    /// Engine speech being played.
    pub speaker: crate::speaker::Speaker,
}

impl Core {
    pub fn new(
        desktop: Arc<dyn Desktop>,
        ui: Arc<dyn UiBridge>,
        consent: Consent,
        capture_target: CaptureTarget,
    ) -> Self {
        let (stops, _) = broadcast::channel(32);
        let (privacy, _) = watch::channel(Privacy::Pending);
        let status = HostStatus::initial(consent);
        Self {
            desktop,
            ui,
            state: Mutex::new(State {
                policy: HostPolicy::new([std::process::id()]),
                interrupts: InterruptState::default(),
                consent,
                capture_target,
                frames: Recent::new(FRAMES_KEPT),
                frame_ids: IdGen::new('f', 12),
                snapshots: Recent::new(SNAPSHOTS_KEPT),
                baselines: VecDeque::new(),
                last_capture_ms: 0.0,
                exclusion_failed: false,
                active: None,
                monitor_armed: false,
                engine: status.engine.clone(),
                mic_active: false,
                last_interrupt: None,
                published: None,
                sent_state: Map::new(),
            }),
            link: Mutex::new(None),
            exec_lock: tokio::sync::Mutex::new(()),
            stops,
            privacy,
            monitor_lock: Mutex::new(()),
            voice: crate::voice::Voice::default(),
            speaker: crate::speaker::Speaker::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock must not disable the safety state: keep using it.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.lock())
    }

    pub fn peer(&self) -> Option<Arc<Peer>> {
        let link = self.link.lock().unwrap_or_else(|p| p.into_inner());
        link.as_ref().filter(|p| !p.is_closed()).cloned()
    }

    pub fn set_peer(&self, peer: Option<Arc<Peer>>) {
        *self.link.lock().unwrap_or_else(|p| p.into_inner()) = peer;
    }

    pub fn status(&self) -> HostStatus {
        self.lock().status(now_ms())
    }

    /// Tell the UI when the status changed (never while holding the state lock).
    pub fn publish(&self) {
        let changed = {
            let mut state = self.lock();
            let status = state.status(now_ms());
            if state.published.as_ref() == Some(&status) {
                None
            } else {
                state.published = Some(status.clone());
                Some(status)
            }
        };
        if let Some(status) = changed {
            self.ui.host_status(&status);
        }
    }

    pub fn set_engine(&self, state: EngineState, message: Option<String>, version: Option<String>) {
        self.with(|s| {
            s.engine = EngineStatus {
                state,
                message,
                version,
            }
        });
        self.publish();
    }

    /// Nothing is observed or done until the user's exclusions are known (fail closed).
    pub async fn privacy_ready(&self) -> Result<(), RpcError> {
        let mut rx = self.privacy.subscribe();
        let state = tokio::time::timeout(PRIVACY_WAIT, rx.wait_for(|p| *p != Privacy::Pending))
            .await
            .ok()
            .and_then(Result::ok)
            .map(|p| *p);
        match state {
            Some(Privacy::Ready) => Ok(()),
            Some(_) => Err(RpcError::new(
                UNAVAILABLE,
                "the privacy settings could not be read; Aeris does not look at or touch the screen without them",
            )),
            None => Err(RpcError::new(
                UNAVAILABLE,
                "the privacy settings are not loaded yet",
            )),
        }
    }

    /// Emergency stop latch and takeover pause for a task.
    pub fn check_task(&self, task_id: &str) -> Result<(), Refusal> {
        self.lock().interrupts.check(now_ms(), task_id)
    }

    pub fn control_granted(&self, task_id: &str) -> bool {
        self.lock().interrupts.control_granted(task_id)
    }

    pub async fn notify_engine(&self, method: &str, params: Value) {
        if let Some(peer) = self.peer()
            && let Err(e) = peer.notify(method, &params).await
        {
            tracing::debug!("could not notify the engine ({method}): {e}");
        }
    }

    /// Arm or disarm the physical-input monitor. Blocking: call from a blocking context.
    pub fn set_monitor(&self, armed: bool) -> Result<(), String> {
        let _serial = self.monitor_lock.lock().unwrap_or_else(|p| p.into_inner());
        let result = self.desktop.arm_input_monitor(armed).map_err(|e| e.message);
        self.with(|s| s.monitor_armed = armed && result.is_ok());
        result
    }

    /// Disarm when no task holds a Control grant any more.
    pub async fn disarm_if_idle(self: &Arc<Self>) {
        let needed = self.with(|s| s.interrupts.control_task().is_some());
        let armed = self.with(|s| s.monitor_armed);
        if armed && !needed {
            let core = Arc::clone(self);
            let _ = tokio::task::spawn_blocking(move || core.set_monitor(false)).await;
        }
        self.publish();
    }

    fn record_interrupt(&self, kind: &str, task_id: Option<String>, released: Vec<String>) {
        self.with(|s| {
            s.last_interrupt = Some(LastInterrupt {
                kind: kind.to_string(),
                at_ms: now_ms(),
                task_id,
                released,
            })
        });
    }

    /// Stop everything now: latch, release held input, silence speech, end questions, tell the
    /// engine. Works without an engine connection. `label` is what the UI shows (stop_hotkey,
    /// escape, stop_button).
    pub async fn emergency_stop(self: &Arc<Self>, kind: InterruptKind, label: &str) {
        let task = self.latch_stop();
        self.finish_stop(task, kind, label).await;
    }

    /// The synchronous part of a stop: from here on no action of the task runs.
    pub fn latch_stop(&self) -> Option<String> {
        self.with(|s| {
            let task = s
                .active
                .as_ref()
                .map(|t| t.task_id.clone())
                .or_else(|| s.interrupts.control_task().map(str::to_string));
            s.interrupts.emergency_stop(now_ms(), task.as_deref());
            task
        })
    }

    pub async fn finish_stop(
        self: &Arc<Self>,
        task: Option<String>,
        kind: InterruptKind,
        label: &str,
    ) {
        // The engine only sees `kind` (the UI button and the tray also send stop_hotkey), so the
        // host log is where the real source of a stop shows.
        tracing::info!(source = label, task = task.as_deref(), "emergency stop");
        // Silence first: cutting speech does not wait for the blocking release below.
        self.speaker.cut(None);
        let desktop = Arc::clone(&self.desktop);
        let released = tokio::task::spawn_blocking(move || {
            desktop.stop_speaking();
            desktop.release_all()
        })
        .await
        .unwrap_or_default();
        let _ = self.stops.send(Stop::All);
        crate::voice::abort(self).await;
        self.disarm_if_idle().await;
        let interrupt = UserInterrupt {
            kind,
            released: released.clone(),
        };
        self.notify_engine(methods::USER_INTERRUPT, to_json(&interrupt))
            .await;
        self.record_interrupt(label, task, released);
        self.publish();
        self.send_state_now().await;
    }

    /// Pause hotkey: pause the active task, or resume it when it is paused (like the engine).
    pub async fn toggle_pause(self: &Arc<Self>) {
        let Some(task) = self.with(|s| s.active.as_ref().map(|t| t.task_id.clone())) else {
            return;
        };
        let paused = self.with(|s| {
            if s.interrupts.is_paused(&task) {
                s.interrupts.resume(&task);
                false
            } else {
                s.interrupts.takeover(Some(&task));
                true
            }
        });
        let released = if paused {
            let desktop = Arc::clone(&self.desktop);
            tokio::task::spawn_blocking(move || desktop.release_all())
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let interrupt = UserInterrupt {
            kind: InterruptKind::PauseHotkey,
            released: released.clone(),
        };
        self.notify_engine(methods::USER_INTERRUPT, to_json(&interrupt))
            .await;
        let kind = if paused { "pause_hotkey" } else { "resume" };
        self.record_interrupt(kind, Some(task), released);
        self.publish();
    }

    /// Physical input while a Control task runs: the user takes the mouse/keyboard back.
    pub async fn on_user_input(self: &Arc<Self>) {
        let task = self.with(|s| {
            let task = s.interrupts.control_task()?.to_string();
            if s.interrupts.is_paused(&task) {
                return None;
            }
            s.interrupts.takeover(Some(&task));
            Some(task)
        });
        let Some(task) = task else {
            return;
        };
        let desktop = Arc::clone(&self.desktop);
        let released = tokio::task::spawn_blocking(move || desktop.release_all())
            .await
            .unwrap_or_default();
        let interrupt = UserInterrupt {
            kind: InterruptKind::Takeover,
            released: released.clone(),
        };
        self.notify_engine(methods::USER_INTERRUPT, to_json(&interrupt))
            .await;
        self.record_interrupt("takeover", Some(task), released);
        self.publish();
    }

    /// A person resumed a paused task from the UI.
    pub fn resume(&self, task_id: &str) {
        self.with(|s| s.interrupts.resume(task_id));
        self.record_interrupt("resume", Some(task_id.to_string()), Vec::new());
        self.publish();
    }

    /// The engine reported a task's state: track the active task and end what belongs to it.
    pub async fn on_task_updated(self: &Arc<Self>, params: &Value) {
        let Some(task_id) = params.get("task_id").and_then(Value::as_str) else {
            return;
        };
        let state = params.get("state").and_then(Value::as_str).unwrap_or("");
        let mode = params
            .get("mode")
            .cloned()
            .and_then(|m| serde_json::from_value::<Mode>(m).ok());
        if matches!(state, "completed" | "failed" | "cancelled") {
            self.with(|s| {
                s.interrupts.task_finished(task_id);
                if s.active.as_ref().is_some_and(|t| t.task_id == task_id) {
                    s.active = None;
                }
            });
            let _ = self.stops.send(Stop::Task(task_id.to_string()));
            self.disarm_if_idle().await;
            self.send_state_now().await;
        } else if let Some(mode) = mode {
            self.with(|s| {
                s.active = Some(ActiveTask {
                    task_id: task_id.to_string(),
                    mode,
                })
            });
            self.publish();
        }
    }

    /// The engine link ended: nothing it asked for may continue.
    pub async fn on_disconnected(self: &Arc<Self>) {
        self.with(|s| {
            s.interrupts.revoke_control();
            s.active = None;
            s.sent_state.clear();
        });
        let _ = self.stops.send(Stop::All);
        self.speaker.cut(None);
        // The next engine numbers its speech streams from the start again.
        self.speaker.reset();
        crate::voice::abort(self).await;
        let desktop = Arc::clone(&self.desktop);
        let _ = tokio::task::spawn_blocking(move || desktop.release_all()).await;
        self.disarm_if_idle().await;
    }

    /// Send the fields of host.state that changed (all of them after a reconnect).
    pub async fn send_state_now(self: &Arc<Self>) {
        let Some(peer) = self.peer() else {
            return;
        };
        let core = Arc::clone(self);
        let full = tokio::task::spawn_blocking(move || crate::perception::host_state(&core))
            .await
            .ok();
        let Some(Value::Object(full)) = full else {
            return;
        };
        let changes = self.with(|s| {
            let mut changes = Map::new();
            for (key, value) in &full {
                if key == "cursor" {
                    continue;
                }
                if s.sent_state.get(key) != Some(value) {
                    changes.insert(key.clone(), value.clone());
                }
            }
            if !changes.is_empty() {
                if let Some(cursor) = full.get("cursor") {
                    changes.insert("cursor".into(), cursor.clone());
                }
                s.sent_state.extend(changes.clone());
            }
            changes
        });
        if !changes.is_empty()
            && let Err(e) = peer
                .notify(methods::HOST_STATE, &Value::Object(changes))
                .await
        {
            tracing::debug!("could not send host.state: {e}");
        }
    }
}

/// Serialize protocol payloads (these types always serialize).
pub(crate) fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}
