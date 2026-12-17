import type { TaskStep } from "../bridge/types";
import { hasKey, useI18n } from "../i18n";
import { RiskChip, StepStatusChip } from "./Chips";

/** One action of a task as it happens: what, why, how it was done and how long it took. */
export function StepItem({ step }: { step: TaskStep }) {
  const { t } = useI18n();
  const opKey = `op.${step.op}`;
  const op = hasKey(opKey) ? t(opKey) : step.op;
  const viaKey = step.via ? `via.${step.via}` : "";
  const via = step.via ? (hasKey(viaKey) ? t(viaKey) : step.via) : null;
  const showRisk = step.risk !== undefined && step.risk !== "safe" && step.risk !== "low";

  return (
    <li className="ae-step" data-status={step.status}>
      <span className="ae-step__marker" aria-hidden="true" />
      <div className="ae-step__main">
        <div className="ae-step__head">
          <span className="ae-step__op">{op}</span>
          <StepStatusChip status={step.status} />
          {showRisk && step.risk ? <RiskChip risk={step.risk} /> : null}
        </div>
        {step.summary ? <p className="ae-step__summary">{step.summary}</p> : null}
        {step.why ? <p className="ae-step__why">{t("step.why", { why: step.why })}</p> : null}
        {step.error ? <p className="ae-step__error">{step.error}</p> : null}
        {via || step.exec_ms !== undefined ? (
          <p className="ae-step__meta">
            {via ? <span>{via}</span> : null}
            {step.exec_ms !== undefined ? (
              <span className="tabular">{t("common.ms", { value: Math.round(step.exec_ms) })}</span>
            ) : null}
          </p>
        ) : null}
      </div>
    </li>
  );
}
