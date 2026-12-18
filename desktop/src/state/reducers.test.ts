import { describe, expect, it } from "vitest";
import type { PendingQuestion } from "../bridge/types";
import { confirmParams, hostStatus, step, task } from "../testing/fixtures";
import type { Action, Notice } from "./actions";
import { conversationReducer, initialConversation, MAX_ENTRIES, mergeSayText, type ConversationState } from "./conversation";
import { dialogsReducer, gateKey, initialDialogs, MAX_RESOLVED_GATES, restoreActions } from "./dialogs";
import { initialNotices, MAX_NOTICES, noticesReducer } from "./notices";
import { appReducer, engineConnected, initialState, notificationToAction } from "./root";
import {
  activeTask,
  awaitsPlanApproval,
  initialTasks,
  isTerminal,
  MAX_TASKS,
  sortedTasks,
  stepsOf,
  tasksReducer,
} from "./tasks";

function run<S>(reducer: (state: S, action: Action) => S, initial: S, actions: readonly Action[]): S {
  return actions.reduce(reducer, initial);
}

const converse = (actions: readonly Action[], from: ConversationState = initialConversation) =>
  run(conversationReducer, from, actions);

describe("tasks reducer", () => {
  it("keeps the newest version of a task when updates arrive out of order", () => {
    const fresh = task({ task_id: "t1", state: "running", updated_ms: 200 });
    const stale = task({ task_id: "t1", state: "queued", updated_ms: 100 });
    const state = run(tasksReducer, initialTasks, [
      { type: "task/updated", task: fresh },
      { type: "tasks/loaded", items: [stale] },
    ]);
    expect(state.byId.t1?.state).toBe("running");
  });

  it("stores live steps by index and returns them in order", () => {
    const state = run(tasksReducer, initialTasks, [
      { type: "task/step", step: step({ task_id: "t1", index: 2, op: "type" }), at: 3 },
      { type: "task/step", step: step({ task_id: "t1", index: 0, op: "focus" }), at: 1 },
      { type: "task/step", step: step({ task_id: "t1", index: 1, status: "running" }), at: 2 },
      { type: "task/step", step: step({ task_id: "t1", index: 1, status: "ok" }), at: 4 },
    ]);
    const steps = stepsOf(state, "t1");
    expect(steps.map((s) => s.index)).toEqual([0, 1, 2]);
    expect(steps[1]?.status).toBe("ok");
    expect(stepsOf(state, "unknown")).toEqual([]);
  });

  it("evicts the oldest finished tasks and never an open one", () => {
    const finished = Array.from({ length: MAX_TASKS + 5 }, (_, i) =>
      task({ task_id: `done-${i}`, state: "completed", created_ms: i + 1, updated_ms: i + 1 }),
    );
    const open = task({ task_id: "open", state: "running", created_ms: 0, updated_ms: 0 });
    const state = tasksReducer(initialTasks, { type: "tasks/loaded", items: [open, ...finished] });
    expect(Object.keys(state.byId)).toHaveLength(MAX_TASKS);
    expect(state.byId.open).toBeDefined();
    expect(state.byId["done-0"]).toBeUndefined();
    expect(state.byId["done-5"]).toBeUndefined();
    expect(state.byId["done-6"]).toBeDefined();
  });

  it("sorts by creation, newest first", () => {
    const state = tasksReducer(initialTasks, {
      type: "tasks/loaded",
      items: [task({ task_id: "a", created_ms: 1 }), task({ task_id: "b", created_ms: 3 }), task({ task_id: "c", created_ms: 2 })],
    });
    expect(sortedTasks(state).map((t) => t.task_id)).toEqual(["b", "c", "a"]);
  });

  it("finds the task the person can act on", () => {
    const state = tasksReducer(initialTasks, {
      type: "tasks/loaded",
      items: [
        task({ task_id: "old", state: "paused", updated_ms: 10 }),
        task({ task_id: "new", state: "running", updated_ms: 20 }),
        task({ task_id: "done", state: "completed", updated_ms: 30 }),
      ],
    });
    expect(activeTask(state, { state: "acting", task_id: "old" })?.task_id).toBe("old");
    expect(activeTask(state, { state: "idle" })?.task_id).toBe("new");
    expect(activeTask(state, { state: "idle", task_id: "done" })?.task_id).toBe("new");
    const allDone = tasksReducer(initialTasks, { type: "tasks/loaded", items: [task({ task_id: "x", state: "failed" })] });
    expect(activeTask(allDone, { state: "idle" })).toBeNull();
  });

  it("recognizes terminal states and plans waiting for approval", () => {
    expect(isTerminal({ state: "cancelled" })).toBe(true);
    expect(isTerminal({ state: "waiting_user" })).toBe(false);
    expect(awaitsPlanApproval(task({ task_id: "p", mode: "preview", state: "waiting_user" }))).toBe(true);
    expect(awaitsPlanApproval(task({ task_id: "g", mode: "guide", state: "waiting_user" }))).toBe(false);
  });
});

describe("conversation reducer", () => {
  it("links a request to its task without a duplicate entry when task.updated arrives first", () => {
    const state = converse([
      { type: "request/sent", id: "r1", text: "abre notas", mode: "background", at: 1 },
      { type: "task/updated", task: task({ task_id: "t1", text: "abre notas" }) },
      { type: "request/started", id: "r1", taskId: "t1" },
    ]);
    expect(state.entries).toHaveLength(1);
    expect(state.entries[0]).toMatchObject({ kind: "request", status: "sent", taskId: "t1" });
  });

  it("removes a task entry created for the same task before the request learned its id", () => {
    const state = converse([
      { type: "request/sent", id: "r1", text: "abre notas", mode: "background", at: 1 },
      { type: "task/updated", task: task({ task_id: "t1", text: "abre la app de notas" }) },
      { type: "request/started", id: "r1", taskId: "t1" },
    ]);
    expect(state.entries.map((e) => e.kind)).toEqual(["request"]);
    const again = conversationReducer(state, { type: "task/updated", task: task({ task_id: "t1", updated_ms: 5 }) });
    expect(again).toBe(state);
  });

  it("adds one entry for a task started elsewhere and marks failed requests", () => {
    const state = converse([
      { type: "task/updated", task: task({ task_id: "voice-1", text: "silencia el volumen" }) },
      { type: "task/updated", task: task({ task_id: "voice-1", updated_ms: 2_000 }) },
      { type: "request/sent", id: "r2", text: "haz algo", mode: "guide", at: 3 },
      { type: "request/failed", id: "r2", message: "Motor no conectado" },
    ]);
    expect(state.entries.map((e) => e.kind)).toEqual(["task", "request"]);
    expect(state.entries[1]).toMatchObject({ status: "failed", error: "Motor no conectado" });
  });

  it("keeps each step once in the task thread", () => {
    const state = converse([
      { type: "task/step", step: step({ task_id: "t1", index: 0 }), at: 1 },
      { type: "task/step", step: step({ task_id: "t1", index: 1 }), at: 2 },
      { type: "task/step", step: step({ task_id: "t1", index: 0, status: "failed" }), at: 3 },
    ]);
    expect(state.threads.t1).toEqual([
      { kind: "step", index: 0 },
      { kind: "step", index: 1 },
    ]);
    expect(state.entries.filter((e) => e.kind === "task")).toHaveLength(1);
  });

  it("streams a say message as snapshots and deltas of one utterance", () => {
    const state = converse([
      { type: "say", say: { text: "Hola", final: false, utterance_id: "u1" }, at: 1 },
      { type: "say", say: { text: "Hola, ¿qué", final: false, utterance_id: "u1" }, at: 2 },
      { type: "say", say: { text: " tal?", final: true, utterance_id: "u1" }, at: 3 },
      { type: "say", say: { text: "Otra cosa", final: true }, at: 4 },
    ]);
    const agents = state.entries.filter((e) => e.kind === "agent");
    expect(agents).toHaveLength(2);
    expect(agents[0]).toMatchObject({ text: "Hola, ¿qué tal?", final: true });
    expect(state.lastSay).toEqual({ text: "Otra cosa", at: 4 });
  });

  it("continues an unfinished message without id until it is final", () => {
    const state = converse([
      { type: "say", say: { text: "Abriendo", final: false }, at: 1 },
      { type: "say", say: { text: "Abriendo Notas", final: true }, at: 2 },
      { type: "say", say: { text: "Listo", final: true }, at: 3 },
    ]);
    expect(state.entries.map((e) => (e.kind === "agent" ? e.text : e.kind))).toEqual(["Abriendo Notas", "Listo"]);
  });

  it("puts what Aeris says about a task in that task's thread", () => {
    const state = converse([{ type: "say", say: { text: "Voy a abrir Notas", final: true, task_id: "t9" }, at: 7 }]);
    expect(state.entries).toEqual([{ kind: "task", id: "e1", taskId: "t9", at: 7 }]);
    expect(state.threads.t9).toMatchObject([{ kind: "say", text: "Voy a abrir Notas", final: true }]);
    expect(state.lastSay).toEqual({ text: "Voy a abrir Notas", at: 7, taskId: "t9" });
  });

  it("merges say text by snapshot or delta", () => {
    expect(mergeSayText("Hola", "Hola mundo")).toBe("Hola mundo");
    expect(mergeSayText("Hola", " mundo")).toBe("Hola mundo");
    expect(mergeSayText("Hola", "")).toBe("Hola");
    expect(mergeSayText("", "Hola")).toBe("Hola");
  });

  it("shows the partial transcript and logs what was heard", () => {
    const partial = converse([{ type: "transcript", transcript: { text: "abre", final: false, stream_id: "s1" }, at: 1 }]);
    expect(partial.partial).toEqual({ streamId: "s1", text: "abre" });
    const heard = conversationReducer(partial, {
      type: "transcript",
      transcript: { text: "  abre notas ", final: true, stream_id: "s1" },
      at: 2,
    });
    expect(heard.partial).toBeNull();
    expect(heard.entries).toMatchObject([{ kind: "heard", text: "abre notas" }]);
    const silent = conversationReducer(partial, {
      type: "transcript",
      transcript: { text: "   ", final: true, stream_id: "s1" },
      at: 2,
    });
    expect(silent.partial).toBeNull();
    expect(silent.entries).toHaveLength(0);
  });

  it("logs engine errors and screen descriptions", () => {
    const state = converse([
      { type: "engine/error", error: { code: "provider_error", message: "Sin clave", task_id: "t1" }, at: 1 },
      { type: "describe/result", text: "Hay una ventana de Notas abierta.", at: 2 },
    ]);
    expect(state.entries).toMatchObject([
      { kind: "error", code: "provider_error", message: "Sin clave", taskId: "t1" },
      { kind: "describe", text: "Hay una ventana de Notas abierta." },
    ]);
  });

  it("caps the feed and keeps ids unique after clearing", () => {
    const many: Action[] = Array.from({ length: MAX_ENTRIES + 10 }, (_, i) => ({
      type: "describe/result" as const,
      text: `texto ${i}`,
      at: i,
    }));
    const state = converse(many);
    expect(state.entries).toHaveLength(MAX_ENTRIES);
    expect(state.entries[0]?.id).toBe("e11");
    const cleared = conversationReducer(state, { type: "conversation/clear" });
    expect(cleared.entries).toHaveLength(0);
    expect(cleared.nextId).toBe(state.nextId);
  });
});

describe("dialogs reducer", () => {
  it("queues each gate once and removes it when resolved", () => {
    const state = run(dialogsReducer, initialDialogs, [
      { type: "confirm/add", params: confirmParams({ confirm_id: "c1" }), at: 1 },
      { type: "confirm/add", params: confirmParams({ confirm_id: "c1" }), at: 2 },
      { type: "confirm/add", params: confirmParams({ confirm_id: "c2" }), at: 3 },
      { type: "control/add", requestId: "q1", params: { task_id: "t1", reason: "Escribir en Notas" }, at: 4 },
      { type: "control/add", requestId: "q1", params: { task_id: "t1", reason: "Escribir en Notas" }, at: 5 },
      { type: "dialog/resolved", kind: "confirm", id: "c1" },
    ]);
    expect(state.confirms.map((c) => c.params.confirm_id)).toEqual(["c2"]);
    expect(state.confirms[0]?.receivedAt).toBe(3);
    expect(state.controls).toHaveLength(1);
  });

  it("drops the gates of a task that finished", () => {
    const state = run(dialogsReducer, initialDialogs, [
      { type: "confirm/add", params: confirmParams({ confirm_id: "c1", task_id: "t1" }), at: 1 },
      { type: "confirm/add", params: confirmParams({ confirm_id: "c2", task_id: "t2" }), at: 2 },
      { type: "control/add", requestId: "q1", params: { task_id: "t1", reason: "r" }, at: 3 },
    ]);
    const running = dialogsReducer(state, { type: "task/updated", task: task({ task_id: "t1", state: "running" }) });
    expect(running).toBe(state);
    const finished = dialogsReducer(state, { type: "task/updated", task: task({ task_id: "t1", state: "cancelled" }) });
    expect(finished.confirms.map((c) => c.params.confirm_id)).toEqual(["c2"]);
    expect(finished.controls).toHaveLength(0);
  });

  it("restores the gates the shell still holds, oldest first, once each", () => {
    const control = { task_id: "t1", reason: "Escribir en Notas" };
    const questions: PendingQuestion[] = [
      { kind: "confirm", params: confirmParams({ confirm_id: "c1" }), remaining_ms: 4_000 },
      { kind: "control", request_id: "q1", params: control },
      { kind: "confirm", params: confirmParams({ confirm_id: "c2" }) },
      { kind: "confirm", params: confirmParams({ confirm_id: "c3" }), remaining_ms: 1_000 },
    ];
    const actions = restoreActions(questions, 100);
    expect(actions).toEqual([
      { type: "confirm/add", params: confirmParams({ confirm_id: "c1" }), at: 97, deadline: 4_100 },
      { type: "control/add", requestId: "q1", params: control, at: 98 },
      { type: "confirm/add", params: confirmParams({ confirm_id: "c2" }), at: 99, timeUncertain: true },
      { type: "confirm/add", params: confirmParams({ confirm_id: "c3" }), at: 100, deadline: 1_100 },
    ]);
    // c1 is already on screen from the live event: it keeps its place and time. c3 was resolved
    // while the list was on its way: it does not come back.
    const live = run(dialogsReducer, initialDialogs, [
      { type: "confirm/add", params: confirmParams({ confirm_id: "c1" }), at: 5 },
      { type: "dialog/resolved", kind: "confirm", id: "c3" },
    ]);
    const state = run(dialogsReducer, live, actions);
    expect(state.confirms.map((c) => [c.params.confirm_id, c.receivedAt])).toEqual([
      ["c1", 5],
      ["c2", 99],
    ]);
    expect(state.confirms[0]?.deadline).toBeUndefined();
    expect(state.confirms[1]).toMatchObject({ timeUncertain: true });
    expect(state.controls.map((c) => c.requestId)).toEqual(["q1"]);
  });

  it("never counts down past the timeout of the confirmation", () => {
    const question: PendingQuestion = {
      kind: "confirm",
      params: confirmParams({ confirm_id: "c1", timeout_s: 30 }),
      remaining_ms: 600_000,
    };
    expect(restoreActions([question], 1_000)).toEqual([
      { type: "confirm/add", params: confirmParams({ confirm_id: "c1", timeout_s: 30 }), at: 1_000, deadline: 31_000 },
    ]);
  });

  it("never shows again a gate removed in any way", () => {
    const gates: Action[] = [
      { type: "confirm/add", params: confirmParams({ confirm_id: "c1", task_id: "t1" }), at: 1 },
      { type: "confirm/add", params: confirmParams({ confirm_id: "c2", task_id: "t2" }), at: 2 },
      { type: "control/add", requestId: "q1", params: { task_id: "t2", reason: "r" }, at: 3 },
      { type: "control/add", requestId: "q2", params: { task_id: "t3", reason: "r" }, at: 4 },
    ];
    const removed = run(dialogsReducer, initialDialogs, [
      ...gates,
      // Answered here or in another window, or closed after its time ran out.
      { type: "dialog/resolved", kind: "confirm", id: "c1" },
      { type: "dialog/resolved", kind: "control", id: "q2" },
      // Dropped with its task.
      { type: "task/updated", task: task({ task_id: "t2", state: "failed" }) },
    ]);
    expect(removed.confirms).toEqual([]);
    expect(removed.controls).toEqual([]);
    expect(removed.resolved).toEqual([
      gateKey("confirm", "c1"),
      gateKey("control", "q2"),
      gateKey("confirm", "c2"),
      gateKey("control", "q1"),
    ]);
    expect(run(dialogsReducer, removed, gates)).toBe(removed);
  });

  it("remembers a bounded number of removed gates", () => {
    const resolutions: Action[] = Array.from({ length: MAX_RESOLVED_GATES + 5 }, (_, index) => ({
      type: "dialog/resolved",
      kind: "confirm",
      id: `c${index}`,
    }));
    const state = run(dialogsReducer, initialDialogs, resolutions);
    expect(state.resolved).toHaveLength(MAX_RESOLVED_GATES);
    expect(state.resolved[0]).toBe(gateKey("confirm", "c5"));
    // The oldest ones are forgotten: an id that old can be shown again.
    const again = dialogsReducer(state, { type: "confirm/add", params: confirmParams({ confirm_id: "c0" }), at: 1 });
    expect(again.confirms).toHaveLength(1);
  });
});

describe("notices reducer", () => {
  let counter = 0;
  const notice = (overrides: Partial<Notice> = {}): Notice => {
    counter += 1;
    return { id: `n${counter}`, level: "info", code: "c", key: "common.saved", at: counter, sticky: false, ...overrides };
  };

  it("replaces an identical notice instead of stacking it", () => {
    const first = notice({ code: "hotkey_failed", key: "warning.hotkey_failed", detail: "ctrl+alt+v" });
    const second = { ...first, id: "again" };
    const other = notice({ code: "hotkey_failed", key: "warning.hotkey_failed", detail: "ctrl+alt+p" });
    const state = run(noticesReducer, initialNotices, [
      { type: "notice/add", notice: first },
      { type: "notice/add", notice: second },
      { type: "notice/add", notice: other },
    ]);
    expect(state.items.map((n) => n.id)).toEqual(["again", other.id]);
  });

  it("keeps sticky warnings when the stack overflows", () => {
    const sticky = notice({ code: "input_monitor_failed", level: "warning", sticky: true });
    const actions: Action[] = [sticky, ...Array.from({ length: MAX_NOTICES }, (_, i) => notice({ code: `x${i}` }))].map(
      (n) => ({ type: "notice/add", notice: n }),
    );
    const state = run(noticesReducer, initialNotices, actions);
    expect(state.items).toHaveLength(MAX_NOTICES);
    expect(state.items[0]?.id).toBe(sticky.id);
    expect(state.items.some((n) => n.code === "x0")).toBe(false);
    const dismissed = noticesReducer(state, { type: "notice/dismiss", id: sticky.id });
    expect(dismissed.items.some((n) => n.id === sticky.id)).toBe(false);
  });
});

describe("root reducer", () => {
  it("returns the same state when nothing changes", () => {
    expect(appReducer(initialState, { type: "tasks/loaded", items: [] })).toBe(initialState);
  });

  it("clears a stale agent state when the engine goes away", () => {
    const acting = appReducer(initialState, { type: "agent/status", status: { state: "acting", task_id: "t1" } });
    const stopped = appReducer(acting, { type: "host/status", status: hostStatus({ engine: { state: "stopped" } }) });
    expect(stopped.agent).toEqual({ state: "idle" });
    expect(engineConnected(stopped)).toBe(false);
    const connected = appReducer(stopped, { type: "host/status", status: hostStatus() });
    expect(engineConnected(connected)).toBe(true);
  });

  it("maps validated notifications to actions", () => {
    expect(notificationToAction({ method: "agent.status", params: { state: "thinking" } }, 5)).toEqual({
      type: "agent/status",
      status: { state: "thinking" },
    });
    expect(notificationToAction({ method: "task.step", params: step({ task_id: "t", index: 0 }) }, 5)).toMatchObject({
      type: "task/step",
      at: 5,
    });
    expect(notificationToAction({ method: "audio.stop", params: {} }, 5)).toBeNull();
    expect(notificationToAction({ method: "host.hotkey", params: { action: "push_to_talk", pressed: true } }, 5)).toBeNull();
  });
});
