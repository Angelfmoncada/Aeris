import { describe, expect, it, vi } from "vitest";
import { collectUnlisteners, createBridge, type Transport, type Unlisten } from "./client";
import { BridgeFailure, parseBridgeError, redactSecret } from "./errors";
import { gateText, parseConfirmRequest, parseHostStatus, parseNotification, parseOverlayCommand } from "./guards";
import { ENGINE_METHODS, isAllowedMethod, type EngineMethod } from "./methods";
import { EVENTS } from "./types";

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
