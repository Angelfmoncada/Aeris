//! The shell's side of `aeris_host::UiBridge`. Host callbacks never block: they queue events for
//! the UI worker (one ordered queue), and questions for a person wait in the pending map until
//! someone answers in the UI.

use std::sync::Arc;

use aeris_host::{HostStatus, UiBridge, UiFuture};
use aeris_protocol::{
    ConfirmBy, UiConfirmParams, UiConfirmResult, UiRequestControlParams, UiRequestControlResult,
};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::pending::{PendingKind, PendingRequests, Resolved, Ticket};
use crate::warnings::Warning;

#[derive(Debug)]
pub enum UiEvent {
    Notify {
        method: String,
        params: Value,
    },
    Confirm(Box<UiConfirmParams>),
    Control {
        request_id: String,
        params: UiRequestControlParams,
    },
    Resolved(Resolved),
    HostStatus(Box<HostStatus>),
    Warning {
        warning: Warning,
        sticky: bool,
    },
    OverlayExpired {
        index: usize,
        generation: u64,
    },
}

pub type UiSender = mpsc::UnboundedSender<UiEvent>;
pub type UiReceiver = mpsc::UnboundedReceiver<UiEvent>;

pub fn send(events: &UiSender, event: UiEvent) {
    if events.send(event).is_err() {
        tracing::debug!("the UI worker has stopped; event dropped");
    }
}

pub struct ShellUi {
    events: UiSender,
    pending: Arc<PendingRequests>,
}

impl ShellUi {
    pub fn new(events: UiSender, pending: Arc<PendingRequests>) -> Self {
        Self { events, pending }
    }

    fn waiter(&self, ticket: Ticket) -> Waiter {
        Waiter {
            kind: ticket.kind,
            id: ticket.id,
            seq: ticket.seq,
            answer: Some(ticket.answer),
            pending: Arc::clone(&self.pending),
            events: self.events.clone(),
            finished: false,
        }
    }
}

impl UiBridge for ShellUi {
    fn notify(&self, method: &str, params: &Value) {
        send(
            &self.events,
            UiEvent::Notify {
                method: method.to_string(),
                params: params.clone(),
            },
        );
    }

    fn confirm(&self, params: UiConfirmParams) -> UiFuture<UiConfirmResult> {
        let Ok(ticket) = self.pending.add_confirm(&params) else {
            // Never shown: replacing the question on screen would let a click on its text
            // approve this one instead.
            tracing::warn!("refused a confirmation that reuses the id of a pending one");
            return Box::pin(async {
                UiConfirmResult {
                    approved: false,
                    by: ConfirmBy::NoUi,
                }
            });
        };
        let waiter = self.waiter(ticket);
        send(&self.events, UiEvent::Confirm(Box::new(params)));
        Box::pin(async move {
            match waiter.wait().await {
                Some(approved) => UiConfirmResult {
                    approved,
                    by: ConfirmBy::User,
                },
                None => UiConfirmResult {
                    approved: false,
                    by: ConfirmBy::NoUi,
                },
            }
        })
    }

    fn request_control(&self, params: UiRequestControlParams) -> UiFuture<UiRequestControlResult> {
        let ticket = self.pending.add_control(&params);
        let request_id = ticket.id.clone();
        let waiter = self.waiter(ticket);
        send(&self.events, UiEvent::Control { request_id, params });
        Box::pin(async move {
            UiRequestControlResult {
                granted: waiter.wait().await.unwrap_or(false),
            }
        })
    }

    fn host_status(&self, status: &HostStatus) {
        send(&self.events, UiEvent::HostStatus(Box::new(status.clone())));
    }
}

/// Waits for the person's answer. When the host abandons the question first (timeout, stop),
/// dropping the waiter removes it and every window is told it was dismissed.
struct Waiter {
    kind: PendingKind,
    id: String,
    seq: u64,
    answer: Option<oneshot::Receiver<bool>>,
    pending: Arc<PendingRequests>,
    events: UiSender,
    finished: bool,
}

impl Waiter {
    /// `Some(answer)` from a person, `None` if the question was replaced or discarded.
    async fn wait(mut self) -> Option<bool> {
        let answer = match self.answer.take() {
            Some(receiver) => receiver.await.ok(),
            None => None,
        };
        self.finished = true;
        answer
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        if !self.finished
            && let Some(resolved) = self.pending.forget(self.kind, &self.id, self.seq)
        {
            send(&self.events, UiEvent::Resolved(resolved));
        }
    }
}

#[cfg(test)]
mod tests {
    use aeris_host::{Consent, EngineState, EngineStatus};
    use aeris_protocol::RiskLevel;

    use super::*;
    use crate::pending::{AnswerError, Outcome, PendingQuestion, Viewer};

    /// The window the person answers in.
    const FROM: Option<Viewer> = Some(Viewer::Assistant);

    fn shell() -> (
        ShellUi,
        Arc<PendingRequests>,
        mpsc::UnboundedReceiver<UiEvent>,
    ) {
        let (events, receiver) = mpsc::unbounded_channel();
        let pending = Arc::new(PendingRequests::default());
        (
            ShellUi::new(events, Arc::clone(&pending)),
            pending,
            receiver,
        )
    }

    fn confirm_params(id: &str) -> UiConfirmParams {
        UiConfirmParams {
            confirm_id: id.into(),
            task_id: "t1".into(),
            title: "Send".into(),
            summary: "Send the e-mail".into(),
            risk: RiskLevel::Medium,
            category: None,
            target_rect: None,
            timeout_s: 30,
        }
    }

    #[tokio::test]
    async fn only_the_persons_answer_approves() {
        let (ui, pending, mut events) = shell();
        let question = ui.confirm(confirm_params("c1"));
        assert!(matches!(events.recv().await, Some(UiEvent::Confirm(p)) if p.confirm_id == "c1"));
        // The UI worker emits the event and marks the question shown.
        pending.mark_shown(PendingKind::Confirm, "c1");
        let armed = std::time::Instant::now() + crate::pending::ARMING_DELAY;
        let resolved = pending
            .answer(PendingKind::Confirm, "c1", true, FROM, armed)
            .unwrap();
        assert_eq!(resolved.outcome, Outcome::Approved);
        assert_eq!(
            question.await,
            UiConfirmResult {
                approved: true,
                by: ConfirmBy::User
            }
        );
        assert!(
            events.try_recv().is_err(),
            "the waiter announces nothing itself"
        );
    }

    #[tokio::test]
    async fn an_abandoned_question_is_dismissed_everywhere() {
        let (ui, pending, mut events) = shell();
        let question = ui.confirm(confirm_params("c1"));
        drop(question);
        assert!(matches!(events.recv().await, Some(UiEvent::Confirm(_))));
        match events.recv().await {
            Some(UiEvent::Resolved(resolved)) => {
                assert_eq!(resolved.id, "c1");
                assert_eq!(resolved.outcome, Outcome::Dismissed);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            pending.answer(
                PendingKind::Confirm,
                "c1",
                true,
                FROM,
                std::time::Instant::now() + crate::pending::ARMING_DELAY
            ),
            Err(AnswerError::Unknown),
            "a late click cannot approve it"
        );
    }

    #[tokio::test]
    async fn a_question_discarded_by_the_host_is_not_approved() {
        let (ui, pending, mut events) = shell();
        let question = ui.confirm(confirm_params("c1"));
        let dismissal = crate::pending::Dismissal {
            kind: PendingKind::Confirm,
            task_id: "t1".into(),
            confirm_id: Some("c1".into()),
        };
        assert_eq!(pending.dismiss(&dismissal).len(), 1);
        assert_eq!(
            question.await,
            UiConfirmResult {
                approved: false,
                by: ConfirmBy::NoUi
            }
        );
        assert!(matches!(events.recv().await, Some(UiEvent::Confirm(_))));
        assert!(
            events.try_recv().is_err(),
            "the dismissal is announced by its handler"
        );
    }

    #[tokio::test]
    async fn a_reused_pending_confirm_id_is_refused_and_never_shown() {
        let (ui, pending, mut events) = shell();
        let first = ui.confirm(confirm_params("c1"));
        assert!(matches!(events.recv().await, Some(UiEvent::Confirm(p)) if p.confirm_id == "c1"));
        let second = ui.confirm(confirm_params("c1"));
        assert_eq!(
            second.await,
            UiConfirmResult {
                approved: false,
                by: ConfirmBy::NoUi
            }
        );
        assert!(
            events.try_recv().is_err(),
            "the second question is not shown"
        );
        pending.mark_shown(PendingKind::Confirm, "c1");
        let armed = std::time::Instant::now() + crate::pending::ARMING_DELAY;
        pending
            .answer(PendingKind::Confirm, "c1", true, FROM, armed)
            .unwrap();
        assert_eq!(
            first.await,
            UiConfirmResult {
                approved: true,
                by: ConfirmBy::User
            },
            "the click answers the question that was on screen"
        );
    }

    #[tokio::test]
    async fn control_requests_get_a_shell_id() {
        let (ui, pending, mut events) = shell();
        let question = ui.request_control(UiRequestControlParams {
            task_id: "t7".into(),
            reason: "type in the form".into(),
            apps: vec!["notepad.exe".into()],
        });
        let Some(UiEvent::Control { request_id, params }) = events.recv().await else {
            panic!("expected a control request");
        };
        assert_eq!(params.task_id, "t7");
        pending
            .answer(
                PendingKind::Control,
                &request_id,
                false,
                None,
                std::time::Instant::now(),
            )
            .unwrap();
        assert_eq!(question.await, UiRequestControlResult { granted: false });
    }

    #[tokio::test]
    async fn a_reloaded_page_gets_the_questions_as_they_were_sent() {
        let (ui, pending, mut events) = shell();
        let _confirm = ui.confirm(confirm_params("c1"));
        let _control = ui.request_control(UiRequestControlParams {
            task_id: "t1".into(),
            reason: "type in the form".into(),
            apps: vec!["notepad.exe".into()],
        });
        let Some(UiEvent::Confirm(sent_confirm)) = events.recv().await else {
            panic!("expected a confirmation");
        };
        let Some(UiEvent::Control {
            request_id,
            params: sent_control,
        }) = events.recv().await
        else {
            panic!("expected a control request");
        };
        let waiting = pending.reshow(Viewer::Main, std::time::Instant::now());
        assert_eq!(
            waiting
                .iter()
                .map(|waiting| waiting.question.clone())
                .collect::<Vec<_>>(),
            vec![
                PendingQuestion::Confirm {
                    params: *sent_confirm
                },
                PendingQuestion::Control {
                    request_id,
                    params: sent_control
                }
            ]
        );
        assert!(
            waiting[0].remaining_ms.is_some_and(|ms| ms <= 30_000),
            "the confirmation's 30 s, counted from when the shell received it"
        );
        assert_eq!(waiting[1].remaining_ms, None, "Control has no deadline");
    }

    #[tokio::test]
    async fn notifications_and_status_are_queued_in_order() {
        let (ui, _pending, mut events) = shell();
        ui.notify("agent.status", &serde_json::json!({"state": "idle"}));
        ui.host_status(&HostStatus {
            engine: EngineStatus {
                state: EngineState::Connected,
                message: None,
                version: Some("0.1.0".into()),
            },
            consent: Consent::default(),
            capture_active: false,
            mic_active: false,
            control_task_id: None,
            input_monitor_armed: false,
            paused_task_id: None,
            last_interrupt: None,
        });
        assert!(
            matches!(events.recv().await, Some(UiEvent::Notify { method, .. }) if method == "agent.status")
        );
        assert!(
            matches!(events.recv().await, Some(UiEvent::HostStatus(s)) if s.engine.state == EngineState::Connected)
        );
    }
}
