/**
 * Payload types shared with the engine (protocol/aeris-protocol.v1.schema.json, $defs) and the
 * shell-specific types of docs/ui-bridge.md. Field names mirror the wire format exactly.
 */

// ---------------------------------------------------------------- protocol primitives

export type Mode = "guide" | "preview" | "background" | "control";
export const MODES: readonly Mode[] = ["guide", "preview", "background", "control"];

export type Platform = "windows" | "macos" | "linux";
export const PLATFORMS: readonly Platform[] = ["windows", "macos", "linux"];

export type RiskLevel = "safe" | "low" | "medium" | "high" | "critical";
export const RISK_LEVELS: readonly RiskLevel[] = ["safe", "low", "medium", "high", "critical"];

export type Phase =
  | "observe"
  | "understand"
  | "plan"
  | "validate"
  | "execute"
  | "verify"
  | "replan"
  | "complete";
export const PHASES: readonly Phase[] = [
  "observe",
  "understand",
  "plan",
  "validate",
  "execute",
  "verify",
  "replan",
  "complete",
];

export type TaskStateName =
  | "queued"
  | "running"
  | "waiting_user"
  | "paused"
  | "completed"
  | "failed"
  | "cancelled";
export const TASK_STATES: readonly TaskStateName[] = [
  "queued",
  "running",
  "waiting_user",
  "paused",
  "completed",
  "failed",
  "cancelled",
];
export const TERMINAL_TASK_STATES: readonly TaskStateName[] = ["completed", "failed", "cancelled"];

/** Physical pixels in virtual-desktop coordinates unless stated otherwise. */
export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Point {
  x: number;
  y: number;
}

// ---------------------------------------------------------------- tasks

export interface TaskResult {
  success: boolean;
  summary: string;
}

export interface TaskSummary {
  task_id: string;
  text: string;
  mode: Mode;
  state: TaskStateName;
  phase?: Phase;
  steps: number;
  created_ms: number;
  updated_ms: number;
  plan?: string[];
  result?: TaskResult;
}

export interface TaskList {
  items: TaskSummary[];
}

export type TaskStepStatus =
  | "proposed"
  | "blocked"
  | "awaiting_confirmation"
  | "running"
  | "ok"
  | "failed"
  | "refused"
  | "stale"
  | "skipped";
export const TASK_STEP_STATUSES: readonly TaskStepStatus[] = [
  "proposed",
  "blocked",
  "awaiting_confirmation",
  "running",
  "ok",
  "failed",
  "refused",
  "stale",
  "skipped",
];

export interface TaskStep {
  task_id: string;
  index: number;
  op: string;
  summary?: string;
  status: TaskStepStatus;
  risk?: RiskLevel;
  why?: string;
  error?: string;
  via?: string;
  exec_ms?: number;
}

export type TaskSource = "text" | "voice" | "mcp" | "ui";

export interface TaskStartParams {
  text: string;
  mode: Mode;
  source?: TaskSource;
  language?: string;
  target_window?: string;
}

export interface TaskRef {
  task_id: string;
}

export interface TaskCancelParams {
  task_id?: string;
  reason: string;
}

export interface ListParams {
  limit?: number;
  before_ms?: number;
}

export interface PlanApproveParams {
  task_id: string;
  mode: "background" | "control";
}

// ---------------------------------------------------------------- live notifications

export type AgentState =
  | "idle"
  | "listening"
  | "thinking"
  | "acting"
  | "waiting_user"
  | "paused"
  | "speaking"
  | "error";
export const AGENT_STATES: readonly AgentState[] = [
  "idle",
  "listening",
  "thinking",
  "acting",
  "waiting_user",
  "paused",
  "speaking",
  "error",
];

export interface AgentStatus {
  state: AgentState;
  task_id?: string;
  phase?: Phase;
  detail?: string;
}

export interface Say {
  text: string;
  final: boolean;
  task_id?: string;
  utterance_id?: string;
}

export interface Transcript {
  text: string;
  final: boolean;
  stream_id: string;
  language?: string;
}

export interface AudioStop {
  stream_id?: string;
}

export interface EngineError {
  code: string;
  message: string;
  task_id?: string;
}

// ---------------------------------------------------------------- human gates and overlay

export interface UiConfirmParams {
  confirm_id: string;
  task_id: string;
  title: string;
  summary: string;
  risk: RiskLevel;
  category?: string;
  target_rect?: Rect;
  timeout_s: number;
}

export interface UiConfirmResult {
  approved: boolean;
  by: "user" | "timeout" | "no_ui" | "stopped";
}

export interface UiRequestControlParams {
  task_id: string;
  reason: string;
  apps?: string[];
}

export interface UiRequestControlResult {
  granted: boolean;
}

export type UiPointStyle = "pointer" | "highlight" | "pulse" | "intent";
export const UI_POINT_STYLES: readonly UiPointStyle[] = ["pointer", "highlight", "pulse", "intent"];

export interface UiPoint {
  task_id?: string;
  rect?: Rect;
  point?: Point;
  label?: string;
  style: UiPointStyle;
  ttl_ms: number;
}

// ---------------------------------------------------------------- screen, voice, session

export interface DescribeParams {
  question?: string;
}

export interface DescribeResult {
  text: string;
  frame_id?: string;
}

export type VoiceMode = "push_to_talk" | "continuous";

export interface VoiceStartParams {
  mode: VoiceMode;
  language?: string;
  sample_rate?: 16000 | 24000 | 48000;
}

export interface VoiceStream {
  stream_id: string;
}

export interface VoiceStopParams {
  stream_id: string;
  cancel?: boolean;
}

export interface OkResult {
  ok: boolean;
  detail?: string;
}

export interface CountResult {
  count: number;
}

/** The protocol's `Empty` params object. */
export type Empty = Record<string, never>;

export interface AppIdentity {
  pid: number;
  process_start?: string;
  process_name: string;
  exe_path?: string;
}

export interface WindowInfo {
  window_id: string;
  app: AppIdentity;
  title?: string;
  bounds: Rect;
  display_id?: string;
  focused?: boolean;
  minimized?: boolean;
  elevated?: boolean;
}

export interface SessionStatus {
  host_connected: boolean;
  default_mode: Mode;
  active_task?: TaskSummary;
  foreground?: WindowInfo | null;
  control_authorized?: boolean;
}

// ---------------------------------------------------------------- secrets, models, telemetry

export type SecretName =
  | "openai"
  | "anthropic"
  | "gemini"
  | "openrouter"
  | "deepgram"
  | "cartesia"
  | "elevenlabs"
  | "openai_compatible";
export const SECRET_NAMES: readonly SecretName[] = [
  "openai",
  "anthropic",
  "gemini",
  "openrouter",
  "deepgram",
  "cartesia",
  "elevenlabs",
  "openai_compatible",
];

export interface SecretSetParams {
  name: SecretName;
  value: string;
}

export interface SecretRef {
  name: SecretName;
}

export type SecretSource = "keystore" | "environment" | "none";

export interface SecretStatus {
  name: SecretName;
  configured: boolean;
  source?: SecretSource;
}

export interface SecretStatusList {
  items: SecretStatus[];
}

export interface ModelsListParams {
  provider: string;
}

export interface ModelInfo {
  id: string;
  vision?: boolean;
}

export interface ModelsList {
  models: ModelInfo[];
}

export interface TelemetryMetric {
  name: string;
  count: number;
  p50_ms: number;
  p95_ms: number;
}

export interface TelemetrySummary {
  metrics: TelemetryMetric[];
  process?: { cpu_percent?: number; rss_mb?: number };
}

// ---------------------------------------------------------------- engine settings (SettingsDoc)
// Mirrors engine/src/aeris_engine/config/settings.py (pydantic models, extra fields forbidden).

export interface AgentSettings {
  default_mode: Mode;
  max_steps: number;
  max_seconds: number;
  max_actions_per_turn: number;
  max_no_progress: number;
  max_retries_per_step: number;
  language: string;
  screenshots_to_model: boolean;
  max_image_edge: number;
  image_quality: number;
  elements_max: number;
  verify_with_model: boolean;
  instant_commands: boolean;
  settle_timeout_ms: number;
}

export interface ModelSettings {
  planner: string;
  decision: string;
  vision: string;
  temperature: number;
  max_tokens: number;
  request_timeout_s: number;
}

export interface ProviderSettings {
  openai_base: string;
  anthropic_base: string;
  gemini_base: string;
  openrouter_base: string;
  ollama_base: string;
  lmstudio_base: string;
  compatible_base: string;
  ollama_keep_alive: string;
}

export type SttProvider = "deepgram" | "openai" | "whisper_local" | "whisper_server" | "off";
export type TtsProvider = "native" | "openai" | "elevenlabs" | "cartesia" | "off";

export interface VoiceSettings {
  stt: SttProvider;
  stt_model: string;
  stt_language: string;
  whisper_server_url: string;
  local_whisper_model: string;
  tts: TtsProvider;
  tts_voice: string;
  tts_model: string;
  speak_replies: boolean;
  continuous_consent: boolean;
  wake_word: string;
  vad_hangover_ms: number;
  barge_in: boolean;
}

export interface PrivacySettings {
  excluded_apps: string[];
  store_history: boolean;
  history_days: number;
  mcp_allow_capture: boolean;
  mcp_allow_actions: boolean;
}

export interface SafetySettings {
  confirm_medium_risk: boolean;
  rate_limit_per_sec: number;
  allow_open_url: boolean;
  goal_alignment_check: boolean;
}

export interface ServerSettings {
  port: number;
}

export interface SettingsDoc {
  agent: AgentSettings;
  models: ModelSettings;
  providers: ProviderSettings;
  voice: VoiceSettings;
  privacy: PrivacySettings;
  safety: SafetySettings;
  server: ServerSettings;
}

export type SettingsSection = keyof SettingsDoc;

/** Deep-merged by the engine: only the fields present change. */
export type SettingsPatch = { [S in SettingsSection]?: Partial<SettingsDoc[S]> };

export interface SettingsUpdateParams {
  patch: SettingsPatch;
}

// ---------------------------------------------------------------- shell types (docs/ui-bridge.md §5)

export type EngineState = "starting" | "connected" | "reconnecting" | "stopped" | "failed";
export const ENGINE_STATES: readonly EngineState[] = [
  "starting",
  "connected",
  "reconnecting",
  "stopped",
  "failed",
];

export type InterruptKind =
  | "takeover"
  | "escape"
  | "stop_hotkey"
  | "stop_button"
  | "pause_hotkey"
  | "resume";
export const INTERRUPT_KINDS: readonly InterruptKind[] = [
  "takeover",
  "escape",
  "stop_hotkey",
  "stop_button",
  "pause_hotkey",
  "resume",
];

/** Last physical or explicit interruption seen by the host. Unknown kinds are kept as text. */
export interface LastInterrupt {
  kind: string;
  at_ms?: number;
  task_id?: string;
  /** Keys and buttons the host released when it took the input back. */
  released?: string[];
}

export interface HostStatus {
  engine: { state: EngineState; message?: string; version?: string };
  consent: { screen: boolean; microphone: boolean };
  capture_active: boolean;
  mic_active: boolean;
  control_task_id?: string;
  input_monitor_armed: boolean;
  paused_task_id?: string;
  last_interrupt?: LastInterrupt;
}

export type HotkeyAction = "emergency_stop" | "pause" | "push_to_talk" | "toggle_assistant";
export const HOTKEY_ACTIONS: readonly HotkeyAction[] = [
  "toggle_assistant",
  "push_to_talk",
  "pause",
  "emergency_stop",
];
export type HotkeyMap = Record<HotkeyAction, string>;

export const DEFAULT_HOTKEYS: Readonly<HotkeyMap> = {
  toggle_assistant: "ctrl+alt+space",
  push_to_talk: "ctrl+alt+v",
  pause: "ctrl+alt+p",
  emergency_stop: "ctrl+alt+end",
};

export interface HotkeyFailure {
  action: HotkeyAction;
  combo: string;
  message: string;
}

export type ThemePreference = "system" | "light" | "dark";
export type LanguagePreference = "auto" | "es" | "en";

export type CaptureTarget =
  | { kind: "auto" }
  | { kind: "display"; id: string }
  | { kind: "window"; id: string };

export interface DesktopConfig {
  theme: ThemePreference;
  language: LanguagePreference;
  onboarding_done: boolean;
  default_mode: Mode;
  hotkeys: HotkeyMap;
  assistant_position?: { x: number; y: number };
  capture_target: CaptureTarget;
  /** The chosen microphone (see `SavedDevice`). */
  microphone: SavedDevice;
  /** The chosen speaker (see `SavedDevice`). */
  speaker: SavedDevice;
}

/**
 * Stands for a saved microphone or speaker that the shell sent in a form this window cannot
 * read. It is never sent back: the picker says so until the person chooses again.
 */
export const UNREADABLE_DEVICE = Object.freeze({ unreadable: true } as const);

/** Opaque host id of the chosen device; null = the system default. */
export type SavedDevice = string | null | typeof UNREADABLE_DEVICE;

/** What the UI may send: a device is an id or null, never the unreadable marker. */
export type DesktopConfigPatch = Partial<Omit<DesktopConfig, "microphone" | "speaker">> & {
  microphone?: string | null;
  speaker?: string | null;
};

export interface SetDesktopConfigResult {
  config: DesktopConfig;
  hotkey_failures: HotkeyFailure[];
}

export interface AppInfo {
  version: string;
  platform: Platform;
  arch: string;
}

/** A microphone or speaker the host can use (docs/ui-bridge.md §3.2). The id is opaque. */
export interface AudioDevice {
  id: string;
  name: string;
  default: boolean;
}

/** Why a device list is missing. */
export type AudioListReason = "unsupported" | "host_stopped" | "timeout";
export const AUDIO_LIST_REASONS: readonly AudioListReason[] = ["unsupported", "host_stopped", "timeout"];

/** A null list comes with its reason; the reason is null when the list is there. */
export interface AudioDevices {
  microphones: AudioDevice[] | null;
  speakers: AudioDevice[] | null;
  microphones_reason: AudioListReason | null;
  speakers_reason: AudioListReason | null;
}

export type AudioDeviceKind = "microphone" | "speaker";

/** macOS privacy permissions (docs/ui-bridge.md §3.1). */
export type OsPermissionKind = "screen_recording" | "accessibility" | "input_monitoring";
export const OS_PERMISSION_KINDS: readonly OsPermissionKind[] = [
  "screen_recording",
  "accessibility",
  "input_monitoring",
];

export type OsPermissions = Record<OsPermissionKind, boolean>;

export type WindowLabel = "main" | "assistant";

export type BridgeErrorCode =
  | "engine_unavailable"
  | "forbidden_method"
  | "rpc_error"
  | "timeout"
  | "not_found"
  | "invalid_params"
  | "internal";

export interface BridgeError {
  code: BridgeErrorCode;
  message: string;
  rpc_code?: number;
}

// ---------------------------------------------------------------- event payloads (§4)

export const EVENTS = {
  notify: "aeris://notify",
  overlay: "aeris://overlay",
  confirm: "aeris://confirm",
  control: "aeris://control",
  resolved: "aeris://resolved",
  hostStatus: "aeris://host-status",
  warning: "aeris://warning",
} as const;

export type NotifyMethod =
  | "agent.status"
  | "task.updated"
  | "task.step"
  | "say"
  | "transcript"
  | "engine.error"
  | "audio.stop"
  | "host.hotkey";

export interface HostHotkey {
  action: "push_to_talk" | "toggle_assistant";
  pressed: boolean;
}

/** A validated `aeris://notify` payload. */
export type Notification =
  | { method: "agent.status"; params: AgentStatus }
  | { method: "task.updated"; params: TaskSummary }
  | { method: "task.step"; params: TaskStep }
  | { method: "say"; params: Say }
  | { method: "transcript"; params: Transcript }
  | { method: "engine.error"; params: EngineError }
  | { method: "audio.stop"; params: AudioStop }
  | { method: "host.hotkey"; params: HostHotkey };

export type OverlayCommand = { method: "ui.point"; params: UiPoint } | { method: "ui.clear" };

export interface ConfirmRequest {
  params: UiConfirmParams;
}

export interface ControlRequest {
  request_id: string;
  params: UiRequestControlParams;
}

/** Time left before the host gives up on a question, when the shell knows it. */
interface QuestionTiming {
  remaining_ms?: number;
}

/**
 * A human gate the shell still holds (`pending_questions`, oldest first): the payload of the live
 * `aeris://confirm` / `aeris://control` event, tagged with its `kind`.
 */
export type PendingQuestion =
  | ({ kind: "confirm" } & ConfirmRequest & QuestionTiming)
  | ({ kind: "control" } & ControlRequest & QuestionTiming);

export interface Resolution {
  kind: "confirm" | "control";
  id: string;
  outcome: "approved" | "denied" | "dismissed";
}

export interface Warning {
  code: string;
  message: string;
}
