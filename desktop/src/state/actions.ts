import type {
  AgentStatus,
  AppInfo,
  DesktopConfig,
  EngineError,
  HostStatus,
  HotkeyFailure,
  Mode,
  Say,
  TaskStep,
  TaskSummary,
  Transcript,
  UiConfirmParams,
  UiRequestControlParams,
} from "../bridge/types";
import type { MessageKey } from "../i18n/es";

export type NoticeLevel = "info" | "success" | "warning" | "error";

export interface Notice {
  id: string;
  level: NoticeLevel;
  /** Machine code (e.g. a shell warning code or a bridge error code). */
  code: string;
  /** Localized text, resolved when rendered (the language can change meanwhile). */
  key: MessageKey;
  vars?: Readonly<Record<string, string | number>>;
  /** Text from the shell or the engine, shown as is (both sanitize it). */
  detail?: string;
  at: number;
  /** Sticky notices stay until the person dismisses them. */
  sticky: boolean;
}

/** Every state change goes through one of these; timestamps and ids come from the caller. */
export type Action =
  | { type: "host/status"; status: HostStatus }
  | { type: "agent/status"; status: AgentStatus }
  | { type: "task/updated"; task: TaskSummary }
  | { type: "task/step"; step: TaskStep; at: number }
  | { type: "tasks/loaded"; items: readonly TaskSummary[] }
  | { type: "say"; say: Say; at: number }
  | { type: "transcript"; transcript: Transcript; at: number }
  | { type: "engine/error"; error: EngineError; at: number }
  | { type: "request/sent"; id: string; text: string; mode: Mode; at: number }
  | { type: "request/started"; id: string; taskId: string }
  | { type: "request/failed"; id: string; message: string }
  | { type: "describe/result"; text: string; at: number }
  | {
      type: "confirm/add";
      params: UiConfirmParams;
      at: number;
      /** Restored gate: when the host gives up, from the shell's `remaining_ms`. */
      deadline?: number;
      /** Restored gate without `remaining_ms`: the time left may be shorter than shown. */
      timeUncertain?: boolean;
    }
  | { type: "control/add"; requestId: string; params: UiRequestControlParams; at: number }
  | { type: "dialog/resolved"; kind: "confirm" | "control"; id: string }
  | { type: "notice/add"; notice: Notice }
  | { type: "notice/dismiss"; id: string }
  | { type: "desktop/config"; config: DesktopConfig }
  | { type: "desktop/info"; info: AppInfo }
  | { type: "desktop/hotkeyFailures"; failures: readonly HotkeyFailure[] }
  | { type: "conversation/clear" };
