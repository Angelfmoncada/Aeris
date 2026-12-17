//! The engine process: started with a fresh host token on stdin, coupled to the host's lifetime
//! (the engine exits when its stdin closes), restarted with backoff by the supervisor.

use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};

use crate::api::HostError;
use crate::config::EngineLaunch;

const READY_PREFIX: &str = "AERIS_READY ";
const READY_TIMEOUT: Duration = Duration::from_secs(90);
const STOP_GRACE: Duration = Duration::from_secs(4);
const MAX_LOG_LINE: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Ready {
    pub port: u16,
    pub pid: u32,
    pub version: String,
}

/// Parses `AERIS_READY {"port":..,"pid":..,"version":".."}`.
pub(crate) fn parse_ready(line: &str) -> Option<Ready> {
    let json = line.trim().strip_prefix(READY_PREFIX)?;
    let ready: Ready = serde_json::from_str(json).ok()?;
    (ready.port != 0 && ready.version.len() <= 32).then_some(ready)
}

/// Delay before restart attempt `failures` (1-based): 0.5 s doubling up to 15 s.
pub(crate) fn backoff(failures: u32) -> Duration {
    let step = failures.saturating_sub(1).min(5);
    Duration::from_millis((500u64 << step).min(15_000))
}

/// A fresh 256-bit host token from the OS random generator.
pub(crate) fn new_token() -> Result<String, HostError> {
    let mut failed = false;
    let token = aeris_protocol::auth::new_token(&mut |buf| {
        failed = getrandom::fill(buf).is_err();
    });
    if failed {
        return Err(HostError::Internal(
            "the system random generator is unavailable".into(),
        ));
    }
    Ok(token)
}

fn clip(line: &str) -> &str {
    if line.len() <= MAX_LOG_LINE {
        return line;
    }
    let mut cut = MAX_LOG_LINE;
    while !line.is_char_boundary(cut) {
        cut -= 1;
    }
    &line[..cut]
}

/// Forward the engine's log lines (already redacted by the engine) to the host's log.
fn drain<R: AsyncRead + Unpin + Send + 'static>(reader: R, stream: &'static str) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            tracing::info!(target: "aeris_engine", stream, "{}", clip(&line));
        }
    });
}

pub(crate) struct Sidecar {
    child: Child,
    stdin: Option<ChildStdin>,
    pub ready: Ready,
}

impl Sidecar {
    pub async fn spawn(
        launch: &EngineLaunch,
        data_dir: Option<&std::path::Path>,
        token: &str,
    ) -> Result<Self, HostError> {
        if launch.program.as_os_str().is_empty() {
            return Err(HostError::EngineUnavailable(
                "no engine program is configured".into(),
            ));
        }
        let mut cmd = Command::new(&launch.program);
        cmd.args(&launch.args)
            .env_remove("AERIS_HOST_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = &launch.cwd {
            cmd.current_dir(cwd);
        }
        for (key, value) in &launch.env {
            cmd.env(key, value);
        }
        if let Some(dir) = data_dir {
            cmd.env("AERIS_HOME", dir);
        }
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| {
            HostError::EngineUnavailable(format!("could not start the engine: {e}"))
        })?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| HostError::Internal("engine stdin is not available".into()))?;
        let line = format!("{{\"host_token\":\"{token}\"}}\n");
        let wrote = async {
            stdin.write_all(line.as_bytes()).await?;
            stdin.flush().await
        }
        .await;
        if let Err(e) = wrote {
            let _ = child.start_kill();
            return Err(HostError::EngineUnavailable(format!(
                "could not hand the session token to the engine: {e}"
            )));
        }
        if let Some(stderr) = child.stderr.take() {
            drain(stderr, "stderr");
        }
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| HostError::Internal("engine stdout is not available".into()))?;
        let mut lines = BufReader::new(stdout).lines();
        let waited = tokio::time::timeout(READY_TIMEOUT, async {
            loop {
                match lines.next_line().await {
                    Ok(Some(line)) => {
                        if let Some(ready) = parse_ready(&line) {
                            return Some(ready);
                        }
                        tracing::info!(target: "aeris_engine", stream = "stdout", "{}", clip(&line));
                    }
                    Ok(None) | Err(_) => return None,
                }
            }
        })
        .await;
        let ready = match waited {
            Ok(Some(ready)) => ready,
            Ok(None) => {
                let status = child.wait().await.ok();
                return Err(HostError::EngineUnavailable(match status {
                    Some(s) => format!("the engine stopped during startup ({s})"),
                    None => "the engine stopped during startup".into(),
                }));
            }
            Err(_) => {
                let _ = child.start_kill();
                return Err(HostError::EngineUnavailable(
                    "the engine did not start in time".into(),
                ));
            }
        };
        let rest = lines.into_inner();
        drain(rest, "stdout");
        tracing::info!(pid = ready.pid, port = ready.port, version = %ready.version, "engine ready");
        Ok(Self {
            child,
            stdin: Some(stdin),
            ready,
        })
    }

    /// Exit status if the process has ended.
    pub fn exited(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.to_string()),
            Ok(None) => None,
            Err(e) => Some(e.to_string()),
        }
    }

    /// Ask the engine to exit (stdin closes), then force it after a grace period.
    pub async fn stop(mut self) {
        drop(self.stdin.take());
        match tokio::time::timeout(STOP_GRACE, self.child.wait()).await {
            Ok(_) => {}
            Err(_) => {
                tracing::warn!("the engine did not exit in time; stopping it");
                let _ = self.child.kill().await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_line() {
        let ready = parse_ready(r#"AERIS_READY {"port": 51234, "pid": 77, "version": "0.1.0"}"#);
        assert_eq!(
            ready,
            Some(Ready {
                port: 51234,
                pid: 77,
                version: "0.1.0".into()
            })
        );
        assert_eq!(
            parse_ready(r#"AERIS_READY {"port": 0, "pid": 1, "version": "x"}"#),
            None
        );
        assert_eq!(parse_ready("INFO starting"), None);
        assert_eq!(parse_ready("AERIS_READY {broken"), None);
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(1), Duration::from_millis(500));
        assert_eq!(backoff(2), Duration::from_millis(1000));
        assert_eq!(backoff(4), Duration::from_millis(4000));
        assert_eq!(backoff(50), Duration::from_millis(15_000));
    }

    #[test]
    fn tokens_are_random_hex() {
        let a = new_token().unwrap_or_default();
        let b = new_token().unwrap_or_default();
        assert!(aeris_protocol::auth::is_hex64(&a));
        assert_ne!(a, b);
    }
}
