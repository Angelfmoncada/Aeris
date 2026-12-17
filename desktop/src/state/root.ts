import type {
  AgentStatus,
  AppInfo,
  DesktopConfig,
  HostStatus,
  HotkeyFailure,
  Notification,
} from "../bridge/types";
import type { Action } from "./actions";
import { conversationReducer, initialConversation, type ConversationState } from "./conversation";
import { dialogsReducer, initialDialogs, type DialogsState } from "./dialogs";
import { initialNotices, noticesReducer, type NoticesState } from "./notices";
import { initialTasks, tasksReducer, type TasksState } from "./tasks";

export interface DesktopState {
  config: DesktopConfig | null;
  info: AppInfo | null;
  hotkeyFailures: readonly HotkeyFailure[];
}

export interface AppState {
  host: HostStatus | null;
  agent: AgentStatus;
  tasks: TasksState;
  conversation: ConversationState;
  dialogs: DialogsState;
  notices: NoticesState;
  desktop: DesktopState;
}

export const IDLE: AgentStatus = { state: "idle" };

export const initialState: AppState = {
  host: null,
  agent: IDLE,
  tasks: initialTasks,
  conversation: initialConversation,
  dialogs: initialDialogs,
  notices: initialNotices,
  desktop: { config: null, info: null, hotkeyFailures: [] },
};

function hostReducer(state: HostStatus | null, action: Action): HostStatus | null {
  return action.type === "host/status" ? action.status : state;
}

function agentReducer(state: AgentStatus, action: Action): AgentStatus {
  if (action.type === "agent/status") return action.status;
  // Without an engine, a stale "acting" or "listening" would be misleading.
  if (action.type === "host/status" && action.status.engine.state !== "connected") {
    return state.state === "idle" ? state : IDLE;
  }
  return state;
}

function desktopReducer(state: DesktopState, action: Action): DesktopState {
  switch (action.type) {
    case "desktop/config":
      return { ...state, config: action.config };
    case "desktop/info":
      return { ...state, info: action.info };
    case "desktop/hotkeyFailures":
      return { ...state, hotkeyFailures: action.failures };
    default:
      return state;
  }
}

export function appReducer(state: AppState, action: Action): AppState {
  const next: AppState = {
    host: hostReducer(state.host, action),
    agent: agentReducer(state.agent, action),
    tasks: tasksReducer(state.tasks, action),
    conversation: conversationReducer(state.conversation, action),
    dialogs: dialogsReducer(state.dialogs, action),
    notices: noticesReducer(state.notices, action),
    desktop: desktopReducer(state.desktop, action),
  };
  const unchanged = (Object.keys(next) as (keyof AppState)[]).every((key) => next[key] === state[key]);
  return unchanged ? state : next;
}

/** Maps a validated `aeris://notify` payload to a state action (null: nothing to store). */
export function notificationToAction(notification: Notification, now: number): Action | null {
  switch (notification.method) {
    case "agent.status":
      return { type: "agent/status", status: notification.params };
    case "task.updated":
      return { type: "task/updated", task: notification.params };
    case "task.step":
      return { type: "task/step", step: notification.params, at: now };
    case "say":
      return { type: "say", say: notification.params, at: now };
    case "transcript":
      return { type: "transcript", transcript: notification.params, at: now };
    case "engine.error":
      return { type: "engine/error", error: notification.params, at: now };
    case "audio.stop":
    case "host.hotkey":
      // Playback and hotkey presses are handled by the host and the shell.
      return null;
  }
}

export function engineConnected(state: AppState): boolean {
  return state.host?.engine.state === "connected";
}
