//! Follows `task.updated` (a `TaskSummary`) to know which task the tray's "Pause task" item
//! acts on.

use serde_json::Value;

const PAUSABLE: [&str; 3] = ["queued", "running", "waiting_user"];
const FINISHED: [&str; 3] = ["completed", "failed", "cancelled"];
const MAX_TASK_ID_CHARS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Tracked {
    task_id: String,
    state: String,
}

#[derive(Debug, Default)]
pub struct TaskTracker {
    current: Option<Tracked>,
}

impl TaskTracker {
    /// Applies a `task.updated` notification and returns the task that can be paused now.
    pub fn update(&mut self, summary: &Value) -> Option<String> {
        let task_id = summary.get("task_id").and_then(Value::as_str);
        let state = summary.get("state").and_then(Value::as_str);
        if let (Some(task_id), Some(state)) = (task_id, state)
            && !task_id.is_empty()
            && task_id.chars().count() <= MAX_TASK_ID_CHARS
        {
            if FINISHED.contains(&state) {
                if self.current.as_ref().is_some_and(|t| t.task_id == task_id) {
                    self.current = None;
                }
            } else {
                self.current = Some(Tracked {
                    task_id: task_id.to_string(),
                    state: state.to_string(),
                });
            }
        }
        self.pausable_task()
    }

    pub fn pausable_task(&self) -> Option<String> {
        self.current
            .as_ref()
            .filter(|t| PAUSABLE.contains(&t.state.as_str()))
            .map(|t| t.task_id.clone())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn update(tracker: &mut TaskTracker, task_id: &str, state: &str) -> Option<String> {
        tracker.update(&json!({"task_id": task_id, "state": state, "text": "x"}))
    }

    #[test]
    fn follows_the_latest_active_task() {
        let mut tracker = TaskTracker::default();
        assert_eq!(update(&mut tracker, "t1", "queued"), Some("t1".into()));
        assert_eq!(update(&mut tracker, "t1", "running"), Some("t1".into()));
        assert_eq!(
            update(&mut tracker, "t1", "waiting_user"),
            Some("t1".into())
        );
        assert_eq!(update(&mut tracker, "t1", "paused"), None, "already paused");
        assert_eq!(update(&mut tracker, "t1", "running"), Some("t1".into()));
        assert_eq!(update(&mut tracker, "t1", "completed"), None);
    }

    #[test]
    fn another_tasks_end_does_not_clear_the_current_one() {
        let mut tracker = TaskTracker::default();
        update(&mut tracker, "t1", "running");
        assert_eq!(update(&mut tracker, "t0", "cancelled"), Some("t1".into()));
        assert_eq!(update(&mut tracker, "t2", "running"), Some("t2".into()));
        assert_eq!(update(&mut tracker, "t2", "failed"), None);
    }

    #[test]
    fn malformed_updates_change_nothing() {
        let mut tracker = TaskTracker::default();
        update(&mut tracker, "t1", "running");
        assert_eq!(
            tracker.update(&json!({"state": "completed"})),
            Some("t1".into())
        );
        assert_eq!(tracker.update(&json!([])), Some("t1".into()));
        assert_eq!(update(&mut tracker, "", "completed"), Some("t1".into()));
        assert_eq!(
            update(&mut tracker, &"x".repeat(65), "running"),
            Some("t1".into())
        );
    }
}
