import type { OverlayCommand, UiPoint } from "../bridge/types";

export interface Mark extends UiPoint {
  id: number;
  expiresAt: number;
}

export interface MarksState {
  nextId: number;
  marks: Mark[];
}

export const MAX_MARKS = 24;

export const initialMarks: MarksState = { nextId: 1, marks: [] };

export type MarksAction =
  | { type: "command"; command: OverlayCommand; now: number }
  | { type: "expire"; now: number };

export function marksReducer(state: MarksState, action: MarksAction): MarksState {
  switch (action.type) {
    case "command": {
      if (action.command.method === "ui.clear") {
        return state.marks.length === 0 ? state : { ...state, marks: [] };
      }
      const mark: Mark = {
        ...action.command.params,
        id: state.nextId,
        expiresAt: action.now + action.command.params.ttl_ms,
      };
      const live = state.marks.filter((m) => m.expiresAt > action.now);
      return { nextId: state.nextId + 1, marks: [...live, mark].slice(-MAX_MARKS) };
    }
    case "expire": {
      const live = state.marks.filter((m) => m.expiresAt > action.now);
      return live.length === state.marks.length ? state : { ...state, marks: live };
    }
  }
}

/** Time until the next mark expires, or null when nothing is shown. */
export function nextExpiry(state: MarksState, now: number): number | null {
  if (state.marks.length === 0) return null;
  const soonest = Math.min(...state.marks.map((m) => m.expiresAt));
  return Math.max(0, soonest - now);
}
