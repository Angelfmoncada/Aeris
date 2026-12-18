//! Tests of the questions waiting for a person.

use aeris_protocol::{Rect, RiskLevel};
use serde_json::json;

use super::*;
use crate::events::{ConfirmPayload, ControlPayload};

/// The window that answers in most tests.
const FROM: Option<Viewer> = Some(Viewer::Assistant);

/// A moment after the arming delay, when an approval is accepted.
fn armed() -> Instant {
    Instant::now() + ARMING_DELAY
}

fn confirm_params(confirm_id: &str, task_id: &str) -> UiConfirmParams {
    UiConfirmParams {
        confirm_id: confirm_id.into(),
        task_id: task_id.into(),
        title: "Delete".into(),
        summary: format!("Delete the files of {task_id}"),
        risk: RiskLevel::High,
        category: None,
        target_rect: None,
        timeout_s: 60,
    }
}

fn control_params(task_id: &str) -> UiRequestControlParams {
    UiRequestControlParams {
        task_id: task_id.into(),
        reason: "fill the form".into(),
        apps: vec!["notepad.exe".into()],
    }
}

/// Registers a confirmation and puts it on screen, as the UI worker does with its event.
fn shown_confirm(pending: &PendingRequests, confirm_id: &str, task_id: &str) -> Ticket {
    let ticket = pending
        .add_confirm(&confirm_params(confirm_id, task_id))
        .unwrap();
    pending.mark_shown(PendingKind::Confirm, confirm_id);
    ticket
}

fn shown_control(pending: &PendingRequests, task_id: &str) -> Ticket {
    let ticket = pending.add_control(&control_params(task_id));
    pending.mark_shown(PendingKind::Control, &ticket.id);
    ticket
}

fn ids(questions: &[WaitingQuestion]) -> Vec<&str> {
    questions
        .iter()
        .map(|waiting| match &waiting.question {
            PendingQuestion::Confirm { params } => params.confirm_id.as_str(),
            PendingQuestion::Control { request_id, .. } => request_id.as_str(),
        })
        .collect()
}

fn remaining(pending: &PendingRequests, at: Instant) -> Vec<Option<u64>> {
    pending
        .reshow(Viewer::Main, at)
        .into_iter()
        .map(|waiting| waiting.remaining_ms)
        .collect()
}

#[test]
fn only_the_two_question_windows_are_viewers() {
    assert_eq!(Viewer::from_label("main"), Some(Viewer::Main));
    assert_eq!(Viewer::from_label("assistant"), Some(Viewer::Assistant));
    for other in ["overlay-0", "Main", "", "assistant "] {
        assert_eq!(Viewer::from_label(other), None, "{other:?}");
    }
}

#[test]
fn waiting_questions_come_back_oldest_first() {
    let pending = PendingRequests::default();
    assert_eq!(pending.reshow(Viewer::Main, Instant::now()), Vec::new());
    let _c1 = pending.add_confirm(&confirm_params("c1", "t1")).unwrap();
    let _rc2 = pending.add_control(&control_params("t1"));
    let _c3 = pending.add_confirm(&confirm_params("c3", "t2")).unwrap();
    let _rc4 = pending.add_control(&control_params("t2"));
    let _a5 = pending.add_confirm(&confirm_params("a5", "t3")).unwrap();
    assert_eq!(
        ids(&pending.reshow(Viewer::Assistant, Instant::now())),
        vec!["c1", "rc2", "c3", "rc4", "a5"],
        "by arrival, whatever the kind or the id"
    );
    assert_eq!(pending.len(), 5, "showing them again resolves nothing");
}

#[test]
fn waiting_questions_keep_the_params_the_events_carried() {
    let pending = PendingRequests::default();
    let mut confirm = confirm_params("c1", "t1");
    confirm.category = Some("delete_files".into());
    confirm.target_rect = Some(Rect {
        x: 10.0,
        y: 20.0,
        w: 300.0,
        h: 40.0,
    });
    let control = control_params("t1");
    let _c = pending.add_confirm(&confirm).unwrap();
    let rc = pending.add_control(&control);
    let waiting = pending.reshow(Viewer::Main, Instant::now());
    let questions: Vec<PendingQuestion> = waiting
        .iter()
        .map(|waiting| waiting.question.clone())
        .collect();
    assert_eq!(
        questions,
        vec![
            PendingQuestion::Confirm {
                params: confirm.clone()
            },
            PendingQuestion::Control {
                request_id: rc.id.clone(),
                params: control.clone()
            }
        ]
    );

    let mut confirm_event = serde_json::to_value(ConfirmPayload { params: &confirm }).unwrap();
    confirm_event["kind"] = json!("confirm");
    let mut control_event = serde_json::to_value(ControlPayload {
        request_id: &rc.id,
        params: &control,
    })
    .unwrap();
    control_event["kind"] = json!("control");
    let mut sent = serde_json::to_value(&waiting).unwrap();
    let left = sent[0]
        .as_object_mut()
        .unwrap()
        .remove("remaining_ms")
        .unwrap();
    assert!(left.as_u64().is_some_and(|ms| ms <= 60_000), "{left}");
    assert_eq!(
        sent,
        json!([confirm_event, control_event]),
        "the same JSON as the events, plus kind (and the time left)"
    );
    assert_eq!(
        serde_json::to_value(&waiting[1]).unwrap(),
        json!({
            "kind": "control",
            "request_id": "rc2",
            "params": {"task_id": "t1", "reason": "fill the form", "apps": ["notepad.exe"]}
        }),
        "a Control request has no deadline, so no time left"
    );
}

#[test]
fn confirmations_report_the_time_left_before_their_deadline() {
    let pending = PendingRequests::default();
    let _c1 = pending.add_confirm(&confirm_params("c1", "t1")).unwrap();
    let _rc2 = pending.add_control(&control_params("t1"));
    let received = Instant::now();

    let [Some(left), None] = remaining(&pending, received + Duration::from_secs(10))[..] else {
        panic!("a time left for the confirmation only");
    };
    assert!(
        (49_000..=50_000).contains(&left),
        "60 s from when the shell received it, 10 s ago: {left}"
    );

    // A window showing it later does not move the deadline.
    pending.reshow(Viewer::Assistant, received + Duration::from_secs(30));
    let [Some(left), None] = remaining(&pending, received + Duration::from_secs(40))[..] else {
        panic!("a time left for the confirmation only");
    };
    assert!((19_000..=20_000).contains(&left), "{left}");

    assert_eq!(
        remaining(&pending, received + Duration::from_secs(61)),
        vec![Some(0), None],
        "past the deadline nothing is left"
    );
}

#[test]
fn the_time_left_follows_the_bounds_the_host_enforces() {
    let pending = PendingRequests::default();
    let mut instant = confirm_params("c1", "t1");
    instant.timeout_s = 0;
    let mut endless = confirm_params("c2", "t1");
    endless.timeout_s = 5_000;
    let _c1 = pending.add_confirm(&instant).unwrap();
    let _c2 = pending.add_confirm(&endless).unwrap();
    let [Some(short), Some(long)] = remaining(&pending, Instant::now())[..] else {
        panic!("both are confirmations");
    };
    assert!(short <= 1_000, "at least 1 s, as the host waits: {short}");
    assert!(
        (599_000..=600_000).contains(&long),
        "at most 600 s, as the host waits: {long}"
    );
}

#[test]
fn showing_questions_again_rearms_their_approval() {
    let pending = PendingRequests::default();
    let mut confirm = shown_confirm(&pending, "c1", "t1");
    let mut control = shown_control(&pending, "t1");
    // Long after they were first shown, the assistant's page loads again and shows them.
    let reloaded = Instant::now() + ARMING_DELAY * 4;
    assert_eq!(pending.reshow(Viewer::Assistant, reloaded).len(), 2);
    for (kind, id) in [
        (PendingKind::Confirm, "c1"),
        (PendingKind::Control, control.id.as_str()),
    ] {
        assert_eq!(
            pending.answer(kind, id, true, FROM, reloaded + Duration::from_millis(1)),
            Err(AnswerError::TooSoon),
            "an approval right after the page showed it again is refused"
        );
    }
    assert_eq!(pending.len(), 2, "both stay open");
    pending
        .answer(
            PendingKind::Confirm,
            "c1",
            true,
            FROM,
            reloaded + ARMING_DELAY,
        )
        .unwrap();
    assert_eq!(confirm.answer.try_recv(), Ok(true));
    let denied = pending
        .answer(PendingKind::Control, &control.id, false, FROM, reloaded)
        .unwrap();
    assert_eq!(denied.outcome, Outcome::Denied, "a denial is never delayed");
    assert_eq!(control.answer.try_recv(), Ok(false));
}

#[test]
fn each_window_arms_its_own_approvals() {
    let pending = PendingRequests::default();
    let _c1 = pending.add_confirm(&confirm_params("c1", "t1")).unwrap();
    assert_eq!(
        pending.answer(PendingKind::Confirm, "c1", true, FROM, armed()),
        Err(AnswerError::TooSoon),
        "no window has shown it yet"
    );

    let shown = Instant::now();
    pending.reshow(Viewer::Main, shown);
    let later = shown + ARMING_DELAY * 4;
    assert_eq!(
        pending.answer(PendingKind::Confirm, "c1", true, FROM, later),
        Err(AnswerError::TooSoon),
        "only the main window showed it: the assistant cannot approve it"
    );
    assert_eq!(
        pending.answer(PendingKind::Confirm, "c1", true, None, later),
        Err(AnswerError::TooSoon),
        "nor can a window that never shows questions"
    );
    pending
        .answer(PendingKind::Confirm, "c1", true, Some(Viewer::Main), later)
        .unwrap();
}

#[test]
fn a_reshow_in_one_window_leaves_the_other_armed() {
    let pending = PendingRequests::default();
    let _c1 = shown_confirm(&pending, "c1", "t1");
    let _c2 = shown_confirm(&pending, "c2", "t1");
    // Long after the event showed them in both windows, the main window loads again.
    let reloaded = Instant::now() + ARMING_DELAY * 4;
    pending.reshow(Viewer::Main, reloaded);
    let click = reloaded + Duration::from_millis(1);
    pending
        .answer(PendingKind::Confirm, "c1", true, FROM, click)
        .unwrap();
    assert_eq!(
        pending.answer(PendingKind::Confirm, "c2", true, Some(Viewer::Main), click),
        Err(AnswerError::TooSoon),
        "the window that showed it again waits again"
    );
}

#[test]
fn polling_in_one_window_cannot_block_the_other() {
    let pending = PendingRequests::default();
    let _c1 = shown_confirm(&pending, "c1", "t1");
    let _c2 = shown_confirm(&pending, "c2", "t1");
    let start = Instant::now();
    // The main window's page asks for the questions every 100 ms for 2 s.
    let polls: Vec<Instant> = (0..20)
        .map(|i| start + Duration::from_millis(100) * i)
        .collect();
    for &poll in &polls {
        assert_eq!(pending.reshow(Viewer::Main, poll).len(), 2);
    }
    let click = polls[19] + Duration::from_millis(50);
    assert_eq!(
        pending.answer(PendingKind::Confirm, "c2", true, Some(Viewer::Main), click),
        Err(AnswerError::TooSoon),
        "the polling page only delays its own approvals"
    );
    pending
        .answer(PendingKind::Confirm, "c1", true, FROM, click)
        .unwrap();
}

#[test]
fn ended_questions_are_never_shown_again() {
    let pending = PendingRequests::default();
    let _kept = pending.add_confirm(&confirm_params("c1", "t1")).unwrap();
    let _dismissed = pending.add_confirm(&confirm_params("c2", "t1")).unwrap();
    let forgotten = pending.add_control(&control_params("t1"));
    let _answered = pending.add_confirm(&confirm_params("c4", "t2")).unwrap();
    let _dismissed_by_task = pending.add_control(&control_params("t3"));
    let _kept_control = pending.add_control(&control_params("t4"));

    let by_id: Dismissal =
        serde_json::from_value(json!({"kind": "confirm", "task_id": "t1", "confirm_id": "c2"}))
            .unwrap();
    assert_eq!(pending.dismiss(&by_id).len(), 1);
    assert!(
        pending
            .forget(PendingKind::Control, &forgotten.id, forgotten.seq)
            .is_some()
    );
    pending
        .answer(PendingKind::Confirm, "c4", false, None, Instant::now())
        .unwrap();
    let by_task: Dismissal =
        serde_json::from_value(json!({"kind": "control", "task_id": "t3"})).unwrap();
    assert_eq!(pending.dismiss(&by_task).len(), 1);

    assert_eq!(
        ids(&pending.reshow(Viewer::Main, Instant::now())),
        vec!["c1", "rc6"]
    );
}

#[test]
fn an_answer_reaches_the_waiter() {
    let pending = PendingRequests::default();
    let mut ticket = shown_confirm(&pending, "c1", "t1");
    let resolved = pending
        .answer(PendingKind::Confirm, "c1", true, FROM, armed())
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
        pending.answer(PendingKind::Confirm, "c1", true, FROM, armed()),
        Err(AnswerError::Unknown),
        "a question is answered once"
    );
}

#[test]
fn unknown_ids_and_kinds_are_not_found() {
    let pending = PendingRequests::default();
    let _ticket = shown_confirm(&pending, "c1", "t1");
    assert_eq!(
        pending.answer(PendingKind::Confirm, "c2", true, FROM, armed()),
        Err(AnswerError::Unknown)
    );
    assert_eq!(
        pending.answer(PendingKind::Control, "c1", true, FROM, armed()),
        Err(AnswerError::Unknown)
    );
    assert_eq!(pending.len(), 1);
}

#[test]
fn a_denial_and_a_closed_waiter_are_reported() {
    let pending = PendingRequests::default();
    let mut control = pending.add_control(&control_params("t1"));
    assert_eq!(control.id, "rc1");
    let denied = pending
        .answer(
            PendingKind::Control,
            &control.id,
            false,
            None,
            Instant::now(),
        )
        .unwrap();
    assert_eq!(
        denied.outcome,
        Outcome::Denied,
        "a denial needs no arming, from any window"
    );
    assert_eq!(control.answer.try_recv(), Ok(false));

    let ticket = shown_confirm(&pending, "c9", "t1");
    drop(ticket);
    assert_eq!(
        pending.answer(PendingKind::Confirm, "c9", true, FROM, armed()),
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
    let mut confirm = shown_confirm(&pending, "c1", "t1");
    assert_eq!(
        pending.answer(PendingKind::Confirm, "c1", true, FROM, Instant::now()),
        Err(AnswerError::TooSoon),
        "an instant approval is refused"
    );
    assert_eq!(pending.len(), 1, "the question stays open");
    assert!(confirm.answer.try_recv().is_err(), "nothing was sent yet");
    pending
        .answer(PendingKind::Confirm, "c1", true, FROM, armed())
        .unwrap();
    assert_eq!(confirm.answer.try_recv(), Ok(true));

    let control = shown_control(&pending, "t1");
    assert_eq!(
        pending.answer(
            PendingKind::Control,
            &control.id,
            true,
            FROM,
            Instant::now()
        ),
        Err(AnswerError::TooSoon)
    );

    let added = Instant::now();
    let _shown = pending.add_confirm(&confirm_params("c2", "t1")).unwrap();
    std::thread::sleep(ARMING_DELAY / 2);
    pending.mark_shown(PendingKind::Confirm, "c2");
    let armed_since_added = added + ARMING_DELAY + Duration::from_millis(20);
    assert_eq!(
        pending.answer(PendingKind::Confirm, "c2", true, FROM, armed_since_added),
        Err(AnswerError::TooSoon),
        "the delay counts from when the question was revealed, not added"
    );
}

#[test]
fn dismissals_follow_the_hosts_notification() {
    let pending = PendingRequests::default();
    let _a = pending.add_confirm(&confirm_params("c1", "t1")).unwrap();
    let _b = pending.add_confirm(&confirm_params("c2", "t1")).unwrap();
    let _c = pending.add_control(&control_params("t1"));
    let _d = pending.add_control(&control_params("t2"));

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
    let mut first = shown_confirm(&pending, "c1", "t1");
    assert_eq!(
        pending.add_confirm(&confirm_params("c1", "t1")).err(),
        Some(DuplicateId)
    );
    assert_eq!(pending.len(), 1);
    pending
        .answer(PendingKind::Confirm, "c1", true, FROM, armed())
        .unwrap();
    assert_eq!(
        first.answer.try_recv(),
        Ok(true),
        "the click answers the first"
    );
    assert!(
        pending.add_confirm(&confirm_params("c1", "t1")).is_ok(),
        "an id is free again once its question ended"
    );
}

#[test]
fn forgetting_only_removes_the_same_question() {
    let pending = PendingRequests::default();
    let third = pending.add_confirm(&confirm_params("c3", "t1")).unwrap();
    assert_eq!(
        pending.forget(PendingKind::Confirm, "c3", third.seq),
        Some(Resolved {
            kind: PendingKind::Confirm,
            id: "c3".into(),
            outcome: Outcome::Dismissed
        })
    );
    assert_eq!(pending.forget(PendingKind::Confirm, "c3", third.seq), None);
    let _fourth = pending.add_confirm(&confirm_params("c3", "t1")).unwrap();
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
