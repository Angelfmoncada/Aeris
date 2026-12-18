//! Warnings the UI shows until the user closes them (`aeris://warning`). "Sticky" warnings are
//! found while pages may still be loading (settings reset, shortcuts or capture exclusion that
//! failed at startup): they are kept and replayed once to each window after its page loads, on
//! its first `host_status` call.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

const MAX_KEPT: usize = 32;
const MAX_CODE_CHARS: usize = 64;
const MAX_MESSAGE_CHARS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Warning {
    pub code: String,
    pub message: String,
}

impl Warning {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into().chars().take(MAX_MESSAGE_CHARS).collect(),
        }
    }

    /// The host's `host.warning {code, message}`; a malformed one still reaches the user.
    pub fn from_host(params: &Value) -> Self {
        let code = params
            .get("code")
            .and_then(Value::as_str)
            .filter(|code| is_valid_code(code))
            .unwrap_or("host_warning");
        let message = params
            .get("message")
            .and_then(Value::as_str)
            .filter(|message| !message.trim().is_empty())
            .unwrap_or("The native host reported a problem.");
        Self::new(code, message)
    }
}

fn is_valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= MAX_CODE_CHARS
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[derive(Debug, Default)]
pub struct StickyWarnings {
    kept: Vec<Warning>,
    replayed: BTreeSet<String>,
}

impl StickyWarnings {
    /// Keeps a warning. Returns the windows that already got the replay and must be told now
    /// (the others will get it with their replay). A repeated warning is not sent again.
    pub fn add(&mut self, warning: Warning) -> Vec<String> {
        if self.kept.contains(&warning) {
            return Vec::new();
        }
        if self.kept.len() == MAX_KEPT {
            self.kept.remove(0);
        }
        self.kept.push(warning);
        self.replayed.iter().cloned().collect()
    }

    /// A page started loading in `label`: its next `host_status` call gets the replay again.
    pub fn page_loading(&mut self, label: &str) {
        self.replayed.remove(label);
    }

    /// The warnings to replay to `label`, once per page load.
    pub fn take_replay(&mut self, label: &str) -> Vec<Warning> {
        if self.replayed.insert(label.to_string()) {
            self.kept.clone()
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn warning(n: usize) -> Warning {
        Warning::new("hotkey_unavailable", format!("shortcut {n} is taken"))
    }

    #[test]
    fn replays_once_per_page_load() {
        let mut sticky = StickyWarnings::default();
        assert!(
            sticky.add(warning(1)).is_empty(),
            "no window has loaded yet"
        );
        assert_eq!(sticky.take_replay("main"), vec![warning(1)]);
        assert!(sticky.take_replay("main").is_empty());
        assert_eq!(sticky.add(warning(2)), vec!["main".to_string()]);
        assert_eq!(
            sticky.take_replay("assistant"),
            vec![warning(1), warning(2)]
        );
        sticky.page_loading("main");
        assert_eq!(sticky.take_replay("main"), vec![warning(1), warning(2)]);
    }

    #[test]
    fn repeats_are_ignored_and_the_buffer_is_bounded() {
        let mut sticky = StickyWarnings::default();
        sticky.take_replay("main");
        assert_eq!(sticky.add(warning(1)), vec!["main".to_string()]);
        assert!(sticky.add(warning(1)).is_empty());
        for n in 2..=40 {
            sticky.add(warning(n));
        }
        sticky.page_loading("main");
        let replay = sticky.take_replay("main");
        assert_eq!(replay.len(), MAX_KEPT);
        assert_eq!(replay.last(), Some(&warning(40)));
    }

    #[test]
    fn host_warnings_are_sanitized() {
        assert_eq!(
            Warning::from_host(&json!({"code": "input_monitor_failed", "message": "no hook"})),
            Warning::new("input_monitor_failed", "no hook")
        );
        let odd = Warning::from_host(&json!({"code": "Bad Code!", "message": ""}));
        assert_eq!(odd.code, "host_warning");
        assert_eq!(odd.message, "The native host reported a problem.");
        assert_eq!(
            Warning::new("x", "y".repeat(5000)).message.len(),
            MAX_MESSAGE_CHARS
        );
        assert_eq!(
            serde_json::to_value(Warning::new("config_reset", "m")).unwrap(),
            json!({"code": "config_reset", "message": "m"})
        );
    }
}
