import type {
  CountResult,
  DescribeParams,
  DescribeResult,
  Empty,
  ListParams,
  ModelsList,
  ModelsListParams,
  OkResult,
  PlanApproveParams,
  SecretRef,
  SecretSetParams,
  SecretStatus,
  SecretStatusList,
  SessionStatus,
  SettingsDoc,
  SettingsUpdateParams,
  TaskCancelParams,
  TaskList,
  TaskRef,
  TaskStartParams,
  TaskSummary,
  TelemetrySummary,
  VoiceStartParams,
  VoiceStopParams,
  VoiceStream,
} from "./types";

/** Params and result of every engine method the shell forwards (`engine_call` allowlist). */
export interface EngineMethodMap {
  "task.start": { params: TaskStartParams; result: TaskRef };
  "task.cancel": { params: TaskCancelParams; result: OkResult };
  "task.pause": { params: TaskRef; result: OkResult };
  "task.resume": { params: TaskRef; result: OkResult };
  "task.get": { params: TaskRef; result: TaskSummary };
  "task.list": { params: ListParams; result: TaskList };
  "plan.approve": { params: PlanApproveParams; result: TaskRef };
  "screen.describe": { params: DescribeParams; result: DescribeResult };
  "voice.start": { params: VoiceStartParams; result: VoiceStream };
  "voice.stop": { params: VoiceStopParams; result: OkResult };
  "settings.get": { params: Empty; result: SettingsDoc };
  "settings.update": { params: SettingsUpdateParams; result: SettingsDoc };
  "secrets.set": { params: SecretSetParams; result: SecretStatus };
  "secrets.delete": { params: SecretRef; result: SecretStatus };
  "secrets.status": { params: Empty; result: SecretStatusList };
  "models.list": { params: ModelsListParams; result: ModelsList };
  "history.list": { params: ListParams; result: TaskList };
  "history.clear": { params: Empty; result: CountResult };
  "telemetry.summary": { params: Empty; result: TelemetrySummary };
  "session.status": { params: Empty; result: SessionStatus };
}

export type EngineMethod = keyof EngineMethodMap;
export type EngineParams<M extends EngineMethod> = EngineMethodMap[M]["params"];
export type EngineResult<M extends EngineMethod> = EngineMethodMap[M]["result"];

// A record keyed by the map makes the compiler reject a missing or an extra method.
const ALLOWED: Readonly<Record<EngineMethod, true>> = {
  "task.start": true,
  "task.cancel": true,
  "task.pause": true,
  "task.resume": true,
  "task.get": true,
  "task.list": true,
  "plan.approve": true,
  "screen.describe": true,
  "voice.start": true,
  "voice.stop": true,
  "settings.get": true,
  "settings.update": true,
  "secrets.set": true,
  "secrets.delete": true,
  "secrets.status": true,
  "models.list": true,
  "history.list": true,
  "history.clear": true,
  "telemetry.summary": true,
  "session.status": true,
};

/** The exact list of docs/ui-bridge.md §3; anything else is `forbidden_method`. */
export const ENGINE_METHODS: readonly EngineMethod[] = Object.freeze(
  Object.keys(ALLOWED) as EngineMethod[],
);

export function isAllowedMethod(method: string): method is EngineMethod {
  return Object.prototype.hasOwnProperty.call(ALLOWED, method);
}
