/**
 * Runtime validation of everything that crosses into the webview (events and command results).
 * Parsers return `null` for payloads that do not match the contract; strings are clipped to the
 * protocol's maximum lengths. Unknown extra fields are tolerated and dropped.
 */
import {
  AGENT_STATES,
  ENGINE_STATES,
  HOTKEY_ACTIONS,
  MODES,
  PHASES,
  PLATFORMS,
  RISK_LEVELS,
  TASK_STATES,
  TASK_STEP_STATUSES,
  UI_POINT_STYLES,
  DEFAULT_HOTKEYS,
  type AgentStatus,
  type AppInfo,
  type CaptureTarget,
  type ConfirmRequest,
  type ControlRequest,
  type DesktopConfig,
  type EngineError,
  type HostHotkey,
  type HostStatus,
  type HotkeyFailure,
  type HotkeyMap,
  type LastInterrupt,
  type Notification,
  type OverlayCommand,
  type Point,
  type Rect,
  type Resolution,
  type Say,
  type TaskStep,
  type TaskSummary,
  type Transcript,
  type UiConfirmParams,
  type UiPoint,
  type UiRequestControlParams,
  type Warning,
} from "./types";

type Rec = Record<string, unknown>;

export function isRecord(value: unknown): value is Rec {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function str(value: unknown, max: number): string | undefined {
  return typeof value === "string" ? value.slice(0, max) : undefined;
}

// Control characters and bidi overrides/isolates removed from text shown in the human gates.
// eslint-disable-next-line no-control-regex
const GATE_UNSAFE = /[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F\u061C\u200E\u200F\u202A-\u202E\u2066-\u2069]/g;
const GATE_BREAKS = /[\t\n\r\u2028\u2029]+/g;

/**
 * Text for a confirmation or Control dialog. It comes from the engine (model output, screen
 * text), so it may try to fake extra lines or reorder words: control and bidi characters are
 * removed and line breaks become spaces before clipping.
 */
export function gateText(value: unknown, max: number): string | undefined {
  if (typeof value !== "string") return undefined;
  return value.replace(GATE_UNSAFE, "").replace(GATE_BREAKS, " ").slice(0, max);
}

function finite(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

function int(value: unknown, min = 0): number | undefined {
  const n = finite(value);
  return n !== undefined && Number.isInteger(n) && n >= min ? n : undefined;
}

function oneOf<T extends string>(value: unknown, allowed: readonly T[]): T | undefined {
  return typeof value === "string" && (allowed as readonly string[]).includes(value)
    ? (value as T)
    : undefined;
}

/** Assigns `value` to `key` only when defined (keeps optional fields truly absent). */
function put<T extends object, K extends keyof T>(target: T, key: K, value: T[K] | undefined): void {
  if (value !== undefined) {
    target[key] = value;
  }
}

export function parseRect(value: unknown): Rect | null {
  if (!isRecord(value)) return null;
  const x = finite(value.x);
  const y = finite(value.y);
  const w = finite(value.w);
  const h = finite(value.h);
  if (x === undefined || y === undefined || w === undefined || h === undefined) return null;
  if (w < 0 || h < 0) return null;
  return { x, y, w, h };
}

export function parsePoint(value: unknown): Point | null {
  if (!isRecord(value)) return null;
  const x = finite(value.x);
  const y = finite(value.y);
  return x === undefined || y === undefined ? null : { x, y };
}

export function parseAgentStatus(value: unknown): AgentStatus | null {
  if (!isRecord(value)) return null;
  const state = oneOf(value.state, AGENT_STATES);
  if (!state) return null;
  const out: AgentStatus = { state };
  put(out, "task_id", str(value.task_id, 64));
  put(out, "phase", oneOf(value.phase, PHASES));
  put(out, "detail", str(value.detail, 300));
  return out;
}

export function parseTaskSummary(value: unknown): TaskSummary | null {
  if (!isRecord(value)) return null;
  const task_id = str(value.task_id, 64);
  const text = str(value.text, 4000);
  const mode = oneOf(value.mode, MODES);
  const state = oneOf(value.state, TASK_STATES);
  const steps = int(value.steps);
  const created_ms = int(value.created_ms);
  const updated_ms = int(value.updated_ms);
  if (!task_id || text === undefined || !mode || !state) return null;
  if (steps === undefined || created_ms === undefined || updated_ms === undefined) return null;
  const out: TaskSummary = { task_id, text, mode, state, steps, created_ms, updated_ms };
  put(out, "phase", oneOf(value.phase, PHASES));
  if (Array.isArray(value.plan)) {
    out.plan = value.plan
      .filter((item): item is string => typeof item === "string")
      .slice(0, 50)
      .map((item) => item.slice(0, 300));
  }
  if (isRecord(value.result) && typeof value.result.success === "boolean") {
    out.result = { success: value.result.success, summary: str(value.result.summary, 4000) ?? "" };
  }
  return out;
}

export function parseTaskList(value: unknown): TaskSummary[] | null {
  if (!isRecord(value) || !Array.isArray(value.items)) return null;
  return value.items
    .slice(0, 500)
    .map(parseTaskSummary)
    .filter((item): item is TaskSummary => item !== null);
}

export function parseTaskStep(value: unknown): TaskStep | null {
  if (!isRecord(value)) return null;
  const task_id = str(value.task_id, 64);
  const index = int(value.index);
  const op = str(value.op, 32);
  const status = oneOf(value.status, TASK_STEP_STATUSES);
  if (!task_id || index === undefined || op === undefined || !status) return null;
  const out: TaskStep = { task_id, index, op, status };
  put(out, "summary", str(value.summary, 500));
  put(out, "risk", oneOf(value.risk, RISK_LEVELS));
  put(out, "why", str(value.why, 300));
  put(out, "error", str(value.error, 500));
  put(out, "via", str(value.via, 32));
  const exec = finite(value.exec_ms);
  put(out, "exec_ms", exec !== undefined && exec >= 0 ? exec : undefined);
  return out;
}

export function parseSay(value: unknown): Say | null {
  if (!isRecord(value)) return null;
  const text = str(value.text, 8000);
  if (text === undefined || typeof value.final !== "boolean") return null;
  const out: Say = { text, final: value.final };
  put(out, "task_id", str(value.task_id, 64));
  put(out, "utterance_id", str(value.utterance_id, 64));
  return out;
}

export function parseTranscript(value: unknown): Transcript | null {
  if (!isRecord(value)) return null;
  const text = str(value.text, 4000);
  const stream_id = str(value.stream_id, 64);
  if (text === undefined || stream_id === undefined || typeof value.final !== "boolean") return null;
  const out: Transcript = { text, final: value.final, stream_id };
  put(out, "language", str(value.language, 16));
  return out;
}

export function parseEngineError(value: unknown): EngineError | null {
  if (!isRecord(value)) return null;
  const code = str(value.code, 64);
  const message = str(value.message, 1000);
  if (!code || message === undefined) return null;
  const out: EngineError = { code, message };
  put(out, "task_id", str(value.task_id, 64));
  return out;
}

function parseHostHotkey(value: unknown): HostHotkey | null {
  if (!isRecord(value) || typeof value.pressed !== "boolean") return null;
  const action = oneOf(value.action, ["push_to_talk", "toggle_assistant"] as const);
  return action ? { action, pressed: value.pressed } : null;
}

/** Validates an `aeris://notify` payload `{ method, params }`. */
export function parseNotification(value: unknown): Notification | null {
  if (!isRecord(value) || typeof value.method !== "string") return null;
  const p = value.params;
  switch (value.method) {
    case "agent.status": {
      const params = parseAgentStatus(p);
      return params ? { method: "agent.status", params } : null;
    }
    case "task.updated": {
      const params = parseTaskSummary(p);
      return params ? { method: "task.updated", params } : null;
    }
    case "task.step": {
      const params = parseTaskStep(p);
      return params ? { method: "task.step", params } : null;
    }
    case "say": {
      const params = parseSay(p);
      return params ? { method: "say", params } : null;
    }
    case "transcript": {
      const params = parseTranscript(p);
      return params ? { method: "transcript", params } : null;
    }
    case "engine.error": {
      const params = parseEngineError(p);
      return params ? { method: "engine.error", params } : null;
    }
    case "audio.stop": {
      if (!isRecord(p)) return null;
      const stream_id = str(p.stream_id, 64);
      return { method: "audio.stop", params: stream_id === undefined ? {} : { stream_id } };
    }
    case "host.hotkey": {
      const params = parseHostHotkey(p);
      return params ? { method: "host.hotkey", params } : null;
    }
    default:
      return null;
  }
}

export function parseUiConfirmParams(value: unknown): UiConfirmParams | null {
  if (!isRecord(value)) return null;
  const confirm_id = str(value.confirm_id, 64);
  const task_id = str(value.task_id, 64);
  const title = gateText(value.title, 120);
  const summary = gateText(value.summary, 1000);
  const risk = oneOf(value.risk, RISK_LEVELS);
  const timeout_s = int(value.timeout_s, 1);
  if (!confirm_id || task_id === undefined || title === undefined || summary === undefined) return null;
  if (!risk || timeout_s === undefined) return null;
  const out: UiConfirmParams = {
    confirm_id,
    task_id,
    title,
    summary,
    risk,
    timeout_s: Math.min(timeout_s, 600),
  };
  put(out, "category", str(value.category, 32));
  put(out, "target_rect", parseRect(value.target_rect) ?? undefined);
  return out;
}

export function parseConfirmRequest(value: unknown): ConfirmRequest | null {
  if (!isRecord(value)) return null;
  const params = parseUiConfirmParams(value.params);
  return params ? { params } : null;
}

export function parseUiRequestControlParams(value: unknown): UiRequestControlParams | null {
  if (!isRecord(value)) return null;
  const task_id = str(value.task_id, 64);
  const reason = gateText(value.reason, 500);
  if (task_id === undefined || reason === undefined) return null;
  const out: UiRequestControlParams = { task_id, reason };
  if (Array.isArray(value.apps)) {
    out.apps = value.apps
      .filter((app): app is string => typeof app === "string" && app.trim() !== "")
      .slice(0, 16)
      .map((app) => gateText(app, 260) ?? "");
  }
  return out;
}

export function parseControlRequest(value: unknown): ControlRequest | null {
  if (!isRecord(value)) return null;
  const request_id = str(value.request_id, 128);
  const params = parseUiRequestControlParams(value.params);
  return request_id && params ? { request_id, params } : null;
}

export function parseResolution(value: unknown): Resolution | null {
  if (!isRecord(value)) return null;
  const kind = oneOf(value.kind, ["confirm", "control"] as const);
  const id = str(value.id, 128);
  const outcome = oneOf(value.outcome, ["approved", "denied", "dismissed"] as const);
  return kind && id && outcome ? { kind, id, outcome } : null;
}

export function parseWarning(value: unknown): Warning | null {
  if (!isRecord(value)) return null;
  const code = str(value.code, 64);
  const message = str(value.message, 1000);
  return code && message !== undefined ? { code, message } : null;
}

export function parseUiPoint(value: unknown): UiPoint | null {
  if (!isRecord(value)) return null;
  const style = oneOf(value.style, UI_POINT_STYLES);
  const ttl = int(value.ttl_ms);
  if (!style || ttl === undefined) return null;
  const out: UiPoint = { style, ttl_ms: Math.min(Math.max(ttl, 100), 60000) };
  put(out, "task_id", str(value.task_id, 64));
  put(out, "rect", parseRect(value.rect) ?? undefined);
  put(out, "point", parsePoint(value.point) ?? undefined);
  put(out, "label", str(value.label, 120));
  return out.rect || out.point ? out : null;
}

export function parseOverlayCommand(value: unknown): OverlayCommand | null {
  if (!isRecord(value)) return null;
  if (value.method === "ui.clear") return { method: "ui.clear" };
  if (value.method === "ui.point") {
    const params = parseUiPoint(value.params);
    return params ? { method: "ui.point", params } : null;
  }
  return null;
}

export function parseHostStatus(value: unknown): HostStatus | null {
  if (!isRecord(value) || !isRecord(value.engine) || !isRecord(value.consent)) return null;
  const state = oneOf(value.engine.state, ENGINE_STATES);
  if (!state) return null;
  const engine: HostStatus["engine"] = { state };
  put(engine, "message", str(value.engine.message, 500));
  put(engine, "version", str(value.engine.version, 64));
  const out: HostStatus = {
    engine,
    consent: { screen: value.consent.screen === true, microphone: value.consent.microphone === true },
    capture_active: value.capture_active === true,
    mic_active: value.mic_active === true,
    input_monitor_armed: value.input_monitor_armed === true,
  };
  put(out, "control_task_id", str(value.control_task_id, 64) || undefined);
  put(out, "paused_task_id", str(value.paused_task_id, 64) || undefined);
  const interrupt = parseLastInterrupt(value.last_interrupt);
  if (interrupt) out.last_interrupt = interrupt;
  return out;
}

export function parseLastInterrupt(value: unknown): LastInterrupt | null {
  if (!isRecord(value)) return null;
  const kind = str(value.kind, 32);
  if (!kind) return null;
  const out: LastInterrupt = { kind };
  put(out, "at_ms", finite(value.at_ms));
  put(out, "task_id", str(value.task_id, 64) || undefined);
  if (Array.isArray(value.released)) {
    out.released = value.released
      .filter((key): key is string => typeof key === "string" && key !== "")
      .slice(0, 32)
      .map((key) => key.slice(0, 32));
  }
  return out;
}

function parseHotkeyMap(value: unknown): HotkeyMap {
  const out: HotkeyMap = { ...DEFAULT_HOTKEYS };
  if (isRecord(value)) {
    for (const action of HOTKEY_ACTIONS) {
      const combo = str(value[action], 64);
      if (combo !== undefined) out[action] = combo;
    }
  }
  return out;
}

function parseCaptureTarget(value: unknown): CaptureTarget {
  if (isRecord(value)) {
    const id = str(value.id, 256);
    if (value.kind === "display" && id) return { kind: "display", id };
    if (value.kind === "window" && id) return { kind: "window", id };
  }
  return { kind: "auto" };
}

export function parseDesktopConfig(value: unknown): DesktopConfig | null {
  if (!isRecord(value)) return null;
  const out: DesktopConfig = {
    theme: oneOf(value.theme, ["system", "light", "dark"] as const) ?? "system",
    language: oneOf(value.language, ["auto", "es", "en"] as const) ?? "auto",
    onboarding_done: value.onboarding_done === true,
    default_mode: oneOf(value.default_mode, MODES) ?? "background",
    hotkeys: parseHotkeyMap(value.hotkeys),
    capture_target: parseCaptureTarget(value.capture_target),
  };
  const position = parsePoint(value.assistant_position);
  if (position) out.assistant_position = position;
  return out;
}

export function parseHotkeyFailures(value: unknown): HotkeyFailure[] {
  if (!Array.isArray(value)) return [];
  const out: HotkeyFailure[] = [];
  for (const item of value) {
    if (!isRecord(item)) continue;
    const action = oneOf(item.action, HOTKEY_ACTIONS);
    const combo = str(item.combo, 64);
    const message = str(item.message, 500);
    if (action && combo !== undefined && message !== undefined) out.push({ action, combo, message });
  }
  return out;
}

export function parseAppInfo(value: unknown): AppInfo | null {
  if (!isRecord(value)) return null;
  const version = str(value.version, 64);
  const platform = oneOf(value.platform, PLATFORMS);
  const arch = str(value.arch, 32) ?? "";
  return version !== undefined && platform ? { version, platform, arch } : null;
}
