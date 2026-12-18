import type { Platform, RiskLevel, TaskStateName, TaskStepStatus } from "../bridge/types";
import { useI18n } from "../i18n";
import { keycapsOf } from "../lib/keycaps";

export type Tone = "neutral" | "accent" | "info" | "warning" | "danger" | "success";

export function Chip({ tone, children }: { tone: Tone; children: string }) {
  return <span className={`ae-chip ae-chip--${tone}`}>{children}</span>;
}

const RISK_TONE: Readonly<Record<RiskLevel, Tone>> = {
  safe: "neutral",
  low: "neutral",
  medium: "warning",
  high: "danger",
  critical: "danger",
};

export function RiskChip({ risk }: { risk: RiskLevel }) {
  const { t } = useI18n();
  return <Chip tone={RISK_TONE[risk]}>{t(`risk.${risk}`)}</Chip>;
}

const STEP_TONE: Readonly<Record<TaskStepStatus, Tone>> = {
  proposed: "neutral",
  blocked: "danger",
  awaiting_confirmation: "warning",
  running: "info",
  ok: "success",
  failed: "danger",
  refused: "danger",
  stale: "warning",
  skipped: "neutral",
};

export function StepStatusChip({ status }: { status: TaskStepStatus }) {
  const { t } = useI18n();
  return <Chip tone={STEP_TONE[status]}>{t(`step.status.${status}`)}</Chip>;
}

const TASK_TONE: Readonly<Record<TaskStateName, Tone>> = {
  queued: "neutral",
  running: "info",
  waiting_user: "warning",
  paused: "warning",
  completed: "success",
  failed: "danger",
  cancelled: "neutral",
};

export function TaskStateChip({ state }: { state: TaskStateName }) {
  const { t } = useI18n();
  return <Chip tone={TASK_TONE[state]}>{t(`task.state.${state}`)}</Chip>;
}

/** A key combination drawn as keycaps, read aloud as "Ctrl+Alt+Fin". */
export function Keycaps({ combo, platform }: { combo: string; platform: Platform }) {
  const { t } = useI18n();
  const caps = keycapsOf(combo, platform, t);
  if (caps.length === 0) return null;
  return (
    <span className="ae-keycaps" aria-label={caps.join("+")} role="img">
      {caps.map((cap, index) => (
        <kbd key={`${cap}-${index}`} className="ae-kbd">
          {cap}
        </kbd>
      ))}
    </span>
  );
}
