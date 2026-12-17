//! Host invariants. They hold whatever the engine asks: the engine's safety engine is one layer,
//! this is the other, and it fails closed.

use std::collections::HashSet;

use aeris_protocol::{ActErrorCode, ActGuard, ActResult, ActStatus, Action, Mode, WindowInfo};

/// Why the host will not run (or finish) an action.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub status: ActStatus,
    pub code: ActErrorCode,
    pub message: String,
}

impl Refusal {
    pub fn new(status: ActStatus, code: ActErrorCode, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn refused(code: ActErrorCode, message: impl Into<String>) -> Self {
        Self::new(ActStatus::Refused, code, message)
    }

    pub fn stale(code: ActErrorCode, message: impl Into<String>) -> Self {
        Self::new(ActStatus::Stale, code, message)
    }

    pub fn failed(code: ActErrorCode, message: impl Into<String>) -> Self {
        Self::new(ActStatus::Failed, code, message)
    }

    pub fn needs_control(message: impl Into<String>) -> Self {
        Self::new(
            ActStatus::NeedsControl,
            ActErrorCode::ModeForbidden,
            message,
        )
    }

    pub fn to_result(&self, action_id: &str) -> ActResult {
        ActResult::error(action_id, self.status, self.code, self.message.clone())
    }
}

/// "C:\\Windows\\notepad.exe", "Notepad.EXE" and "notepad" all name the same app.
pub fn normalize_process(name: &str) -> String {
    let base = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(name)
        .trim()
        .to_lowercase();
    match base.strip_suffix(".exe") {
        Some(stem) => stem.to_string(),
        None => base,
    }
}

/// Which actions a mode allows before looking at targets.
pub fn mode_gate(mode: Mode, action: &Action, control_granted: bool) -> Result<(), Refusal> {
    match mode {
        Mode::Guide | Mode::Preview => {
            if matches!(action, Action::Wait { .. }) {
                Ok(())
            } else {
                Err(Refusal::refused(
                    ActErrorCode::ModeForbidden,
                    "nothing is executed in guide or preview mode",
                ))
            }
        }
        Mode::Background => Ok(()),
        Mode::Control if control_granted => Ok(()),
        Mode::Control => Err(Refusal::refused(
            ActErrorCode::ControlNotAuthorized,
            "the user has not authorized Control mode for this task",
        )),
    }
}

#[derive(Debug, Clone, Default)]
pub struct HostPolicy {
    excluded: HashSet<String>,
    own_pids: HashSet<u32>,
}

impl HostPolicy {
    pub fn new(own_pids: impl IntoIterator<Item = u32>) -> Self {
        Self {
            excluded: HashSet::new(),
            own_pids: own_pids.into_iter().collect(),
        }
    }

    pub fn set_excluded<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) {
        self.excluded = names
            .into_iter()
            .map(normalize_process)
            .filter(|n| !n.is_empty())
            .collect();
    }

    pub fn add_own_pid(&mut self, pid: u32) {
        self.own_pids.insert(pid);
    }

    pub fn is_own(&self, pid: u32) -> bool {
        self.own_pids.contains(&pid)
    }

    pub fn is_excluded(&self, process_name: &str) -> bool {
        self.excluded.contains(&normalize_process(process_name))
    }

    /// May Aeris act on this window at all? (own windows, excluded apps, integrity level)
    pub fn check_window(&self, window: &WindowInfo) -> Result<(), Refusal> {
        if self.is_own(window.app.pid) {
            return Err(Refusal::refused(
                ActErrorCode::AerisWindow,
                "that is an Aeris window",
            ));
        }
        if self.is_excluded(&window.app.process_name) {
            return Err(Refusal::refused(
                ActErrorCode::ExcludedApp,
                "the user excluded this app from Aeris",
            ));
        }
        match window.elevated {
            Some(false) => Ok(()),
            Some(true) => Err(Refusal::refused(
                ActErrorCode::ElevatedTarget,
                "the app runs with higher privileges; Windows blocks input from Aeris and Aeris does not bypass it",
            )),
            None => Err(Refusal::refused(
                ActErrorCode::ElevatedTarget,
                "the privilege level of the target app could not be verified",
            )),
        }
    }

    /// Does the window under the action match what the engine observed and the task's scope?
    /// `guard_pid` is the process of the guard's window (None when it no longer exists).
    pub fn check_guard(
        &self,
        window: &WindowInfo,
        guard: &ActGuard,
        guard_pid: Option<u32>,
    ) -> Result<(), Refusal> {
        if !guard.allowed_processes.is_empty() {
            let process = normalize_process(&window.app.process_name);
            if !guard
                .allowed_processes
                .iter()
                .any(|p| normalize_process(p) == process)
            {
                return Err(Refusal::refused(
                    ActErrorCode::OffTarget,
                    format!("{} is not part of this task", window.app.process_name),
                ));
            }
        }
        if let Some(expected) = guard.window_id.as_deref()
            && expected != window.window_id
        {
            // Menus and dialogs of the same app are separate top-level windows: same process is fine.
            match guard_pid {
                Some(pid) if pid == window.app.pid => {}
                Some(_) => {
                    return Err(Refusal::stale(
                        ActErrorCode::OffTarget,
                        "another window is in front of the observed one",
                    ));
                }
                None => {
                    return Err(Refusal::stale(
                        ActErrorCode::OffTarget,
                        "the observed window is gone",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Emergency stop latch, takeover pause and the per-task Control grant.
#[derive(Debug, Default)]
pub struct InterruptState {
    stopped_tasks: HashSet<String>,
    stopped_until_ms: f64,
    paused_task: Option<String>,
    control_task: Option<String>,
}

/// After an emergency stop nothing runs for this long, even for tasks the host has not heard of.
pub const STOP_GRACE_MS: f64 = 1500.0;

impl InterruptState {
    pub fn emergency_stop(&mut self, now_ms: f64, active_task: Option<&str>) {
        if let Some(task) = active_task {
            self.stopped_tasks.insert(task.to_string());
        }
        self.stopped_until_ms = now_ms + STOP_GRACE_MS;
        self.control_task = None;
        self.paused_task = None;
    }

    pub fn takeover(&mut self, task: Option<&str>) {
        if let Some(task) = task {
            self.paused_task = Some(task.to_string());
        }
    }

    pub fn resume(&mut self, task: &str) {
        if self.paused_task.as_deref() == Some(task) {
            self.paused_task = None;
        }
    }

    pub fn is_paused(&self, task: &str) -> bool {
        self.paused_task.as_deref() == Some(task)
    }

    pub fn paused_task(&self) -> Option<&str> {
        self.paused_task.as_deref()
    }

    pub fn grant_control(&mut self, task: &str) {
        self.control_task = Some(task.to_string());
    }

    pub fn revoke_control(&mut self) {
        self.control_task = None;
    }

    pub fn control_granted(&self, task: &str) -> bool {
        self.control_task.as_deref() == Some(task)
    }

    pub fn control_task(&self) -> Option<&str> {
        self.control_task.as_deref()
    }

    /// A task ended: forget its grant and pause.
    pub fn task_finished(&mut self, task: &str) {
        if self.control_task.as_deref() == Some(task) {
            self.control_task = None;
        }
        self.resume(task);
    }

    pub fn check(&self, now_ms: f64, task: &str) -> Result<(), Refusal> {
        if self.stopped_tasks.contains(task) || now_ms < self.stopped_until_ms {
            return Err(Refusal::failed(
                ActErrorCode::EmergencyStopped,
                "stopped by the user",
            ));
        }
        if self.is_paused(task) {
            return Err(Refusal::failed(
                ActErrorCode::UserInterrupted,
                "the user took over the mouse/keyboard; the task is paused",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aeris_protocol::{AppIdentity, Rect};

    fn window(id: &str, pid: u32, process: &str, elevated: Option<bool>) -> WindowInfo {
        WindowInfo {
            window_id: id.into(),
            app: AppIdentity {
                pid,
                process_name: process.into(),
                ..Default::default()
            },
            bounds: Rect::new(0.0, 0.0, 100.0, 100.0),
            elevated,
            ..Default::default()
        }
    }

    fn wait() -> Action {
        Action::Wait { ms: 10 }
    }

    fn key() -> Action {
        Action::Key {
            keys: "ctrl+s".into(),
            repeat: 1,
        }
    }

    #[test]
    fn process_names_normalize() {
        assert_eq!(
            normalize_process("C:\\Windows\\System32\\Notepad.EXE"),
            "notepad"
        );
        assert_eq!(normalize_process("notepad.exe"), "notepad");
        assert_eq!(
            normalize_process("/Applications/TextEdit.app/Contents/MacOS/TextEdit"),
            "textedit"
        );
    }

    #[test]
    fn modes_gate_actions() {
        assert!(mode_gate(Mode::Guide, &wait(), false).is_ok());
        let refused = mode_gate(Mode::Guide, &key(), true).expect_err("guide never acts");
        assert_eq!(refused.code, ActErrorCode::ModeForbidden);
        assert!(mode_gate(Mode::Preview, &key(), true).is_err());
        assert!(mode_gate(Mode::Background, &key(), false).is_ok());
        let refused = mode_gate(Mode::Control, &key(), false).expect_err("needs the user's grant");
        assert_eq!(refused.code, ActErrorCode::ControlNotAuthorized);
        assert!(mode_gate(Mode::Control, &key(), true).is_ok());
    }

    #[test]
    fn windows_aeris_cannot_touch() {
        let mut policy = HostPolicy::new([7]);
        policy.set_excluded(["KeePass.exe", "1password"]);
        assert_eq!(
            policy
                .check_window(&window("w1", 7, "aeris.exe", Some(false)))
                .expect_err("own")
                .code,
            ActErrorCode::AerisWindow
        );
        assert_eq!(
            policy
                .check_window(&window("w2", 9, "keepass.exe", Some(false)))
                .expect_err("excluded")
                .code,
            ActErrorCode::ExcludedApp
        );
        assert_eq!(
            policy
                .check_window(&window("w3", 9, "regedit.exe", Some(true)))
                .expect_err("elevated")
                .code,
            ActErrorCode::ElevatedTarget
        );
        // unknown integrity fails closed
        assert!(
            policy
                .check_window(&window("w4", 9, "x.exe", None))
                .is_err()
        );
        assert!(
            policy
                .check_window(&window("w5", 9, "notepad.exe", Some(false)))
                .is_ok()
        );
    }

    #[test]
    fn guard_checks_scope_and_window() {
        let policy = HostPolicy::new([]);
        let guard = ActGuard {
            window_id: Some("w1".into()),
            allowed_processes: vec!["notepad.exe".into()],
        };
        let main = window("w1", 10, "Notepad.exe", Some(false));
        assert!(policy.check_guard(&main, &guard, Some(10)).is_ok());
        // a menu or dialog of the same process is fine
        assert!(
            policy
                .check_guard(
                    &window("w9", 10, "notepad.exe", Some(false)),
                    &guard,
                    Some(10)
                )
                .is_ok()
        );
        // another app popped up in front: re-observe
        let other = window("w7", 11, "notepad.exe", Some(false));
        assert_eq!(
            policy
                .check_guard(&other, &guard, Some(10))
                .expect_err("stale")
                .status,
            ActStatus::Stale
        );
        assert_eq!(
            policy
                .check_guard(
                    &main,
                    &ActGuard {
                        window_id: Some("w2".into()),
                        ..guard.clone()
                    },
                    None
                )
                .expect_err("gone")
                .status,
            ActStatus::Stale
        );
        // out of the task's scope
        let calc = window("w1", 10, "calc.exe", Some(false));
        let refused = policy
            .check_guard(&calc, &guard, Some(10))
            .expect_err("scope");
        assert_eq!(
            (refused.status, refused.code),
            (ActStatus::Refused, ActErrorCode::OffTarget)
        );
        assert!(
            policy
                .check_guard(&calc, &ActGuard::default(), None)
                .is_ok()
        );
    }

    #[test]
    fn interrupts_stop_pause_and_grant() {
        let mut s = InterruptState::default();
        s.grant_control("t1");
        assert!(s.control_granted("t1"));
        assert!(!s.control_granted("t2"));
        s.takeover(Some("t1"));
        assert_eq!(
            s.check(0.0, "t1").expect_err("paused").code,
            ActErrorCode::UserInterrupted
        );
        assert!(
            s.control_granted("t1"),
            "a takeover pauses; it does not revoke the grant"
        );
        s.resume("t1");
        assert!(s.check(0.0, "t1").is_ok());
        s.emergency_stop(1000.0, Some("t1"));
        assert!(!s.control_granted("t1"));
        assert_eq!(
            s.check(1000.0, "t1").expect_err("stopped").code,
            ActErrorCode::EmergencyStopped
        );
        assert!(
            s.check(1000.0 + STOP_GRACE_MS - 1.0, "t9").is_err(),
            "grace period covers unknown tasks"
        );
        assert!(s.check(1000.0 + STOP_GRACE_MS, "t9").is_ok());
        assert!(
            s.check(99_999.0, "t1").is_err(),
            "a stopped task stays stopped"
        );
        s.grant_control("t2");
        s.task_finished("t2");
        assert!(s.control_task().is_none());
    }
}
