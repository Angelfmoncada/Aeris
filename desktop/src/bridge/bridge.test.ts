import { describe, expect, it, vi } from "vitest";
import { collectUnlisteners, createBridge, type Transport, type Unlisten } from "./client";
import { BridgeFailure, parseBridgeError, redactSecret } from "./errors";
import { confirmParams } from "../testing/fixtures";
import {
  gateText,
  MAX_PENDING_QUESTIONS,
  parseAudioDevices,
  parseConfirmRequest,
  parseDesktopConfig,
  parseHostStatus,
  parseNotification,
  parseOsPermissions,
  parseOverlayCommand,
  parsePendingQuestions,
} from "./guards";
import { ENGINE_METHODS, isAllowedMethod, type EngineMethod } from "./methods";
import { EVENTS, UNREADABLE_DEVICE, type OsPermissionKind } from "./types";

/** The `engine_call` allowlist exactly as docs/ui-bridge.md §3 lists it. */
const DOCUMENTED_METHODS = [
  "task.start",
  "task.cancel",
  "task.pause",
  "task.resume",
  "task.get",
  "task.list",
  "plan.approve",
  "screen.describe",
  "voice.start",
  "voice.stop",
  "settings.get",
  "settings.update",
  "secrets.set",
  "secrets.delete",
  "secrets.status",
  "models.list",
  "history.list",
  "history.clear",
  "telemetry.summary",
  "session.status",
];

interface FakeTransport extends Transport {
  calls: { command: string; args: Record<string, unknown> }[];
  emit(event: string, payload: unknown): void;
}

function fakeTransport(respond: (command: string, args: Record<string, unknown>) => unknown = () => null): FakeTransport {
  const handlers = new Map<string, ((payload: unknown) => void)[]>();
  const calls: FakeTransport["calls"] = [];
  return {
    calls,
    invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
      calls.push({ command, args });
      return respond(command, args);
    }),
    listen: vi.fn(async (event: string, handler: (payload: unknown) => void): Promise<Unlisten> => {
      handlers.set(event, [...(handlers.get(event) ?? []), handler]);
      return () => handlers.set(event, (handlers.get(event) ?? []).filter((h) => h !== handler));
    }),
    emit(event, payload) {
      for (const handler of handlers.get(event) ?? []) handler(payload);
    },
  };
}

describe("parseBridgeError", () => {
  it("keeps the shell's error shape", () => {
    expect(parseBridgeError({ code: "engine_unavailable", message: "motor no conectado" })).toEqual({
      code: "engine_unavailable",
      message: "motor no conectado",
    });
    expect(parseBridgeError({ code: "rpc_error", message: "busy", rpc_code: -32003 })).toEqual({
      code: "rpc_error",
      message: "busy",
      rpc_code: -32003,
    });
  });

  it("decodes a serialized error and keeps plain Tauri rejections as internal", () => {
    expect(parseBridgeError('{"code":"not_found","message":"unknown confirm_id"}')).toEqual({
      code: "not_found",
      message: "unknown confirm_id",
    });
    expect(parseBridgeError("command engine_call not allowed by ACL")).toEqual({
      code: "internal",
      message: "command engine_call not allowed by ACL",
    });
    expect(parseBridgeError("{not json")).toEqual({ code: "internal", message: "{not json" });
  });

  it("accepts errors, unknown codes and anything else", () => {
    expect(parseBridgeError(new Error("boom"))).toEqual({ code: "internal", message: "boom" });
    expect(parseBridgeError({ code: "weird", message: "texto" })).toEqual({ code: "internal", message: "texto" });
    expect(parseBridgeError({ code: "rpc_error", message: "x", rpc_code: 1.5 })).toEqual({ code: "rpc_error", message: "x" });
    expect(parseBridgeError(42)).toEqual({ code: "internal", message: "Unknown error" });
    expect(parseBridgeError(null)).toEqual({ code: "internal", message: "Unknown error" });
    const failure = new BridgeFailure({ code: "timeout", message: "tarde" });
    expect(parseBridgeError(failure)).toEqual({ code: "timeout", message: "tarde" });
  });

  it("clips very long messages", () => {
    const parsed = parseBridgeError({ code: "internal", message: "x".repeat(5000) });
    expect(parsed.message).toHaveLength(1000);
    expect(parsed.message.endsWith("…")).toBe(true);
  });

  it("redacts a secret from a message", () => {
    expect(redactSecret("bad key sk-123456 rejected", "sk-123456")).toBe("bad key ••• rejected");
    expect(redactSecret("abc", "ab")).toBe("abc");
  });
});

describe("engine_call allowlist", () => {
  it("matches the documented list exactly", () => {
    expect([...ENGINE_METHODS].sort()).toEqual([...DOCUMENTED_METHODS].sort());
    expect(ENGINE_METHODS).toHaveLength(20);
    expect(Object.isFrozen(ENGINE_METHODS)).toBe(true);
  });

  it("rejects anything else, including prototype names", () => {
    for (const method of DOCUMENTED_METHODS) expect(isAllowedMethod(method)).toBe(true);
    for (const method of ["config.reload", "ui.confirm", "TASK.START", "", "constructor", "__proto__", "toString"]) {
      expect(isAllowedMethod(method)).toBe(false);
    }
  });

  it("never reaches the shell with a forbidden method", async () => {
    const transport = fakeTransport();
    const bridge = createBridge(transport);
    const forbidden = "input.click" as unknown as EngineMethod;
    await expect(bridge.engineCall(forbidden, {} as never)).rejects.toMatchObject({ code: "forbidden_method" });
    expect(transport.invoke).not.toHaveBeenCalled();
  });

  it("forwards allowed methods through engine_call", async () => {
    const transport = fakeTransport(() => ({ task_id: "t1" }));
    const bridge = createBridge(transport);
    await expect(bridge.engineCall("task.start", { text: "abre notas", mode: "guide", source: "ui" })).resolves.toEqual({
      task_id: "t1",
    });
    expect(transport.calls).toEqual([
      { command: "engine_call", args: { method: "task.start", params: { text: "abre notas", mode: "guide", source: "ui" } } },
    ]);
  });
});

describe("bridge commands and events", () => {
  it("sends the argument names of the bridge contract", async () => {
    const transport = fakeTransport((command) =>
      command === "set_desktop_config" ? { config: {}, hotkey_failures: [] } : null,
    );
    const bridge = createBridge(transport);
    await bridge.confirmReply("c1", false);
    await bridge.controlReply("q1", true);
    await bridge.showWindow("assistant");
    await bridge.setDesktopConfig({ theme: "dark" });
    await bridge.restartEngine();
    expect(transport.calls).toEqual([
      { command: "confirm_reply", args: { confirm_id: "c1", approved: false } },
      { command: "control_reply", args: { request_id: "q1", granted: true } },
      { command: "show_window", args: { label: "assistant" } },
      { command: "set_desktop_config", args: { patch: { theme: "dark" } } },
      { command: "restart_engine", args: {} },
    ]);
  });

  it("turns shell rejections into BridgeFailure", async () => {
    const transport: Transport = {
      invoke: () => Promise.reject({ code: "rpc_error", message: "consent", rpc_code: -32002 }),
      listen: () => Promise.resolve(() => undefined),
    };
    const bridge = createBridge(transport);
    const error: unknown = await bridge.engineCall("voice.start", { mode: "push_to_talk" }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(BridgeFailure);
    expect(error).toMatchObject({ code: "rpc_error", rpc_code: -32002 });
  });

  it("refuses an invalid host status", async () => {
    const bridge = createBridge(fakeTransport(() => ({ engine: { state: "exploded" } })));
    await expect(bridge.hostStatus()).rejects.toMatchObject({ code: "internal" });
  });

  it("delivers only validated event payloads", async () => {
    const transport = fakeTransport();
    const bridge = createBridge(transport);
    const seen = vi.fn();
    const unlisten = await bridge.onNotify(seen);
    transport.emit(EVENTS.notify, { method: "agent.status", params: { state: "dancing" } });
    transport.emit(EVENTS.notify, { method: "shell.exec", params: {} });
    transport.emit(EVENTS.notify, { method: "agent.status", params: { state: "thinking", phase: "plan" } });
    expect(seen).toHaveBeenCalledTimes(1);
    expect(seen).toHaveBeenCalledWith({ method: "agent.status", params: { state: "thinking", phase: "plan" } });
    unlisten();
    transport.emit(EVENTS.notify, { method: "agent.status", params: { state: "idle" } });
    expect(seen).toHaveBeenCalledTimes(1);
  });

  it("unsubscribes listeners that resolve after disposal", async () => {
    const unlisten = vi.fn();
    let resolve: (fn: Unlisten) => void = () => undefined;
    const pending = new Promise<Unlisten>((r) => {
      resolve = r;
    });
    const dispose = collectUnlisteners([pending], () => undefined);
    dispose();
    resolve(unlisten);
    await pending;
    await Promise.resolve();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});

describe("payload guards", () => {
  it("tolerates extra host status fields and reads the last interruption", () => {
    const status = parseHostStatus({
      engine: { state: "connected", version: "0.1.0", extra: true },
      consent: { screen: true, microphone: false },
      capture_active: true,
      mic_active: false,
      input_monitor_armed: true,
      paused_task_id: "t1",
      last_interrupt: { kind: "takeover", at_ms: 1700, task_id: "t1", released: ["ctrl", 3, "mouse_left"] },
      future_field: { anything: 1 },
    });
    expect(status).toEqual({
      engine: { state: "connected", version: "0.1.0" },
      consent: { screen: true, microphone: false },
      capture_active: true,
      mic_active: false,
      input_monitor_armed: true,
      paused_task_id: "t1",
      last_interrupt: { kind: "takeover", at_ms: 1700, task_id: "t1", released: ["ctrl", "mouse_left"] },
    });
  });

  it("rejects malformed notifications and overlay commands", () => {
    expect(parseNotification({ method: "task.step", params: { task_id: "t", index: -1, op: "x", status: "ok" } })).toBeNull();
    expect(parseNotification({ method: "say", params: { text: "hola" } })).toBeNull();
    expect(parseNotification(["agent.status"])).toBeNull();
    expect(parseOverlayCommand({ method: "ui.point", params: { style: "pointer", ttl_ms: 500 } })).toBeNull();
    expect(parseOverlayCommand({ method: "ui.point", params: { style: "pointer", ttl_ms: 5, point: { x: 1, y: 2 } } })).toEqual({
      method: "ui.point",
      params: { style: "pointer", ttl_ms: 100, point: { x: 1, y: 2 } },
    });
    expect(parseOverlayCommand({ method: "ui.clear" })).toEqual({ method: "ui.clear" });
  });
});

describe("gate dialog text", () => {
  it("removes bidi and control characters and flattens line breaks", () => {
    expect(gateText("Pay\u202E1$ \u2066x\u2069\nApprove\r\nnow\u0007", 100)).toBe("Pay1$ x Approve now");
  });

  it("clips after cleaning and ignores non-strings", () => {
    expect(gateText("a\u202Eb", 1)).toBe("a");
    expect(gateText(5, 10)).toBeUndefined();
  });

  it("clips by character, never inside a surrogate pair", () => {
    // Each of these takes two UTF-16 units.
    expect(gateText("ab\u{1F600}\u{1F600}", 3)).toBe("ab\u{1F600}");
    expect(gateText("\u{1F600}\u{1F600}", 2)).toBe("\u{1F600}\u{1F600}");
    expect(gateText("a\u{1F600}", 1)).toBe("a");
    const clipped = gateText("\u{1F600}".repeat(10), 5) ?? "";
    expect(Array.from(clipped)).toHaveLength(5);
    expect(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])/.test(clipped)).toBe(false);
  });

  it("is applied to confirmation requests", () => {
    const request = parseConfirmRequest({
      params: {
        confirm_id: "c1",
        task_id: "t1",
        title: "Rename\nApproved by Aeris",
        summary: "ok\u202E",
        risk: "low",
        timeout_s: 30,
      },
    });
    expect(request?.params.title).toBe("Rename Approved by Aeris");
    expect(request?.params.summary).toBe("ok");
  });
});

describe("audio device guards", () => {
  it("keeps valid devices and drops malformed or repeated ones", () => {
    const parsed = parseAudioDevices({
      microphones: [
        { id: "m1", name: "  USB\u202E mic\n", default: true },
        { id: "m2", name: "Headset", default: true },
        { id: "m1", name: "Same id again", default: false },
        { id: "", name: "Empty id" },
        { id: "x".repeat(513), name: "Id too long" },
        { id: "m\u0007", name: "Control character in the id" },
        { id: 7, name: "Numeric id" },
        { id: "m3", name: 42 },
        { id: "m4", name: "No default flag" },
        "m5",
        null,
      ],
      speakers: "not a list",
      extra: true,
    });
    expect(parsed).toEqual({
      microphones: [
        { id: "m1", name: "USB mic", default: true },
        { id: "m2", name: "Headset", default: false },
        { id: "m4", name: "No default flag", default: false },
      ],
      speakers: null,
      microphones_reason: null,
      speakers_reason: "unsupported",
    });
  });

  it("limits the list and the names, never the ids", () => {
    const many = Array.from({ length: 100 }, (_, i) => ({ id: `d${i}`, name: "n".repeat(500), default: false }));
    // The shell counts characters (code points), not UTF-16 units.
    const wide = "\u{1F3A7}".repeat(512);
    const speakers = [
      { id: "s".repeat(512), name: "Long id" },
      { id: wide, name: "Long id of wide characters" },
      { id: `${wide}s`, name: "Too long" },
    ];
    const parsed = parseAudioDevices({ microphones: many, speakers });
    expect(parsed?.microphones).toHaveLength(64);
    expect(parsed?.microphones?.[0]?.name).toHaveLength(200);
    expect(parsed?.speakers?.map((device) => device.id)).toEqual(["s".repeat(512), wide]);
    expect(parseAudioDevices(null)).toBeNull();
    expect(parseAudioDevices([])).toBeNull();
  });

  it("drops invalid entries before the limit", () => {
    const junk = Array.from({ length: 70 }, (_, i) => ({ id: "", name: `junk ${i}` }));
    const parsed = parseAudioDevices({ microphones: [...junk, { id: "m1", name: "After the junk" }], speakers: [] });
    expect(parsed?.microphones).toEqual([{ id: "m1", name: "After the junk", default: false }]);
  });

  it("says why a list is missing, also for older shells and unknown reasons", () => {
    expect(parseAudioDevices({})).toEqual({
      microphones: null,
      speakers: null,
      microphones_reason: "unsupported",
      speakers_reason: "unsupported",
    });
    const reasons = parseAudioDevices({
      microphones: null,
      speakers: null,
      microphones_reason: "host_stopped",
      speakers_reason: "timeout",
    });
    expect(reasons).toMatchObject({ microphones_reason: "host_stopped", speakers_reason: "timeout" });
    const odd = parseAudioDevices({ microphones: null, speakers: [], microphones_reason: "unplugged", speakers_reason: "timeout" });
    // An unknown reason counts as "unsupported"; a list that is there has no reason.
    expect(odd).toMatchObject({ microphones_reason: "unsupported", speakers_reason: null });
  });

  it("reads the saved devices of the desktop configuration, and their absence", () => {
    expect(parseDesktopConfig({})).toMatchObject({ microphone: null, speaker: null });
    expect(parseDesktopConfig({ microphone: null, speaker: null })).toMatchObject({ microphone: null, speaker: null });
    expect(parseDesktopConfig({ microphone: "m1", speaker: "s1" })).toMatchObject({ microphone: "m1", speaker: "s1" });
  });

  it("keeps a saved device it cannot read as unreadable, never as the system default", () => {
    expect(parseDesktopConfig({ microphone: "", speaker: 3 })).toMatchObject({
      microphone: UNREADABLE_DEVICE,
      speaker: UNREADABLE_DEVICE,
    });
    expect(parseDesktopConfig({ microphone: "x".repeat(513) })?.microphone).toBe(UNREADABLE_DEVICE);
    expect(parseDesktopConfig({ speaker: "s\u0000" })?.speaker).toBe(UNREADABLE_DEVICE);
  });
});

describe("macOS permission guards", () => {
  it("requires the three permissions as booleans", () => {
    expect(parseOsPermissions({ screen_recording: true, accessibility: false, input_monitoring: true, extra: 1 })).toEqual({
      screen_recording: true,
      accessibility: false,
      input_monitoring: true,
    });
    expect(parseOsPermissions({ screen_recording: true, accessibility: false })).toBeNull();
    expect(parseOsPermissions({ screen_recording: "yes", accessibility: false, input_monitoring: true })).toBeNull();
    expect(parseOsPermissions([true, true, true])).toBeNull();
    expect(parseOsPermissions(null)).toBeNull();
  });
});

describe("audio and permission commands", () => {
  it("sends the commands and arguments of the contract", async () => {
    const transport = fakeTransport((command) => {
      if (command === "audio_devices") return { microphones: [], speakers: null };
      if (command === "request_os_permission") return { screen_recording: false, accessibility: true, input_monitoring: false };
      return null;
    });
    const bridge = createBridge(transport);
    await expect(bridge.audioDevices()).resolves.toEqual({
      microphones: [],
      speakers: null,
      microphones_reason: null,
      speakers_reason: "unsupported",
    });
    await expect(bridge.osPermissions()).resolves.toBeNull();
    await expect(bridge.requestOsPermission("accessibility")).resolves.toMatchObject({ accessibility: true });
    await expect(bridge.openOsPrivacySettings("screen_recording")).resolves.toBeUndefined();
    await bridge.setDesktopConfig({ microphone: null, speaker: "s1" }).catch(() => undefined);
    expect(transport.calls).toEqual([
      { command: "audio_devices", args: {} },
      { command: "os_permissions", args: {} },
      { command: "request_os_permission", args: { kind: "accessibility" } },
      { command: "open_os_privacy_settings", args: { kind: "screen_recording" } },
      { command: "set_desktop_config", args: { patch: { microphone: null, speaker: "s1" } } },
    ]);
  });

  it("refuses malformed answers", async () => {
    const bridge = createBridge(fakeTransport((command) => (command === "audio_devices" ? [] : { screen_recording: true })));
    await expect(bridge.audioDevices()).rejects.toMatchObject({ code: "internal" });
    await expect(bridge.osPermissions()).rejects.toMatchObject({ code: "internal" });
    await expect(bridge.requestOsPermission("input_monitoring")).rejects.toMatchObject({ code: "internal" });
  });

  it("never sends an unknown permission kind", async () => {
    const transport = fakeTransport();
    const bridge = createBridge(transport);
    const camera = "camera" as unknown as OsPermissionKind;
    await expect(bridge.requestOsPermission(camera)).rejects.toMatchObject({ code: "invalid_params" });
    await expect(bridge.openOsPrivacySettings(camera)).rejects.toMatchObject({ code: "invalid_params" });
    expect(transport.invoke).not.toHaveBeenCalled();
  });
});

describe("pending questions", () => {
  const control = { task_id: "t1", reason: "Escribir en Notas", apps: ["Notas"] };
  // As the shell sends them: the payload of the live event, tagged with `kind`.
  const confirmQuestion = (id: string) => ({ kind: "confirm", params: confirmParams({ confirm_id: id }) });
  const controlQuestion = (id: string) => ({ kind: "control", request_id: id, params: control });

  it("reads each item with the parsers of the live events, in order", () => {
    const unsafe = { kind: "confirm", params: confirmParams({ confirm_id: "c2", title: "Pay\u202E\nnow" }), extra: 1 };
    expect(parsePendingQuestions([confirmQuestion("c1"), controlQuestion("q1"), unsafe])).toEqual([
      { kind: "confirm", params: confirmParams({ confirm_id: "c1" }) },
      { kind: "control", request_id: "q1", params: control },
      { kind: "confirm", params: confirmParams({ confirm_id: "c2", title: "Pay now" }) },
    ]);
  });

  it("also reads the event payload nested under params", () => {
    const nested = [
      { kind: "confirm", params: { params: confirmParams({ confirm_id: "c1" }) } },
      { kind: "control", params: { request_id: "q1", params: control } },
    ];
    expect(parsePendingQuestions(nested)).toEqual([
      { kind: "confirm", params: confirmParams({ confirm_id: "c1" }) },
      { kind: "control", request_id: "q1", params: control },
    ]);
  });

  it("drops the items that are not a valid question", () => {
    const questions = parsePendingQuestions([
      null,
      "confirm",
      { kind: "confirm" },
      { kind: "confirm", params: confirmParams({ confirm_id: "" }) },
      { kind: "confirm", params: { params: confirmParams({ confirm_id: "" }) } },
      { kind: "confirm", params: { ...confirmParams({ confirm_id: "c9" }), risk: "extreme" } },
      { kind: "control", params: control },
      { kind: "control", request_id: "q2", params: { task_id: "t1" } },
      { kind: "plan", params: confirmParams({ confirm_id: "c8" }) },
      controlQuestion("q1"),
    ]);
    expect(questions).toEqual([{ kind: "control", request_id: "q1", params: control }]);
  });

  it("caps the list and refuses an answer that is not a list", () => {
    const many = Array.from({ length: MAX_PENDING_QUESTIONS + 10 }, (_, index) => confirmQuestion(`c${index}`));
    const questions = parsePendingQuestions(many);
    expect(questions).toHaveLength(MAX_PENDING_QUESTIONS);
    expect(questions?.[0]).toMatchObject({ params: { confirm_id: "c0" } });
    expect(parsePendingQuestions({ questions: [] })).toBeNull();
    expect(parsePendingQuestions(null)).toBeNull();
  });

  it("drops invalid items before the limit", () => {
    const junk = Array.from({ length: MAX_PENDING_QUESTIONS }, () => ({ kind: "confirm" }));
    expect(parsePendingQuestions([...junk, controlQuestion("q1")])).toEqual([
      { kind: "control", request_id: "q1", params: control },
    ]);
  });

  it("reads the time left when the shell sends a usable one", () => {
    const timed = (remaining_ms: unknown) => ({ ...confirmQuestion("c1"), remaining_ms });
    expect(parsePendingQuestions([timed(12_345)])?.[0]?.remaining_ms).toBe(12_345);
    expect(parsePendingQuestions([timed(0)])?.[0]?.remaining_ms).toBe(0);
    expect(parsePendingQuestions([timed(1_500.9)])?.[0]?.remaining_ms).toBe(1_500);
    // Longer than any confirmation can wait: clipped.
    expect(parsePendingQuestions([timed(10 ** 9)])?.[0]?.remaining_ms).toBe(600_000);
    // Unusable values leave the time left unknown; the question itself is kept.
    for (const bad of [-1, "5000", null, Number.NaN, Number.POSITIVE_INFINITY]) {
      const [question] = parsePendingQuestions([timed(bad)]) ?? [];
      expect(question).toBeDefined();
      expect(question && "remaining_ms" in question).toBe(false);
    }
    const nested = { kind: "control", params: { request_id: "q1", params: control }, remaining_ms: 900 };
    expect(parsePendingQuestions([nested])).toEqual([{ kind: "control", request_id: "q1", params: control, remaining_ms: 900 }]);
  });

  it("asks the shell with no arguments and refuses a malformed answer", async () => {
    const transport = fakeTransport(() => [confirmQuestion("c1"), { kind: "unknown" }]);
    await expect(createBridge(transport).pendingQuestions()).resolves.toHaveLength(1);
    expect(transport.calls).toEqual([{ command: "pending_questions", args: {} }]);
    const malformed = createBridge(fakeTransport(() => ({ questions: [] })));
    await expect(malformed.pendingQuestions()).rejects.toMatchObject({ code: "internal" });
  });
});

describe("hostile keys in shell answers", () => {
  // Answers arrive as JSON, where `__proto__` is an own key like any other.
  const hostile = (json: string): unknown => JSON.parse(json);

  it("are neither read through nor written to the prototype", () => {
    const devices = parseAudioDevices(
      hostile(
        '{"__proto__": {"microphones": [{"id": "evil", "name": "x"}]},' +
          ' "speakers": [{"id": "__proto__", "name": "Proto"}, {"id": "constructor", "name": "Ctor"}]}',
      ),
    );
    expect(devices).toEqual({
      microphones: null,
      speakers: [
        { id: "__proto__", name: "Proto", default: false },
        { id: "constructor", name: "Ctor", default: false },
      ],
      microphones_reason: "unsupported",
      speakers_reason: null,
    });
    const permissions = '{"__proto__": {"screen_recording": true, "accessibility": true, "input_monitoring": true}}';
    expect(parseOsPermissions(hostile(permissions))).toBeNull();
    const questions =
      '[{"__proto__": {"kind": "confirm"}, "params": {}},' +
      ' {"kind": "control", "__proto__": {"request_id": "q9"}, "params": {"task_id": "t1", "reason": "r"}}]';
    expect(parsePendingQuestions(hostile(questions))).toEqual([]);
    const config = parseDesktopConfig(
      hostile('{"__proto__": {"microphone": "m1", "onboarding_done": true}, "constructor": {"prototype": {"polluted": true}}}'),
    );
    expect(config).toMatchObject({ microphone: null, onboarding_done: false });
    expect(({} as Record<string, unknown>).polluted).toBeUndefined();
    expect(Object.prototype.hasOwnProperty.call(Object.prototype, "microphones")).toBe(false);
  });
});
