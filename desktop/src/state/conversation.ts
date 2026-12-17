import type { Mode, Say } from "../bridge/types";
import type { Action } from "./actions";

export const MAX_ENTRIES = 300;
export const MAX_THREAD_ITEMS = 400;
const MAX_SAY = 8000;

export type RequestStatus = "sending" | "sent" | "failed";

/** One item of the conversation feed. */
export type Entry =
  | { kind: "request"; id: string; text: string; mode: Mode; at: number; status: RequestStatus; taskId?: string; error?: string }
  | { kind: "task"; id: string; taskId: string; at: number }
  | { kind: "agent"; id: string; text: string; final: boolean; utteranceId?: string; at: number }
  | { kind: "heard"; id: string; text: string; at: number }
  | { kind: "describe"; id: string; text: string; at: number }
  | { kind: "error"; id: string; code: string; message: string; taskId?: string; at: number };

/** Live timeline of one task: its steps (data lives in the tasks slice) and what Aeris said. */
export type ThreadItem =
  | { kind: "step"; index: number }
  | { kind: "say"; id: string; text: string; final: boolean; utteranceId?: string; at: number };

type SayItem = Extract<ThreadItem, { kind: "say" }>;
type AgentEntry = Extract<Entry, { kind: "agent" }>;

export interface ConversationState {
  entries: readonly Entry[];
  threads: Readonly<Record<string, readonly ThreadItem[]>>;
  /** Partial transcript of the voice stream in progress. */
  partial: { streamId: string; text: string } | null;
  lastSay: { text: string; at: number; taskId?: string } | null;
  nextId: number;
}

export const initialConversation: ConversationState = {
  entries: [],
  threads: {},
  partial: null,
  lastSay: null,
  nextId: 1,
};

/**
 * Streaming `say` text. Each message for an utterance is treated as a snapshot of the whole text
 * so far; a chunk that does not extend the previous snapshot is appended as a delta.
 */
export function mergeSayText(previous: string, incoming: string): string {
  if (incoming === "") return previous;
  if (incoming.startsWith(previous)) return incoming.slice(0, MAX_SAY);
  return (previous + incoming).slice(0, MAX_SAY);
}

/**
 * Which earlier message a `say` continues: the same `utterance_id`, or, without an id, the last
 * unfinished message that has no id either. -1 starts a new message.
 */
function continues(
  item: { utteranceId?: string; final: boolean },
  say: Say,
): boolean {
  return say.utterance_id !== undefined
    ? item.utteranceId === say.utterance_id
    : item.utteranceId === undefined && !item.final;
}

function findSay(items: readonly ThreadItem[], say: Say): number {
  for (let i = items.length - 1; i >= 0; i -= 1) {
    const item = items[i];
    if (item?.kind === "say" && continues(item, say)) return i;
  }
  return -1;
}

function findAgent(entries: readonly Entry[], say: Say): number {
  for (let i = entries.length - 1; i >= 0; i -= 1) {
    const entry = entries[i];
    if (entry?.kind === "agent" && continues(entry, say)) return i;
  }
  return -1;
}

function referencesTask(entry: Entry, taskId: string): boolean {
  return (entry.kind === "request" || entry.kind === "task") && entry.taskId === taskId;
}

function takeId(state: ConversationState): [string, ConversationState] {
  return [`e${state.nextId}`, { ...state, nextId: state.nextId + 1 }];
}

function capEntries(state: ConversationState): ConversationState {
  if (state.entries.length <= MAX_ENTRIES) return state;
  const entries = state.entries.slice(state.entries.length - MAX_ENTRIES);
  const kept = new Set(
    entries.flatMap((e) => ((e.kind === "task" || e.kind === "request") && e.taskId ? [e.taskId] : [])),
  );
  const threads = Object.fromEntries(Object.entries(state.threads).filter(([id]) => kept.has(id)));
  return { ...state, entries, threads };
}

function append(state: ConversationState, make: (id: string) => Entry): ConversationState {
  const [id, next] = takeId(state);
  return capEntries({ ...next, entries: [...next.entries, make(id)] });
}

/** Adds a feed entry for a task that started outside this window (voice, assistant, MCP). */
function ensureTaskEntry(state: ConversationState, taskId: string, at: number, text?: string): ConversationState {
  if (state.entries.some((e) => referencesTask(e, taskId))) return state;
  // A request sent from this window that has not received its task id yet will claim it.
  const pending = state.entries.some((e) => e.kind === "request" && e.status === "sending" && e.text === text);
  if (text !== undefined && pending) return state;
  return append(state, (id) => ({ kind: "task", id, taskId, at }));
}

function sayInThread(state: ConversationState, taskId: string, say: Say, at: number): [ConversationState, string] {
  let next = ensureTaskEntry(state, taskId, at);
  const thread = next.threads[taskId] ?? [];
  const index = findSay(thread, say);
  let items: ThreadItem[];
  let text = say.text;
  if (index >= 0) {
    const current = thread[index] as SayItem;
    text = mergeSayText(current.text, say.text);
    items = thread.map((item, i) => (i === index ? { ...current, text, final: say.final } : item));
  } else {
    const [id, withNext] = takeId(next);
    next = withNext;
    const item: SayItem = {
      kind: "say",
      id,
      text,
      final: say.final,
      at,
      ...(say.utterance_id !== undefined ? { utteranceId: say.utterance_id } : {}),
    };
    items = [...thread, item].slice(-MAX_THREAD_ITEMS);
  }
  return [{ ...next, threads: { ...next.threads, [taskId]: items } }, text];
}

function sayInFeed(state: ConversationState, say: Say, at: number): [ConversationState, string] {
  const index = findAgent(state.entries, say);
  if (index >= 0) {
    const current = state.entries[index] as AgentEntry;
    const text = mergeSayText(current.text, say.text);
    const entries = state.entries.map((e, i) => (i === index ? { ...current, text, final: say.final } : e));
    return [{ ...state, entries }, text];
  }
  const next = append(state, (id) => ({
    kind: "agent",
    id,
    text: say.text,
    final: say.final,
    at,
    ...(say.utterance_id !== undefined ? { utteranceId: say.utterance_id } : {}),
  }));
  return [next, say.text];
}

function applySay(state: ConversationState, say: Say, at: number): ConversationState {
  const [next, text] =
    say.task_id !== undefined ? sayInThread(state, say.task_id, say, at) : sayInFeed(state, say, at);
  const lastSay = { text, at, ...(say.task_id !== undefined ? { taskId: say.task_id } : {}) };
  return { ...next, lastSay };
}

export function conversationReducer(state: ConversationState, action: Action): ConversationState {
  switch (action.type) {
    case "request/sent":
      return capEntries({
        ...state,
        entries: [
          ...state.entries,
          { kind: "request", id: action.id, text: action.text, mode: action.mode, at: action.at, status: "sending" },
        ],
      });
    case "request/started": {
      const entries = state.entries
        .filter((e) => !(e.kind === "task" && e.taskId === action.taskId))
        .map((e) =>
          e.kind === "request" && e.id === action.id ? { ...e, status: "sent" as const, taskId: action.taskId } : e,
        );
      return { ...state, entries };
    }
    case "request/failed":
      return {
        ...state,
        entries: state.entries.map((e) =>
          e.kind === "request" && e.id === action.id ? { ...e, status: "failed" as const, error: action.message } : e,
        ),
      };
    case "task/updated":
      return ensureTaskEntry(state, action.task.task_id, action.task.created_ms, action.task.text);
    case "task/step": {
      const { task_id: taskId, index } = action.step;
      const next = ensureTaskEntry(state, taskId, action.at);
      const thread = next.threads[taskId] ?? [];
      if (thread.some((item) => item.kind === "step" && item.index === index)) return next;
      const items: ThreadItem[] = [...thread, { kind: "step" as const, index }].slice(-MAX_THREAD_ITEMS);
      return { ...next, threads: { ...next.threads, [taskId]: items } };
    }
    case "say":
      return applySay(state, action.say, action.at);
    case "transcript": {
      const { transcript } = action;
      if (!transcript.final) {
        return { ...state, partial: { streamId: transcript.stream_id, text: transcript.text } };
      }
      const cleared = { ...state, partial: null };
      const text = transcript.text.trim();
      return text === "" ? cleared : append(cleared, (id) => ({ kind: "heard", id, text, at: action.at }));
    }
    case "engine/error": {
      const { code, message, task_id: taskId } = action.error;
      return append(state, (id) => ({
        kind: "error",
        id,
        code,
        message,
        at: action.at,
        ...(taskId !== undefined ? { taskId } : {}),
      }));
    }
    case "describe/result":
      return append(state, (id) => ({ kind: "describe", id, text: action.text, at: action.at }));
    case "conversation/clear":
      return { ...initialConversation, nextId: state.nextId };
    default:
      return state;
  }
}
