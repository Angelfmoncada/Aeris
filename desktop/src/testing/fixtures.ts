/**
 * Builders for unit tests only (never imported by the application). Each returns a valid
 * protocol value that a test can adjust with overrides.
 */
import {
  DEFAULT_HOTKEYS,
  type DesktopConfig,
  type HostStatus,
  type TaskStep,
  type TaskSummary,
  type UiConfirmParams,
} from "../bridge/types";

export function task(overrides: Partial<TaskSummary> & Pick<TaskSummary, "task_id">): TaskSummary {
  return {
    text: "abre el bloc de notas",
    mode: "background",
    state: "running",
    steps: 0,
    created_ms: 1_000,
    updated_ms: 1_000,
    ...overrides,
  };
}

export function step(overrides: Partial<TaskStep> & Pick<TaskStep, "task_id" | "index">): TaskStep {
  return { op: "click", status: "ok", ...overrides };
}

export function hostStatus(overrides: Partial<HostStatus> = {}): HostStatus {
  return {
    engine: { state: "connected" },
    consent: { screen: true, microphone: true },
    capture_active: false,
    mic_active: false,
    input_monitor_armed: true,
    ...overrides,
  };
}

export function desktopConfig(overrides: Partial<DesktopConfig> = {}): DesktopConfig {
  return {
    theme: "system",
    language: "es",
    onboarding_done: true,
    default_mode: "background",
    hotkeys: { ...DEFAULT_HOTKEYS },
    capture_target: { kind: "auto" },
    microphone: null,
    speaker: null,
    ...overrides,
  };
}

export function confirmParams(overrides: Partial<UiConfirmParams> = {}): UiConfirmParams {
  return {
    confirm_id: "c1",
    task_id: "t1",
    title: "Enviar el correo",
    summary: "Pulsar Enviar en la ventana de Correo",
    risk: "high",
    timeout_s: 30,
    ...overrides,
  };
}
