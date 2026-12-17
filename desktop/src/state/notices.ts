import type { Action, Notice } from "./actions";

export const MAX_NOTICES = 8;

export interface NoticesState {
  items: readonly Notice[];
}

export const initialNotices: NoticesState = { items: [] };

export function noticesReducer(state: NoticesState, action: Action): NoticesState {
  switch (action.type) {
    case "notice/add": {
      const { notice } = action;
      // The same notice again replaces the older copy instead of stacking.
      const others = state.items.filter(
        (n) => !(n.code === notice.code && n.key === notice.key && n.detail === notice.detail),
      );
      let items = [...others, notice];
      while (items.length > MAX_NOTICES) {
        const dropAt = items.findIndex((n) => !n.sticky);
        items = items.filter((_, i) => i !== (dropAt >= 0 ? dropAt : 0));
      }
      return { items };
    }
    case "notice/dismiss":
      return { items: state.items.filter((n) => n.id !== action.id) };
    default:
      return state;
  }
}
