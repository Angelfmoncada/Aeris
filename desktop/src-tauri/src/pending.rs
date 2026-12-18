//! Questions waiting for a person: risky-step confirmations (`ui.confirm`) and Control-mode
//! requests (`ui.request_control`). Only an explicit answer from the UI resolves a question as
//! the user's; questions the host ends (`ui.dismiss`) or abandons resolve as dismissed. A page
//! that loads again can show the questions still waiting (`reshow`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use aeris_protocol::{UiConfirmParams, UiRequestControlParams};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::events::{ASSISTANT, MAIN};
use crate::locks::lock;

/// How long a question must have been on screen before the shell accepts an approval. The UI
/// arms its approve button after 600 ms; the shell's own floor is a little lower so a person's
/// click right after the UI arms is never refused, while a script answering instantly is. A
/// denial is accepted at once.
pub const ARMING_DELAY: Duration = Duration::from_millis(500);

/// The bounds the host puts on a confirmation's `timeout_s` before it starts waiting (aeris-host
/// clamps it the same way), so the time left the shell reports ends when the host gives up.
const MIN_CONFIRM_TIMEOUT_S: u32 = 1;
const MAX_CONFIRM_TIMEOUT_S: u32 = 600;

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
    /// An approval arrived before the question had been shown for [`ARMING_DELAY`] in the window
    /// that sent it, or from a window that never showed it. The question stays open.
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

/// A window that shows the questions. Each one arms approvals on its own: what one window does
/// (load its page again, ask for the questions) never delays an approval in the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viewer {
    Main,
    Assistant,
}

impl Viewer {
    /// The viewer behind a window label; `None` for windows that never show questions.
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            MAIN => Some(Self::Main),
            ASSISTANT => Some(Self::Assistant),
            _ => None,
        }
    }
}

/// When each window last put a question on screen; `None` while it has not shown it.
#[derive(Debug, Clone, Copy, Default)]
struct ShownAt {
    main: Option<Instant>,
    assistant: Option<Instant>,
}

impl ShownAt {
    fn get(self, viewer: Viewer) -> Option<Instant> {
        match viewer {
            Viewer::Main => self.main,
            Viewer::Assistant => self.assistant,
        }
    }

    fn set(&mut self, viewer: Viewer, at: Instant) {
        match viewer {
            Viewer::Main => self.main = Some(at),
            Viewer::Assistant => self.assistant = Some(at),
        }
    }
}

/// A question still waiting for a person, tagged with its `kind`. It carries what the
/// `aeris://confirm` / `aeris://control` event carried: `params`, and for Control the shell's
/// `request_id` ([`WaitingQuestion`] adds the time left for `pending_questions`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingQuestion {
    Confirm {
        params: UiConfirmParams,
    },
    Control {
        request_id: String,
        params: UiRequestControlParams,
    },
}

impl PendingQuestion {
    fn task_id(&self) -> &str {
        match self {
            Self::Confirm { params } => &params.task_id,
            Self::Control { params, .. } => &params.task_id,
        }
    }

    /// How long the host waits for the answer: a confirmation's `timeout_s`, bounded as the host
    /// bounds it. A Control request carries no deadline.
    fn deadline(&self) -> Option<Duration> {
        match self {
            Self::Confirm { params } => Some(Duration::from_secs(u64::from(
                params
                    .timeout_s
                    .clamp(MIN_CONFIRM_TIMEOUT_S, MAX_CONFIRM_TIMEOUT_S),
            ))),
            Self::Control { .. } => None,
        }
    }
}

/// One item of `pending_questions`: the question as its event carried it and, when it has a
/// deadline, the time left before the host gives up on it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WaitingQuestion {
    #[serde(flatten)]
    pub question: PendingQuestion,
    /// Milliseconds left, counted from when the shell received the question (not from when a
    /// window showed it). Absent for Control requests, which carry no deadline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_ms: Option<u64>,
}

#[derive(Debug)]
struct Entry {
    question: PendingQuestion,
    seq: u64,
    reply: oneshot::Sender<bool>,
    /// When the shell received the question: its deadline counts from here.
    received_at: Instant,
    /// When each window put the question on screen ([`PendingRequests::mark_shown`] for both,
    /// [`PendingRequests::reshow`] for the window that asks).
    shown_at: ShownAt,
}

impl Entry {
    fn new(question: PendingQuestion, seq: u64, reply: oneshot::Sender<bool>) -> Self {
        Self {
            question,
            seq,
            reply,
            received_at: Instant::now(),
            shown_at: ShownAt::default(),
        }
    }

    /// Whether an approval from `from` at `now` comes after the question has been on screen
    /// there for the arming delay. A window that never showed the question is never armed.
    fn armed_for(&self, from: Option<Viewer>, now: Instant) -> bool {
        from.and_then(|viewer| self.shown_at.get(viewer))
            .is_some_and(|shown| now.saturating_duration_since(shown) >= ARMING_DELAY)
    }

    fn remaining_ms(&self, now: Instant) -> Option<u64> {
        let deadline = self.question.deadline()?;
        let left = deadline.saturating_sub(now.saturating_duration_since(self.received_at));
        Some(u64::try_from(left.as_millis()).unwrap_or(u64::MAX))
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
    pub fn add_confirm(&self, params: &UiConfirmParams) -> Result<Ticket, DuplicateId> {
        let mut inner = lock(&self.inner);
        if inner.confirms.contains_key(&params.confirm_id) {
            return Err(DuplicateId);
        }
        let seq = inner.next_seq();
        let (reply, answer) = oneshot::channel();
        let question = PendingQuestion::Confirm {
            params: params.clone(),
        };
        inner
            .confirms
            .insert(params.confirm_id.clone(), Entry::new(question, seq, reply));
        Ok(Ticket {
            kind: PendingKind::Confirm,
            id: params.confirm_id.clone(),
            seq,
            answer,
        })
    }

    /// Registers a Control-mode request under a new shell-assigned id ("rc<n>").
    pub fn add_control(&self, params: &UiRequestControlParams) -> Ticket {
        let mut inner = lock(&self.inner);
        let seq = inner.next_seq();
        let id = format!("rc{seq}");
        let (reply, answer) = oneshot::channel();
        let question = PendingQuestion::Control {
            request_id: id.clone(),
            params: params.clone(),
        };
        inner
            .controls
            .insert(id.clone(), Entry::new(question, seq, reply));
        Ticket {
            kind: PendingKind::Control,
            id,
            seq,
            answer,
        }
    }

    /// The question is on screen now: its event went to both windows (and the assistant was just
    /// revealed). The arming delay for approvals counts from here in each of them.
    pub fn mark_shown(&self, kind: PendingKind, id: &str) {
        if let Some(entry) = lock(&self.inner).entries(kind).get_mut(id) {
            let now = Instant::now();
            entry.shown_at.set(Viewer::Main, now);
            entry.shown_at.set(Viewer::Assistant, now);
        }
    }

    /// The questions still waiting, oldest first, for the `viewer` window that puts them on
    /// screen again (after its page loaded). Each one counts as shown anew at `now` in that window
    /// only: an approval from there needs another full [`ARMING_DELAY`], so a reloaded page
    /// cannot approve at once what it has just shown, and a page that asks again and again only
    /// delays its own approvals, never the other window's. Answered, dismissed and abandoned
    /// questions are gone already.
    pub fn reshow(&self, viewer: Viewer, now: Instant) -> Vec<WaitingQuestion> {
        let mut inner = lock(&self.inner);
        let Inner {
            confirms, controls, ..
        } = &mut *inner;
        let mut waiting: Vec<(u64, WaitingQuestion)> = confirms
            .values_mut()
            .chain(controls.values_mut())
            .map(|entry| {
                entry.shown_at.set(viewer, now);
                let question = WaitingQuestion {
                    question: entry.question.clone(),
                    remaining_ms: entry.remaining_ms(now),
                };
                (entry.seq, question)
            })
            .collect();
        waiting.sort_by_key(|(seq, _)| *seq);
        waiting.into_iter().map(|(_, question)| question).collect()
    }

    /// The person's answer from the UI, sent by the `from` window and received at `now`. An
    /// approval is refused, and the question stays open, until the question has been on screen
    /// in that window for [`ARMING_DELAY`]; a window that never showed it cannot approve it.
    pub fn answer(
        &self,
        kind: PendingKind,
        id: &str,
        yes: bool,
        from: Option<Viewer>,
        now: Instant,
    ) -> Result<Resolved, AnswerError> {
        let entry = {
            let mut inner = lock(&self.inner);
            let entries = inner.entries(kind);
            let waiting = entries.get(id).ok_or(AnswerError::Unknown)?;
            if yes && !waiting.armed_for(from, now) {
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
                .filter(|(_, entry)| entry.question.task_id() == dismissal.task_id)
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
mod tests;
