import type { Bridge } from "../bridge/client";
import { parseBridgeError, RPC_CODES } from "../bridge/errors";
import { parseTaskList, parseTaskSummary } from "../bridge/guards";
import type {
  AudioDeviceKind,
  DesktopConfigPatch,
  Mode,
  SetDesktopConfigResult,
  TaskSource,
  TaskSummary,
  WindowLabel,
} from "../bridge/types";
import type { MessageKey, Translate, Vars } from "../i18n";
import { describeError, errorText, isConsentRefusal, isNotFound, isUnavailable } from "../lib/errors";
import { makeId } from "../lib/format";
import { formatCombo } from "../lib/keycaps";
import { platformOf } from "../lib/platform";
import type { Action, Notice, NoticeLevel } from "./actions";
import { engineConnected, type AppState } from "./root";

export type ConsentKind = "screen" | "microphone";
/** `blocked`: a consent is missing; the request was not sent and the text should be kept. */
export type StartOutcome = "started" | "blocked" | "failed";
/** `gone`: the host no longer lists that device, so the list on screen is out of date. */
export type DeviceChoice = { status: "saved" } | { status: "gone" } | { status: "failed"; error: unknown };

/** Window-local state that is not derived from the shell or the engine. */
export interface UiState {
  /** Consent the person has to grant before the last request can go ahead. */
  consentPrompt: ConsentKind | null;
  /** Voice stream started from this window (the microphone button is a toggle). */
  micStreamId: string | null;
  micBusy: boolean;
  describing: boolean;
  restarting: boolean;
}

export const initialUi: UiState = {
  consentPrompt: null,
  micStreamId: null,
  micBusy: false,
  describing: false,
  restarting: false,
};

export interface CommandDeps {
  bridge: Bridge;
  dispatch: (action: Action) => void;
  getState: () => AppState;
  setUi: (update: (ui: UiState) => UiState) => void;
  translator: () => Translate;
  now?: () => number;
}

export interface AppCommands {
  startTask(text: string, mode: Mode, source?: TaskSource): Promise<StartOutcome>;
  pauseTask(taskId: string): Promise<void>;
  resumeTask(taskId: string): Promise<void>;
  cancelTask(taskId: string): Promise<void>;
  approvePlan(taskId: string, mode: "background" | "control"): Promise<boolean>;
  describeScreen(): Promise<void>;
  emergencyStop(): Promise<void>;
  replyConfirm(confirmId: string, approved: boolean): Promise<void>;
  replyControl(requestId: string, granted: boolean): Promise<void>;
  /** Drops a confirmation whose time ran out when the host has not closed it yet. */
  dismissExpiredConfirm(confirmId: string): void;
  setConsent(screen: boolean, microphone: boolean): Promise<boolean>;
  grantConsent(kind: ConsentKind): Promise<boolean>;
  requestConsent(kind: ConsentKind): void;
  dismissConsentPrompt(): void;
  updateDesktopConfig(patch: DesktopConfigPatch): Promise<SetDesktopConfigResult | null>;
  refreshDesktopConfig(): Promise<void>;
  /** Saves the microphone or speaker (null = the system default); the caller shows the outcome. */
  chooseAudioDevice(kind: AudioDeviceKind, id: string | null): Promise<DeviceChoice>;
  restartEngine(): Promise<void>;
  toggleMic(): Promise<void>;
  /** The voice stream ended on its own (final transcript, host released the microphone). */
  micStreamEnded(streamId?: string): void;
  loadTasks(): Promise<void>;
  /** Stores task summaries fetched by a view (does not add them to the conversation). */
  mergeTasks(items: readonly TaskSummary[]): void;
  showWindow(label: WindowLabel): Promise<void>;
  hideWindow(label: WindowLabel): Promise<void>;
  quitApp(): Promise<void>;
  notify(level: NoticeLevel, key: MessageKey, vars?: Vars): void;
  warn(code: string, detail: string): void;
  reportError(error: unknown): void;
  dismissNotice(id: string): void;
  clearConversation(): void;
}

type NoticeInput = Omit<Notice, "id" | "at">;

/** Every action the interface can take; each one goes through the shell bridge. */
export function createCommands(deps: CommandDeps): AppCommands {
  const { bridge, dispatch, getState, setUi } = deps;
  const now = deps.now ?? Date.now;
  let micStream: string | null = null;
  let micPending = false;
  let describing = false;
  let restarting = false;
  // Reads and writes of the desktop configuration run one at a time, in the order they were
  // asked: each answer carries the whole configuration, so an older one must never land after a
  // newer one.
  let configCalls: Promise<unknown> = Promise.resolve();

  const patchUi = (patch: Partial<UiState>) => setUi((ui) => ({ ...ui, ...patch }));

  function inConfigOrder<T>(call: () => Promise<T>): Promise<T> {
    const next = configCalls.then(call);
    configCalls = next.catch(() => undefined);
    return next;
  }

  function pushNotice(notice: NoticeInput): void {
    dispatch({ type: "notice/add", notice: { ...notice, id: makeId("n"), at: now() } });
  }

  function notify(level: NoticeLevel, key: MessageKey, vars?: Vars): void {
    pushNotice({ level, code: key, key, sticky: false, ...(vars ? { vars } : {}) });
  }

  function reportError(error: unknown): void {
    const { key, vars } = errorText(error);
    pushNotice({ level: "error", code: parseBridgeError(error).code, key, sticky: false, ...(vars ? { vars } : {}) });
  }

  function requestConsent(kind: ConsentKind): void {
    patchUi({ consentPrompt: kind });
  }

  function setMic(streamId: string | null): void {
    micStream = streamId;
    patchUi({ micStreamId: streamId });
  }

  function ensureEngine(state: AppState, key: MessageKey = "error.engine_unavailable"): boolean {
    if (engineConnected(state)) return true;
    notify("error", key);
    return false;
  }

  async function setConsent(screen: boolean, microphone: boolean): Promise<boolean> {
    try {
      const status = await bridge.setConsent(screen, microphone);
      dispatch({ type: "host/status", status });
      return true;
    } catch (error: unknown) {
      reportError(error);
      return false;
    }
  }

  async function replyGate(kind: "confirm" | "control", id: string, yes: boolean): Promise<void> {
    try {
      if (kind === "confirm") await bridge.confirmReply(id, yes);
      else await bridge.controlReply(id, yes);
      dispatch({ type: "dialog/resolved", kind, id });
    } catch (error: unknown) {
      if (isNotFound(error)) {
        dispatch({ type: "dialog/resolved", kind, id });
        notify("info", "confirm.notPending");
      } else {
        reportError(error);
      }
    }
  }

  async function taskCall(method: "task.pause" | "task.resume", taskId: string): Promise<void> {
    try {
      await bridge.engineCall(method, { task_id: taskId });
    } catch (error: unknown) {
      reportError(error);
    }
  }

  async function startMic(state: AppState): Promise<void> {
    if (!ensureEngine(state, "mic.needsEngine")) return;
    if (state.host?.consent.microphone !== true) {
      requestConsent("microphone");
      return;
    }
    micPending = true;
    patchUi({ micBusy: true });
    try {
      const stream = await bridge.engineCall("voice.start", { mode: "push_to_talk" });
      if (typeof stream?.stream_id === "string" && stream.stream_id !== "") setMic(stream.stream_id);
    } catch (error: unknown) {
      if (isUnavailable(error)) notify("info", "mic.notAvailable");
      else if (isConsentRefusal(error)) requestConsent("microphone");
      else reportError(error);
    } finally {
      micPending = false;
      patchUi({ micBusy: false });
    }
  }

  async function stopMic(state: AppState): Promise<void> {
    const streamId = micStream ?? state.conversation.partial?.streamId ?? null;
    if (streamId === null) {
      // Started with the global shortcut and nothing heard yet: the shortcut ends it.
      const combo = state.desktop.config?.hotkeys.push_to_talk ?? "";
      const t = deps.translator();
      notify("info", "mic.stopWithHotkey", { combo: formatCombo(combo, platformOf(state.desktop.info), t) });
      return;
    }
    micPending = true;
    patchUi({ micBusy: true });
    try {
      await bridge.engineCall("voice.stop", { stream_id: streamId });
    } catch (error: unknown) {
      const parsed = parseBridgeError(error);
      if (!(parsed.code === "rpc_error" && parsed.rpc_code === RPC_CODES.notFound)) reportError(error);
    } finally {
      setMic(null);
      micPending = false;
      patchUi({ micBusy: false });
    }
  }

  return {
    async startTask(text, mode, source = "ui") {
      const clean = text.trim();
      const state = getState();
      if (clean === "" || !ensureEngine(state)) return "failed";
      if (state.host?.consent.screen !== true) {
        requestConsent("screen");
        return "blocked";
      }
      const id = makeId("r");
      dispatch({ type: "request/sent", id, text: clean, mode, at: now() });
      try {
        const ref = await bridge.engineCall("task.start", { text: clean, mode, source });
        if (typeof ref?.task_id !== "string" || ref.task_id === "") {
          throw new Error("task.start returned no task id");
        }
        dispatch({ type: "request/started", id, taskId: ref.task_id });
        return "started";
      } catch (error: unknown) {
        dispatch({ type: "request/failed", id, message: describeError(deps.translator(), error) });
        return "failed";
      }
    },

    pauseTask: (taskId) => taskCall("task.pause", taskId),
    resumeTask: (taskId) => taskCall("task.resume", taskId),

    async cancelTask(taskId) {
      try {
        await bridge.engineCall("task.cancel", { task_id: taskId, reason: "user" });
      } catch (error: unknown) {
        reportError(error);
      }
    },

    async approvePlan(taskId, mode) {
      const state = getState();
      if (!ensureEngine(state)) return false;
      if (state.host?.consent.screen !== true) {
        requestConsent("screen");
        return false;
      }
      try {
        await bridge.engineCall("plan.approve", { task_id: taskId, mode });
        return true;
      } catch (error: unknown) {
        reportError(error);
        return false;
      }
    },

    async describeScreen() {
      const state = getState();
      if (describing || !ensureEngine(state)) return;
      if (state.host?.consent.screen !== true) {
        requestConsent("screen");
        return;
      }
      describing = true;
      patchUi({ describing: true });
      try {
        const result = await bridge.engineCall("screen.describe", {});
        const text = typeof result?.text === "string" ? result.text.trim().slice(0, 8000) : "";
        if (text !== "") dispatch({ type: "describe/result", text, at: now() });
      } catch (error: unknown) {
        if (isConsentRefusal(error)) requestConsent("screen");
        else reportError(error);
      } finally {
        describing = false;
        patchUi({ describing: false });
      }
    },

    async emergencyStop() {
      try {
        await bridge.emergencyStop();
        notify("success", "emergency.done");
      } catch (error: unknown) {
        reportError(error);
      }
    },

    replyConfirm: (confirmId, approved) => replyGate("confirm", confirmId, approved),
    replyControl: (requestId, granted) => replyGate("control", requestId, granted),
    dismissExpiredConfirm: (confirmId) => dispatch({ type: "dialog/resolved", kind: "confirm", id: confirmId }),

    setConsent,

    async grantConsent(kind) {
      let consent = getState().host?.consent;
      if (!consent) {
        try {
          consent = (await bridge.hostStatus()).consent;
        } catch (error: unknown) {
          reportError(error);
          return false;
        }
      }
      // Only the permission the person just granted changes; the other keeps its value.
      const ok = await setConsent(
        kind === "screen" ? true : consent.screen,
        kind === "microphone" ? true : consent.microphone,
      );
      if (ok) {
        patchUi({ consentPrompt: null });
        notify("success", "consent.granted");
      }
      return ok;
    },

    requestConsent,
    dismissConsentPrompt: () => patchUi({ consentPrompt: null }),

    async updateDesktopConfig(patch) {
      try {
        const result = await inConfigOrder(() => bridge.setDesktopConfig(patch));
        dispatch({ type: "desktop/config", config: result.config });
        if (patch.hotkeys !== undefined) {
          dispatch({ type: "desktop/hotkeyFailures", failures: result.hotkey_failures });
        }
        return result;
      } catch (error: unknown) {
        reportError(error);
        return null;
      }
    },

    async refreshDesktopConfig() {
      try {
        dispatch({ type: "desktop/config", config: await inConfigOrder(() => bridge.getDesktopConfig()) });
      } catch (error: unknown) {
        reportError(error);
      }
    },

    async chooseAudioDevice(kind, id) {
      const patch: DesktopConfigPatch = kind === "microphone" ? { microphone: id } : { speaker: id };
      try {
        const result = await inConfigOrder(() => bridge.setDesktopConfig(patch));
        dispatch({ type: "desktop/config", config: result.config });
        return { status: "saved" };
      } catch (error: unknown) {
        // The shell refuses an id that is not in the host's current list (the system default
        // is always accepted, so a refusal of null is a plain failure).
        if (id !== null && parseBridgeError(error).code === "invalid_params") return { status: "gone" };
        return { status: "failed", error };
      }
    },

    async restartEngine() {
      if (restarting) return;
      restarting = true;
      patchUi({ restarting: true });
      try {
        await bridge.restartEngine();
      } catch (error: unknown) {
        reportError(error);
      } finally {
        restarting = false;
        patchUi({ restarting: false });
      }
    },

    async toggleMic() {
      if (micPending) return;
      const state = getState();
      const active = micStream !== null || state.agent.state === "listening";
      await (active ? stopMic(state) : startMic(state));
    },

    micStreamEnded(streamId) {
      if (micStream !== null && (streamId === undefined || streamId === micStream)) setMic(null);
    },

    async loadTasks() {
      try {
        const [list, session] = await Promise.all([
          bridge.engineCall("task.list", { limit: 50 }),
          bridge.engineCall("session.status", {}),
        ]);
        dispatch({ type: "tasks/loaded", items: parseTaskList(list) ?? [] });
        const active = parseTaskSummary(session?.active_task);
        // The task in progress also belongs in the conversation (e.g. after reopening the window).
        if (active) dispatch({ type: "task/updated", task: active });
      } catch (error: unknown) {
        reportError(error);
      }
    },

    mergeTasks: (items) => dispatch({ type: "tasks/loaded", items }),

    async showWindow(label) {
      try {
        await bridge.showWindow(label);
      } catch (error: unknown) {
        reportError(error);
      }
    },

    async hideWindow(label) {
      try {
        await bridge.hideWindow(label);
      } catch (error: unknown) {
        reportError(error);
      }
    },

    async quitApp() {
      try {
        await bridge.quitApp();
      } catch (error: unknown) {
        reportError(error);
      }
    },

    notify,

    warn(code, detail) {
      const key = `warning.${code}`;
      pushNotice({
        level: "warning",
        code,
        key: isWarningKey(key) ? key : "warning.title",
        sticky: true,
        ...(detail !== "" ? { detail } : {}),
      });
    },

    reportError,
    dismissNotice: (id) => dispatch({ type: "notice/dismiss", id }),
    clearConversation: () => dispatch({ type: "conversation/clear" }),
  };
}

const WARNING_KEYS: ReadonlySet<string> = new Set<MessageKey>([
  "warning.capture_exclusion_failed",
  "warning.input_monitor_failed",
  "warning.hotkey_failed",
  "warning.microphone_lost",
  "warning.speaker_unavailable",
]);

function isWarningKey(key: string): key is MessageKey {
  return WARNING_KEYS.has(key);
}
