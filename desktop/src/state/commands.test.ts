import { describe, expect, it, vi } from "vitest";
import type { Bridge } from "../bridge/client";
import type { AgentStatus, DesktopConfig, HostStatus, SetDesktopConfigResult } from "../bridge/types";
import { createTranslator } from "../i18n";
import { es } from "../i18n/es";
import { confirmParams, desktopConfig, hostStatus } from "../testing/fixtures";
import type { Action } from "./actions";
import { createCommands, initialUi, type UiState } from "./commands";
import { appReducer, initialState, type AppState } from "./root";

const CONFIG: DesktopConfig = desktopConfig();

type EngineHandler = (method: string, params: unknown) => Promise<unknown>;

function rpcError(rpc_code: number, message = "refused") {
  return { code: "rpc_error", message, rpc_code };
}

/** A bridge whose every call fails loudly unless the test provides it. */
function bridgeWith(overrides: Partial<Bridge>, engine?: EngineHandler): Bridge {
  const unexpected = (name: string) => vi.fn(() => Promise.reject(new Error(`unexpected call: ${name}`)));
  const base: Bridge = {
    engineCall: (engine ? vi.fn(engine) : unexpected("engineCall")) as unknown as Bridge["engineCall"],
    confirmReply: unexpected("confirmReply"),
    controlReply: unexpected("controlReply"),
    emergencyStop: unexpected("emergencyStop"),
    restartEngine: unexpected("restartEngine"),
    hostStatus: unexpected("hostStatus"),
    setConsent: unexpected("setConsent"),
    getDesktopConfig: unexpected("getDesktopConfig"),
    setDesktopConfig: unexpected("setDesktopConfig"),
    audioDevices: unexpected("audioDevices"),
    osPermissions: unexpected("osPermissions"),
    requestOsPermission: unexpected("requestOsPermission"),
    openOsPrivacySettings: unexpected("openOsPrivacySettings"),
    pendingQuestions: unexpected("pendingQuestions"),
    appInfo: unexpected("appInfo"),
    showWindow: unexpected("showWindow"),
    hideWindow: unexpected("hideWindow"),
    quitApp: unexpected("quitApp"),
    onNotify: unexpected("onNotify"),
    onOverlay: unexpected("onOverlay"),
    onConfirm: unexpected("onConfirm"),
    onControl: unexpected("onControl"),
    onResolved: unexpected("onResolved"),
    onHostStatus: unexpected("onHostStatus"),
    onWarning: unexpected("onWarning"),
  };
  return { ...base, ...overrides };
}

interface HarnessOptions {
  host?: HostStatus | null;
  agent?: AgentStatus;
  bridge?: Partial<Bridge>;
  engine?: EngineHandler;
  prepare?: (state: AppState) => AppState;
}

function harness(options: HarnessOptions = {}) {
  let state: AppState = {
    ...initialState,
    host: options.host === undefined ? hostStatus() : options.host,
    agent: options.agent ?? initialState.agent,
    desktop: { config: CONFIG, info: { version: "0.1.0", platform: "windows", arch: "x86_64" }, hotkeyFailures: [] },
  };
  if (options.prepare) state = options.prepare(state);
  let ui: UiState = initialUi;
  const actions: Action[] = [];
  const bridge = bridgeWith(options.bridge ?? {}, options.engine);
  const commands = createCommands({
    bridge,
    dispatch: (action) => {
      actions.push(action);
      state = appReducer(state, action);
    },
    getState: () => state,
    setUi: (update) => {
      ui = update(ui);
    },
    translator: () => createTranslator("es"),
    now: () => 1_000,
  });
  return {
    commands,
    bridge,
    actions,
    get ui() {
      return ui;
    },
    get state() {
      return state;
    },
    noticeKeys: () => state.notices.items.map((n) => n.key),
  };
}

describe("startTask", () => {
  it("does nothing without an engine and says so", async () => {
    const h = harness({ host: hostStatus({ engine: { state: "stopped" } }) });
    await expect(h.commands.startTask("abre notas", "background")).resolves.toBe("failed");
    expect(h.bridge.engineCall).not.toHaveBeenCalled();
    expect(h.noticeKeys()).toEqual(["error.engine_unavailable"]);
  });

  it("asks for screen consent before starting any task", async () => {
    const h = harness({ host: hostStatus({ consent: { screen: false, microphone: true } }) });
    await expect(h.commands.startTask("abre notas", "guide")).resolves.toBe("blocked");
    expect(h.ui.consentPrompt).toBe("screen");
    expect(h.bridge.engineCall).not.toHaveBeenCalled();
    expect(h.state.conversation.entries).toHaveLength(0);
  });

  it("starts the task and links it to the request", async () => {
    const engine = vi.fn(async () => ({ task_id: "t1" }));
    const h = harness({ engine });
    await expect(h.commands.startTask("  abre notas  ", "preview")).resolves.toBe("started");
    expect(engine).toHaveBeenCalledWith("task.start", { text: "abre notas", mode: "preview", source: "ui" });
    expect(h.state.conversation.entries).toMatchObject([{ kind: "request", status: "sent", taskId: "t1" }]);
  });

  it("keeps the request with a readable error when the engine refuses", async () => {
    const h = harness({ engine: () => Promise.reject(rpcError(-32003, "busy")) });
    await expect(h.commands.startTask("abre notas", "background")).resolves.toBe("failed");
    expect(h.state.conversation.entries).toMatchObject([{ kind: "request", status: "failed", error: es["error.rpc.busy"] }]);
  });

  it("ignores empty text", async () => {
    const h = harness();
    await expect(h.commands.startTask("   ", "background")).resolves.toBe("failed");
    expect(h.bridge.engineCall).not.toHaveBeenCalled();
    expect(h.noticeKeys()).toEqual([]);
  });
});

describe("push-to-talk toggle", () => {
  it("asks for microphone consent before starting", async () => {
    const h = harness({ host: hostStatus({ consent: { screen: true, microphone: false } }) });
    await h.commands.toggleMic();
    expect(h.ui.consentPrompt).toBe("microphone");
    expect(h.bridge.engineCall).not.toHaveBeenCalled();
  });

  it("explains that voice input is not available yet (-32008)", async () => {
    const h = harness({ engine: () => Promise.reject(rpcError(-32008, "voice input unavailable")) });
    await h.commands.toggleMic();
    expect(h.state.notices.items).toMatchObject([{ level: "info", key: "mic.notAvailable" }]);
    expect(h.ui).toMatchObject({ micStreamId: null, micBusy: false, consentPrompt: null });
  });

  it("offers microphone consent when the host refuses (-32002)", async () => {
    const h = harness({ engine: () => Promise.reject(rpcError(-32002, "microphone consent missing")) });
    await h.commands.toggleMic();
    expect(h.ui.consentPrompt).toBe("microphone");
    expect(h.noticeKeys()).toEqual([]);
  });

  it("starts on the first press and stops the same stream on the second", async () => {
    const engine = vi.fn(async (method: string) => (method === "voice.start" ? { stream_id: "s1" } : { ok: true }));
    const h = harness({ engine });
    await h.commands.toggleMic();
    expect(engine).toHaveBeenLastCalledWith("voice.start", { mode: "push_to_talk" });
    expect(h.ui.micStreamId).toBe("s1");
    await h.commands.toggleMic();
    expect(engine).toHaveBeenLastCalledWith("voice.stop", { stream_id: "s1" });
    expect(h.ui.micStreamId).toBeNull();
  });

  it("stops a stream started with the global shortcut using its transcript id", async () => {
    const engine = vi.fn(async () => ({ ok: true }));
    const h = harness({
      engine,
      agent: { state: "listening" },
      prepare: (state) => ({
        ...state,
        conversation: { ...state.conversation, partial: { streamId: "s9", text: "abre" } },
      }),
    });
    await h.commands.toggleMic();
    expect(engine).toHaveBeenCalledWith("voice.stop", { stream_id: "s9" });
  });

  it("points to the shortcut when the stream id is not known yet", async () => {
    const h = harness({ agent: { state: "listening" } });
    await h.commands.toggleMic();
    expect(h.bridge.engineCall).not.toHaveBeenCalled();
    expect(h.state.notices.items).toMatchObject([{ key: "mic.stopWithHotkey", vars: { combo: "Ctrl+Alt+V" } }]);
  });
});

describe("other commands", () => {
  it("asks for screen consent when describing the screen is refused", async () => {
    const h = harness({ engine: () => Promise.reject(rpcError(-32002)) });
    await h.commands.describeScreen();
    expect(h.ui.consentPrompt).toBe("screen");
    expect(h.ui.describing).toBe(false);
  });

  it("closes a confirmation that the host no longer has", async () => {
    const h = harness({
      bridge: { confirmReply: vi.fn(() => Promise.reject({ code: "not_found", message: "unknown confirm_id" })) },
      prepare: (state) => appReducer(state, { type: "confirm/add", params: confirmParams({ confirm_id: "c1" }), at: 1 }),
    });
    await h.commands.replyConfirm("c1", true);
    expect(h.state.dialogs.confirms).toHaveLength(0);
    expect(h.noticeKeys()).toEqual(["confirm.notPending"]);
  });

  it("keeps host warnings until dismissed", () => {
    const h = harness();
    h.commands.warn("input_monitor_failed", "hook not installed");
    h.commands.warn("something_new", "");
    expect(h.state.notices.items).toMatchObject([
      { level: "warning", sticky: true, key: "warning.input_monitor_failed", detail: "hook not installed" },
      { level: "warning", sticky: true, key: "warning.title", code: "something_new" },
    ]);
    expect(h.state.notices.items[1]?.detail).toBeUndefined();
  });

  it("names a lost microphone and an unavailable speaker in plain words", () => {
    const h = harness();
    h.commands.warn("microphone_lost", "USB microphone unplugged");
    h.commands.warn("speaker_unavailable", "no output device");
    expect(h.state.notices.items).toMatchObject([
      { level: "warning", sticky: true, code: "microphone_lost", key: "warning.microphone_lost", detail: "USB microphone unplugged" },
      { level: "warning", sticky: true, code: "speaker_unavailable", key: "warning.speaker_unavailable", detail: "no output device" },
    ]);
  });

  it("grants one consent and keeps the other as it was", async () => {
    const granted = hostStatus({ consent: { screen: false, microphone: true } });
    const setConsent = vi.fn(async () => granted);
    const h = harness({
      host: hostStatus({ consent: { screen: false, microphone: false } }),
      bridge: { setConsent },
    });
    h.commands.requestConsent("microphone");
    await expect(h.commands.grantConsent("microphone")).resolves.toBe(true);
    expect(setConsent).toHaveBeenCalledWith(false, true);
    expect(h.ui.consentPrompt).toBeNull();
    expect(h.state.host).toEqual(granted);
    expect(h.noticeKeys()).toEqual(["consent.granted"]);
  });

  it("restarts the engine once at a time", async () => {
    let finish: () => void = () => undefined;
    const restartEngine = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    const h = harness({ host: hostStatus({ engine: { state: "failed" } }), bridge: { restartEngine } });
    const first = h.commands.restartEngine();
    const second = h.commands.restartEngine();
    expect(h.ui.restarting).toBe(true);
    finish();
    await Promise.all([first, second]);
    expect(restartEngine).toHaveBeenCalledTimes(1);
    expect(h.ui.restarting).toBe(false);
  });
});

describe("audio device choice", () => {
  it("stores the configuration the shell saved", async () => {
    const setDesktopConfig = vi.fn(async () => ({ config: desktopConfig({ microphone: "m2" }), hotkey_failures: [] }));
    const h = harness({ bridge: { setDesktopConfig } });
    await expect(h.commands.chooseAudioDevice("microphone", "m2")).resolves.toEqual({ status: "saved" });
    expect(setDesktopConfig).toHaveBeenCalledWith({ microphone: "m2" });
    expect(h.state.desktop.config?.microphone).toBe("m2");
    expect(h.noticeKeys()).toEqual([]);
  });

  it("reports a device the host no longer lists as gone, without a notice", async () => {
    const setDesktopConfig = vi.fn(() => Promise.reject({ code: "invalid_params", message: "unknown speaker" }));
    const h = harness({ bridge: { setDesktopConfig } });
    await expect(h.commands.chooseAudioDevice("speaker", "s9")).resolves.toEqual({ status: "gone" });
    expect(setDesktopConfig).toHaveBeenCalledWith({ speaker: "s9" });
    expect(h.state.desktop.config?.speaker).toBeNull();
    expect(h.noticeKeys()).toEqual([]);
  });

  it("treats a refused system default as a plain failure", async () => {
    const error = { code: "invalid_params", message: "bad patch" };
    const setDesktopConfig = vi.fn(() => Promise.reject(error));
    const h = harness({ bridge: { setDesktopConfig } });
    await expect(h.commands.chooseAudioDevice("microphone", null)).resolves.toEqual({ status: "failed", error });
    expect(setDesktopConfig).toHaveBeenCalledWith({ microphone: null });
  });

  it("writes the configuration one call at a time, so the newest answer lands last", async () => {
    let answerFirst: (result: SetDesktopConfigResult) => void = () => undefined;
    const first = new Promise<SetDesktopConfigResult>((resolve) => {
      answerFirst = resolve;
    });
    const answers: (() => Promise<SetDesktopConfigResult>)[] = [
      () => first,
      () => Promise.reject({ code: "internal", message: "disk full" }),
      () => Promise.resolve({ config: desktopConfig({ microphone: "m1", speaker: "s2" }), hotkey_failures: [] }),
    ];
    const setDesktopConfig = vi.fn(() => {
      const answer = answers.shift();
      return answer ? answer() : Promise.reject(new Error("one call too many"));
    });
    const h = harness({ bridge: { setDesktopConfig } });
    const microphone = h.commands.chooseAudioDevice("microphone", "m1");
    const theme = h.commands.updateDesktopConfig({ theme: "dark" });
    const speaker = h.commands.chooseAudioDevice("speaker", "s2");
    await new Promise((resolve) => setTimeout(resolve, 0));
    // The later calls wait for the first answer.
    expect(setDesktopConfig).toHaveBeenCalledTimes(1);
    answerFirst({ config: desktopConfig({ microphone: "m1" }), hotkey_failures: [] });
    await expect(microphone).resolves.toEqual({ status: "saved" });
    // A failed write does not stop the ones after it.
    await expect(theme).resolves.toBeNull();
    await expect(speaker).resolves.toEqual({ status: "saved" });
    expect(setDesktopConfig.mock.calls).toEqual([[{ microphone: "m1" }], [{ theme: "dark" }], [{ speaker: "s2" }]]);
    expect(h.state.desktop.config).toMatchObject({ microphone: "m1", speaker: "s2" });
  });
});
