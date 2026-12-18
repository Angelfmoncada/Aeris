import {
  TERMINAL_TASK_STATES,
  type PendingQuestion,
  type UiConfirmParams,
  type UiRequestControlParams,
} from "../bridge/types";
import type { Action } from "./actions";

export interface PendingConfirm {
  params: UiConfirmParams;
  receivedAt: number;
  /** When the host gives up, if known otherwise than `receivedAt + timeout_s` (a restored gate). */
  deadline?: number;
  /** Restored without the time left: the countdown may show more time than there is. */
  timeUncertain?: boolean;
}

export interface PendingControl {
  requestId: string;
  params: UiRequestControlParams;
  receivedAt: number;
}

/** How many removed gates are remembered (see `DialogsState.resolved`). */
export const MAX_RESOLVED_GATES = 200;

/** Human gates waiting for an answer, oldest first. */
export interface DialogsState {
  confirms: readonly PendingConfirm[];
  controls: readonly PendingControl[];
  /**
   * Keys (`gateKey`) of the last gates removed, newest last: answered here or in another window,
   * closed after their time ran out, or dropped with their task. A late copy of one of them (a
   * live event or `pending_questions`) is ignored, so a removed gate never comes back.
   */
  resolved: readonly string[];
}

export const initialDialogs: DialogsState = { confirms: [], controls: [], resolved: [] };

/** Identifies one gate the way `dialog/resolved` does. */
export function gateKey(kind: "confirm" | "control", id: string): string {
  return `${kind}:${id}`;
}

function remember(resolved: readonly string[], keys: readonly string[]): readonly string[] {
  if (keys.length === 0) return resolved;
  return [...resolved.filter((key) => !keys.includes(key)), ...keys].slice(-MAX_RESOLVED_GATES);
}

/**
 * The actions that show again the gates the shell still holds (after this window reloads): the
 * same ones as the live events, so the reducer drops a gate that is on screen or was removed.
 * Times grow by 1 ms, oldest first, so the order between confirmations and Control requests is
 * kept. A confirmation counts down from the shell's `remaining_ms`; without it, the dialog says
 * the time left may be shorter. Nothing here answers a gate.
 */
export function restoreActions(questions: readonly PendingQuestion[], now: number): Action[] {
  return questions.map((question, index): Action => {
    const at = now - (questions.length - 1 - index);
    if (question.kind === "control") {
      return { type: "control/add", requestId: question.request_id, params: question.params, at };
    }
    const { params, remaining_ms } = question;
    return remaining_ms === undefined
      ? { type: "confirm/add", params, at, timeUncertain: true }
      : { type: "confirm/add", params, at, deadline: now + Math.min(remaining_ms, params.timeout_s * 1000) };
  });
}

function addConfirm(state: DialogsState, action: Extract<Action, { type: "confirm/add" }>): DialogsState {
  const id = action.params.confirm_id;
  if (state.resolved.includes(gateKey("confirm", id))) return state;
  if (state.confirms.some((c) => c.params.confirm_id === id)) return state;
  const pending: PendingConfirm = {
    params: action.params,
    receivedAt: action.at,
    ...(action.deadline !== undefined ? { deadline: action.deadline } : {}),
    ...(action.timeUncertain ? { timeUncertain: true } : {}),
  };
  return { ...state, confirms: [...state.confirms, pending] };
}

function addControl(state: DialogsState, action: Extract<Action, { type: "control/add" }>): DialogsState {
  if (state.resolved.includes(gateKey("control", action.requestId))) return state;
  if (state.controls.some((c) => c.requestId === action.requestId)) return state;
  return {
    ...state,
    controls: [...state.controls, { requestId: action.requestId, params: action.params, receivedAt: action.at }],
  };
}

export function dialogsReducer(state: DialogsState, action: Action): DialogsState {
  switch (action.type) {
    case "confirm/add":
      return addConfirm(state, action);
    case "control/add":
      return addControl(state, action);
    case "dialog/resolved": {
      const resolved = remember(state.resolved, [gateKey(action.kind, action.id)]);
      return action.kind === "confirm"
        ? { ...state, confirms: state.confirms.filter((c) => c.params.confirm_id !== action.id), resolved }
        : { ...state, controls: state.controls.filter((c) => c.requestId !== action.id), resolved };
    }
    case "task/updated": {
      // A finished task cannot be confirmed any more; the host dismisses its requests too.
      if (!TERMINAL_TASK_STATES.includes(action.task.state)) return state;
      const id = action.task.task_id;
      const removed = [
        ...state.confirms.filter((c) => c.params.task_id === id).map((c) => gateKey("confirm", c.params.confirm_id)),
        ...state.controls.filter((c) => c.params.task_id === id).map((c) => gateKey("control", c.requestId)),
      ];
      if (removed.length === 0) return state;
      return {
        confirms: state.confirms.filter((c) => c.params.task_id !== id),
        controls: state.controls.filter((c) => c.params.task_id !== id),
        resolved: remember(state.resolved, removed),
      };
    }
    default:
      return state;
  }
}
