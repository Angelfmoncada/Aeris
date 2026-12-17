import { TERMINAL_TASK_STATES, type UiConfirmParams, type UiRequestControlParams } from "../bridge/types";
import type { Action } from "./actions";

export interface PendingConfirm {
  params: UiConfirmParams;
  receivedAt: number;
}

export interface PendingControl {
  requestId: string;
  params: UiRequestControlParams;
  receivedAt: number;
}

/** Human gates waiting for an answer, oldest first. */
export interface DialogsState {
  confirms: readonly PendingConfirm[];
  controls: readonly PendingControl[];
}

export const initialDialogs: DialogsState = { confirms: [], controls: [] };

export function dialogsReducer(state: DialogsState, action: Action): DialogsState {
  switch (action.type) {
    case "confirm/add":
      if (state.confirms.some((c) => c.params.confirm_id === action.params.confirm_id)) return state;
      return { ...state, confirms: [...state.confirms, { params: action.params, receivedAt: action.at }] };
    case "control/add":
      if (state.controls.some((c) => c.requestId === action.requestId)) return state;
      return {
        ...state,
        controls: [...state.controls, { requestId: action.requestId, params: action.params, receivedAt: action.at }],
      };
    case "dialog/resolved":
      return action.kind === "confirm"
        ? { ...state, confirms: state.confirms.filter((c) => c.params.confirm_id !== action.id) }
        : { ...state, controls: state.controls.filter((c) => c.requestId !== action.id) };
    case "task/updated": {
      // A finished task cannot be confirmed any more; the host dismisses its requests too.
      if (!TERMINAL_TASK_STATES.includes(action.task.state)) return state;
      const id = action.task.task_id;
      const confirms = state.confirms.filter((c) => c.params.task_id !== id);
      const controls = state.controls.filter((c) => c.params.task_id !== id);
      return confirms.length === state.confirms.length && controls.length === state.controls.length
        ? state
        : { confirms, controls };
    }
    default:
      return state;
  }
}
