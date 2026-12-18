//! Questions waiting for a person: risky-step confirmations (`ui.confirm`) and Control-mode
//! requests (`ui.request_control`). Only an explicit answer from the UI resolves a question as
//! the user's; questions the host ends (`ui.dismiss`) or abandons resolve as dismissed.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::locks::lock;

/// How long a question must have been on screen before the shell accepts an approval. The UI
/// arms its approve button after 600 ms; the shell's own floor is a little lower so a person's
/// click right after the UI arms is never refused, while a script answering instantly is. A
/// denial is accepted at once.
pub const ARMING_DELAY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingKind {
    Confirm,
    Control,
}

impl PendingKind {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Confirm => "confirmation",
            Self::Control => "control request",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Approved,
    Denied,
    Dismissed,
}

/// Payload of `aeris://resolved`: closes the dialog in every window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Resolved {
    pub kind: PendingKind,
    pub id: String,
    pub outcome: Outcome,
}

/// The host's `ui.dismiss` notification.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Dismissal {
    pub kind: PendingKind,
    pub task_id: String,
    #[serde(default)]
    pub confirm_id: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AnswerError {
    /// No question with this id is waiting.
    Unknown,
    /// The question ended before the answer arrived; it is reported as dismissed.
    Ended(Resolved),
    /// An approval arrived before the question had been shown for [`ARMING_DELAY`]. The
    /// question stays open.
    TooSoon,
}

/// A confirmation reused the id of one that is still waiting. It is refused (never shown), so
/// the text on screen always belongs to the question that a click answers.
#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateId;

/// A registered question: the id the UI answers with and where the answer arrives.
#[derive(Debug)]
pub struct Ticket {
    pub kind: PendingKind,
    pub id: String,
    pub seq: u64,
    pub answer: oneshot::Receiver<bool>,
}

#[derive(Debug)]
struct Entry {
    task_id: String,
    seq: u64,
    reply: oneshot::Sender<bool>,
    /// When the question was put on screen (reset by [`PendingRequests::mark_shown`]).
    shown_at: Instant,
}

impl Entry {
    fn new(task_id: &str, seq: u64, reply: oneshot::Sender<bool>) -> Self {
        Self {
            task_id: task_id.to_string(),
            seq,
            reply,
            shown_at: Instant::now(),
        }
    }
}

#[derive(Debug, Default)]
struct Inner {
    confirms: HashMap<String, Entry>,
    controls: HashMap<String, Entry>,
    last_seq: u64,
}

impl Inner {
    fn next_seq(&mut self) -> u64 {
        self.last_seq += 1;
        self.last_seq
    }

    fn entries(&mut self, kind: PendingKind) -> &mut HashMap<String, Entry> {
        match kind {
            PendingKind::Confirm => &mut self.confirms,
            PendingKind::Control => &mut self.controls,
        }
    }
}

#[derive(Debug, Default)]
pub struct PendingRequests {
    inner: Mutex<Inner>,
}

impl PendingRequests {
    /// Registers a confirmation. A `confirm_id` that is still waiting is refused: replacing it
    /// would let a click on the question on screen answer a different one.
    pub fn add_confirm(&self, confirm_id: &str, task_id: &str) -> Result<Ticket, DuplicateId> {
        let mut inner = lock(&self.inner);
        if inner.confirms.contains_key(confirm_id) {
            return Err(DuplicateId);
        }
        let seq = inner.next_seq();
        let (reply, answer) = oneshot::channel();
        inner
            .confirms
            .insert(confirm_id.to_string(), Entry::new(task_id, seq, reply));
        Ok(Ticket {
            kind: PendingKind::Confirm,
            id: confirm_id.to_string(),
            seq,
            answer,
        })
    }

    /// Registers a Control-mode request under a new shell-assigned id ("rc<n>").
    pub fn add_control(&self, task_id: &str) -> Ticket {
        let mut inner = lock(&self.inner);
        let seq = inner.next_seq();
        let id = format!("rc{seq}");
        let (reply, answer) = oneshot::channel();
        inner
            .controls
            .insert(id.clone(), Entry::new(task_id, seq, reply));
        Ticket {
            kind: PendingKind::Control,
            id,
            seq,
            answer,
        }
    }

    /// The question is on screen now (the assistant was just revealed): the arming delay for
    /// approvals counts from here.
    pub fn mark_shown(&self, kind: PendingKind, id: &str) {
        if let Some(entry) = lock(&self.inner).entries(kind).get_mut(id) {
            entry.shown_at = Instant::now();
        }
    }

    /// The person's answer from the UI, received at `now`. An approval earlier than
    /// [`ARMING_DELAY`] after the question was shown is refused and the question stays open.
    pub fn answer(
        &self,
        kind: PendingKind,
        id: &str,
        yes: bool,
        now: Instant,
    ) -> Result<Resolved, AnswerError> {
        let entry = {
            let mut inner = lock(&self.inner);
            let entries = inner.entries(kind);
            let shown_at = entries.get(id).ok_or(AnswerError::Unknown)?.shown_at;
            if yes && now.saturating_duration_since(shown_at) < ARMING_DELAY {
                return Err(AnswerError::TooSoon);
            }
            entries.remove(id).ok_or(AnswerError::Unknown)?
        };
        let resolved = |outcome| Resolved {
            kind,
            id: id.to_string(),
            outcome,
        };
        match entry.reply.send(yes) {
            Ok(()) => Ok(resolved(if yes {
                Outcome::Approved
            } else {
                Outcome::Denied
            })),
            Err(_) => Err(AnswerError::Ended(resolved(Outcome::Dismissed))),
        }
    }

    /// The host ended questions (timeout or the task stopped): a confirmation by its id
    /// (else every confirmation of the task), a control request by its task.
    pub fn dismiss(&self, dismissal: &Dismissal) -> Vec<Resolved> {
        let mut inner = lock(&self.inner);
        let entries = inner.entries(dismissal.kind);
        let mut ids: Vec<String> = match (dismissal.kind, &dismissal.confirm_id) {
            (PendingKind::Confirm, Some(id)) => vec![id.clone()],
            _ => entries
                .iter()
                .filter(|(_, entry)| entry.task_id == dismissal.task_id)
                .map(|(id, _)| id.clone())
                .collect(),
        };
        ids.sort();
        ids.into_iter()
            .filter(|id| entries.remove(id).is_some())
            .map(|id| Resolved {
                kind: dismissal.kind,
                id,
                outcome: Outcome::Dismissed,
            })
            .collect()
    }

    /// The waiter of a question went away unanswered. Returns the dismissal to announce if that
    /// question was still pending (and not a newer one that reuses the id after it ended).
    pub fn forget(&self, kind: PendingKind, id: &str, seq: u64) -> Option<Resolved> {
        let mut inner = lock(&self.inner);
        let entries = inner.entries(kind);
        if entries.get(id).is_some_and(|entry| entry.seq == seq) {
            entries.remove(id);
            Some(Resolved {
                kind,
                id: id.to_string(),
                outcome: Outcome::Dismissed,
            })
        } else {
            None
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        let inner = lock(&self.inner);
        inner.confirms.len() + inner.controls.len()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A moment after the arming delay, when an approval is accepted.
    fn armed() -> Instant {
        Instant::now() + ARMING_DELAY
    }

    #[test]
    fn an_answer_reaches_the_waiter() {
        let pending = PendingRequests::default();
        let mut ticket = pending.add_confirm("c1", "t1").unwrap();
        let resolved = pending
            .answer(PendingKind::Confirm, "c1", true, armed())
            .unwrap();
        assert_eq!(
            resolved,
            Resolved {
                kind: PendingKind::Confirm,
                id: "c1".into(),
                outcome: Outcome::Approved
            }
        );
        assert_eq!(ticket.answer.try_recv(), Ok(true));
        assert_eq!(pending.len(), 0);
        assert_eq!(
            pending.answer(PendingKind::Confirm, "c1", true, armed()),
            Err(AnswerError::Unknown),
            "a question is answered once"
        );
    }

    #[test]
    fn unknown_ids_and_kinds_are_not_found() {
        let pending = PendingRequests::default();
        let _ticket = pending.add_confirm("c1", "t1").unwrap();
        assert_eq!(
            pending.answer(PendingKind::Confirm, "c2", true, armed()),
            Err(AnswerError::Unknown)
        );
        assert_eq!(
            pending.answer(PendingKind::Control, "c1", true, armed()),
            Err(AnswerError::Unknown)
        );
        assert_eq!(pending.len(), 1);
    }

    #[test]
    fn a_denial_and_a_closed_waiter_are_reported() {
        let pending = PendingRequests::default();
        let mut control = pending.add_control("t1");
        assert_eq!(control.id, "rc1");
        let denied = pending
            .answer(PendingKind::Control, &control.id, false, Instant::now())
            .unwrap();
        assert_eq!(denied.outcome, Outcome::Denied, "a denial needs no arming");
        assert_eq!(control.answer.try_recv(), Ok(false));

        let ticket = pending.add_confirm("c9", "t1").unwrap();
        drop(ticket);
        assert_eq!(
            pending.answer(PendingKind::Confirm, "c9", true, armed()),
            Err(AnswerError::Ended(Resolved {
                kind: PendingKind::Confirm,
                id: "c9".into(),
                outcome: Outcome::Dismissed
            }))
        );
    }

    #[test]
    fn approvals_wait_for_the_arming_delay() {
        let pending = PendingRequests::default();
        let mut confirm = pending.add_confirm("c1", "t1").unwrap();
        assert_eq!(
            pending.answer(PendingKind::Confirm, "c1", true, Instant::now()),
            Err(AnswerError::TooSoon),
            "an instant approval is refused"
        );
        assert_eq!(pending.len(), 1, "the question stays open");
        assert!(confirm.answer.try_recv().is_err(), "nothing was sent yet");
        pending
            .answer(PendingKind::Confirm, "c1", true, armed())
            .unwrap();
        assert_eq!(confirm.answer.try_recv(), Ok(true));

        let control = pending.add_control("t1");
        assert_eq!(
            pending.answer(PendingKind::Control, &control.id, true, Instant::now()),
            Err(AnswerError::TooSoon)
        );

        let added = Instant::now();
        let _shown = pending.add_confirm("c2", "t1").unwrap();
        std::thread::sleep(ARMING_DELAY / 2);
        pending.mark_shown(PendingKind::Confirm, "c2");
        let armed_since_added = added + ARMING_DELAY + Duration::from_millis(20);
        assert_eq!(
            pending.answer(PendingKind::Confirm, "c2", true, armed_since_added),
            Err(AnswerError::TooSoon),
            "the delay counts from when the question was revealed, not added"
        );
    }

    #[test]
    fn dismissals_follow_the_hosts_notification() {
        let pending = PendingRequests::default();
        let _a = pending.add_confirm("c1", "t1").unwrap();
        let _b = pending.add_confirm("c2", "t1").unwrap();
        let _c = pending.add_control("t1");
        let _d = pending.add_control("t2");

        let by_id: Dismissal =
            serde_json::from_value(json!({"kind": "confirm", "task_id": "t1", "confirm_id": "c2"}))
                .unwrap();
        let resolved = pending.dismiss(&by_id);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].id, "c2");
        assert_eq!(resolved[0].outcome, Outcome::Dismissed);

        let controls: Dismissal =
            serde_json::from_value(json!({"kind": "control", "task_id": "t1"})).unwrap();
        let resolved = pending.dismiss(&controls);
        assert_eq!(
            resolved.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["rc3"]
        );
        assert_eq!(pending.dismiss(&controls), Vec::new(), "already gone");
        assert_eq!(pending.len(), 2, "c1 and rc4 stay");
    }

    #[test]
    fn a_repeated_pending_confirm_id_is_refused_and_the_first_stays() {
        let pending = PendingRequests::default();
        let mut first = pending.add_confirm("c1", "t1").unwrap();
        assert_eq!(pending.add_confirm("c1", "t1").err(), Some(DuplicateId));
        assert_eq!(pending.len(), 1);
        pending
            .answer(PendingKind::Confirm, "c1", true, armed())
            .unwrap();
        assert_eq!(
            first.answer.try_recv(),
            Ok(true),
            "the click answers the first"
        );
        assert!(
            pending.add_confirm("c1", "t1").is_ok(),
            "an id is free again once its question ended"
        );
    }

    #[test]
    fn forgetting_only_removes_the_same_question() {
        let pending = PendingRequests::default();
        let third = pending.add_confirm("c3", "t1").unwrap();
        assert_eq!(
            pending.forget(PendingKind::Confirm, "c3", third.seq),
            Some(Resolved {
                kind: PendingKind::Confirm,
                id: "c3".into(),
                outcome: Outcome::Dismissed
            })
        );
        assert_eq!(pending.forget(PendingKind::Confirm, "c3", third.seq), None);
        let _fourth = pending.add_confirm("c3", "t1").unwrap();
        assert_eq!(
            pending.forget(PendingKind::Confirm, "c3", third.seq),
            None,
            "an older waiter never removes a newer question with the same id"
        );
        assert_eq!(pending.len(), 1);
    }

    #[test]
    fn resolutions_serialize_like_the_contract() {
        let resolved = Resolved {
            kind: PendingKind::Control,
            id: "rc1".into(),
            outcome: Outcome::Approved,
        };
        assert_eq!(
            serde_json::to_value(resolved).unwrap(),
            json!({"kind": "control", "id": "rc1", "outcome": "approved"})
        );
    }
}
