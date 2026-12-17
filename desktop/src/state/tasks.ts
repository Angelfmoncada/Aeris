import {
  TERMINAL_TASK_STATES,
  type AgentStatus,
  type TaskStep,
  type TaskSummary,
} from "../bridge/types";
import type { Action } from "./actions";

export const MAX_TASKS = 300;
export const MAX_STEPS_PER_TASK = 500;

export interface TasksState {
  byId: Readonly<Record<string, TaskSummary>>;
  /** Steps seen live in this session, by task and step index. */
  steps: Readonly<Record<string, Readonly<Record<number, TaskStep>>>>;
}

export const initialTasks: TasksState = { byId: {}, steps: {} };

export function isTerminal(task: Pick<TaskSummary, "state">): boolean {
  return TERMINAL_TASK_STATES.includes(task.state);
}

function evict(state: TasksState): TasksState {
  const ids = Object.keys(state.byId);
  if (ids.length <= MAX_TASKS) return state;
  const removable = ids
    .map((id) => state.byId[id])
    .filter((task): task is TaskSummary => task !== undefined && isTerminal(task))
    .sort((a, b) => a.updated_ms - b.updated_ms)
    .slice(0, ids.length - MAX_TASKS)
    .map((task) => task.task_id);
  if (removable.length === 0) return state;
  const drop = new Set(removable);
  const byId = Object.fromEntries(Object.entries(state.byId).filter(([id]) => !drop.has(id)));
  const steps = Object.fromEntries(Object.entries(state.steps).filter(([id]) => !drop.has(id)));
  return { byId, steps };
}

function upsertTask(state: TasksState, task: TaskSummary): TasksState {
  const existing = state.byId[task.task_id];
  // Updates can arrive out of order (live notifications vs. a list reload): keep the newest.
  if (existing && existing.updated_ms > task.updated_ms) return state;
  return { ...state, byId: { ...state.byId, [task.task_id]: task } };
}

function upsertStep(state: TasksState, step: TaskStep): TasksState {
  const forTask = state.steps[step.task_id] ?? {};
  const known = step.index in forTask;
  if (!known && Object.keys(forTask).length >= MAX_STEPS_PER_TASK) return state;
  return {
    ...state,
    steps: { ...state.steps, [step.task_id]: { ...forTask, [step.index]: step } },
  };
}

export function tasksReducer(state: TasksState, action: Action): TasksState {
  switch (action.type) {
    case "task/updated":
      return evict(upsertTask(state, action.task));
    case "tasks/loaded":
      return evict(action.items.reduce(upsertTask, state));
    case "task/step":
      return upsertStep(state, action.step);
    default:
      return state;
  }
}

/** Most recent first. */
export function sortedTasks(state: TasksState): TaskSummary[] {
  return Object.values(state.byId).sort((a, b) => b.created_ms - a.created_ms);
}

export function stepsOf(state: TasksState, taskId: string): TaskStep[] {
  const forTask = state.steps[taskId];
  return forTask ? Object.values(forTask).sort((a, b) => a.index - b.index) : [];
}

/**
 * The task the person can act on right now: the one the agent reports, if it is still open,
 * otherwise the most recently updated open task.
 */
export function activeTask(state: TasksState, agent: AgentStatus): TaskSummary | null {
  const reported = agent.task_id ? state.byId[agent.task_id] : undefined;
  if (reported && !isTerminal(reported)) return reported;
  const open = Object.values(state.byId).filter((task) => !isTerminal(task));
  if (open.length === 0) return null;
  return open.reduce((latest, task) => (task.updated_ms > latest.updated_ms ? task : latest));
}

/** A preview task whose plan waits for approval. */
export function awaitsPlanApproval(task: TaskSummary): boolean {
  return task.mode === "preview" && task.state === "waiting_user";
}
