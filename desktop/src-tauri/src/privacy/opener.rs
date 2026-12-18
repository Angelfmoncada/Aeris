//! Opening a System Settings pane with the system's `open` tool: one opener at a time, never
//! waited for beyond a limit, and never left running after its call. Built everywhere so it is
//! tested everywhere; only macOS opens anything with it.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::io;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::process::Command;

use crate::error::BridgeError;

/// How long a killed opener may take to go away before the call stops waiting for it.
const KILL_WAIT: Duration = Duration::from_secs(2);

/// Marks an opener as running while it lives; dropping it frees the place.
struct Opening<'a>(&'a AtomicBool);

impl<'a> Opening<'a> {
    /// `None` while another opener runs.
    fn start(busy: &'a AtomicBool) -> Option<Self> {
        busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self(busy))
    }
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// What became of an opener that started.
#[derive(Debug)]
enum Run {
    Exited(ExitStatus),
    /// Still running at the limit: it was killed and waited for. `pid` names that process.
    Stopped {
        pid: Option<u32>,
    },
}

/// Runs `command` without input or output and waits at most `limit` for it. A process still
/// running at the limit is killed and waited for; one whose call is dropped first is killed too
/// (`kill_on_drop`). Either way no opener outlives its call.
async fn run_bounded(mut command: Command, limit: Duration) -> io::Result<Run> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let pid = child.id();
    if let Ok(status) = tokio::time::timeout(limit, child.wait()).await {
        return status.map(Run::Exited);
    }
    // `kill` sends the kill and then waits until the process is gone.
    match tokio::time::timeout(KILL_WAIT, child.kill()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(?pid, "the opener could not be stopped: {error}"),
        Err(_) => tracing::warn!(?pid, "the stopped opener did not go away in time"),
    }
    Ok(Run::Stopped { pid })
}

/// Opens a System Settings address by running `command`: one opener at a time (`busy` is set
/// while one runs), waiting at most `limit` for it.
pub async fn run(busy: &AtomicBool, command: Command, limit: Duration) -> Result<(), BridgeError> {
    let Some(_opening) = Opening::start(busy) else {
        return Err(BridgeError::invalid_params(
            "System Settings is already opening",
        ));
    };
    match run_bounded(command, limit).await {
        Ok(Run::Exited(status)) if status.success() => Ok(()),
        Ok(Run::Exited(status)) => Err(BridgeError::internal(format!(
            "System Settings could not be opened ({status})"
        ))),
        Ok(Run::Stopped { pid }) => {
            tracing::warn!(
                ?pid,
                "System Settings did not open within {limit:?}; stopped it"
            );
            Err(BridgeError::timeout("System Settings did not open in time"))
        }
        Err(error) => Err(BridgeError::internal(format!(
            "System Settings could not be opened: {error}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::error::BridgeErrorCode;

    /// A program that keeps running for about 30 s, and the arguments that make it do so.
    #[cfg(windows)]
    const LINGERING: (&str, &[&str]) = ("ping", &["-n", "30", "127.0.0.1"]);
    #[cfg(unix)]
    const LINGERING: (&str, &[&str]) = ("sleep", &["30"]);

    fn lingering() -> Command {
        let mut command = Command::new(LINGERING.0);
        command.args(LINGERING.1);
        command
    }

    #[cfg(windows)]
    fn exiting(code: u8) -> Command {
        let mut command = Command::new("cmd");
        command.args(["/C", "exit", &code.to_string()]);
        command
    }

    #[cfg(unix)]
    fn exiting(code: u8) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", &format!("exit {code}")]);
        command
    }

    /// Whether the lingering program still runs under `pid` (asked of the system, not of us).
    fn still_running(pid: u32) -> bool {
        #[cfg(windows)]
        let listed = std::process::Command::new("tasklist")
            .args([
                "/FI",
                &format!("PID eq {pid}"),
                "/FI",
                "IMAGENAME eq PING.EXE",
            ])
            .args(["/NH", "/FO", "CSV"])
            .output()
            .unwrap();
        #[cfg(unix)]
        let listed = std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "comm="])
            .output()
            .unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        if cfg!(windows) {
            listed.contains(&format!("\"{pid}\""))
        } else {
            listed.contains(LINGERING.0)
        }
    }

    #[test]
    fn the_running_check_sees_a_live_process_and_not_a_dead_one() {
        let mut probe = std::process::Command::new(LINGERING.0)
            .args(LINGERING.1)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert!(still_running(probe.id()));
        probe.kill().unwrap();
        probe.wait().unwrap();
        assert!(!still_running(probe.id()));
    }

    #[tokio::test]
    async fn a_lingering_opener_is_gone_after_the_limit() {
        let started = Instant::now();
        let stopped = run_bounded(lingering(), Duration::from_millis(300))
            .await
            .unwrap();
        let Run::Stopped { pid: Some(pid) } = stopped else {
            panic!("expected the opener to be stopped, got {stopped:?}");
        };
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the call ended at the limit, not when the program would have"
        );
        assert!(!still_running(pid), "the opener process {pid} is gone");

        let busy = AtomicBool::new(false);
        let late = run(&busy, lingering(), Duration::from_millis(300))
            .await
            .unwrap_err();
        assert_eq!(late.code, BridgeErrorCode::Timeout);
        assert!(!busy.load(Ordering::Acquire), "the place is free again");
    }

    #[tokio::test]
    async fn openers_that_end_report_how() {
        let busy = AtomicBool::new(false);
        let limit = Duration::from_secs(10);
        run(&busy, exiting(0), limit).await.unwrap();

        let refused = run(&busy, exiting(3), limit).await.unwrap_err();
        assert_eq!(refused.code, BridgeErrorCode::Internal);
        assert!(refused.message.contains("could not be opened"));

        let missing = run(&busy, Command::new("aeris-no-such-opener"), limit)
            .await
            .unwrap_err();
        assert_eq!(missing.code, BridgeErrorCode::Internal);
        assert!(!busy.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn only_one_opener_runs_at_a_time() {
        let busy = AtomicBool::new(false);
        let (first, second) =
            tokio::join!(run(&busy, lingering(), Duration::from_millis(500)), async {
                while !busy.load(Ordering::Acquire) {
                    tokio::task::yield_now().await;
                }
                run(&busy, exiting(0), Duration::from_secs(10)).await
            });
        assert_eq!(first.unwrap_err().code, BridgeErrorCode::Timeout);
        let refused = second.unwrap_err();
        assert_eq!(refused.code, BridgeErrorCode::InvalidParams);
        assert_eq!(refused.message, "System Settings is already opening");
        run(&busy, exiting(0), Duration::from_secs(10))
            .await
            .unwrap();
    }
}
