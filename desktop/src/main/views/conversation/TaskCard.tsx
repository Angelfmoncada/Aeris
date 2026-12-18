import { useState } from "react";
import type { TaskStep, TaskSummary } from "../../../bridge/types";
import { Button } from "../../../components/Button";
import { TaskStateChip } from "../../../components/Chips";
import { TaskControls } from "../../../components/Controls";
import { StepItem } from "../../../components/StepItem";
import { useI18n } from "../../../i18n";
import { useStore } from "../../../state/AppStore";
import type { ThreadItem } from "../../../state/conversation";
import { awaitsPlanApproval } from "../../../state/tasks";

function PlanReview({ task, steps }: { task: TaskSummary; steps: readonly TaskStep[] }) {
  const { t } = useI18n();
  const { commands } = useStore();
  const [busy, setBusy] = useState(false);
  const plan = task.plan ?? [];
  const proposed = steps.filter((step) => step.status === "proposed");

  async function run(action: () => Promise<unknown>) {
    setBusy(true);
    try {
      await action();
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="ae-plan" aria-label={t("plan.title")}>
      <h3 className="ae-plan__title">{t("plan.title")}</h3>
      <p className="ae-plan__body">{t("plan.body")}</p>
      {plan.length === 0 && proposed.length === 0 ? <p className="ae-plan__empty">{t("plan.empty")}</p> : null}
      {plan.length > 0 ? (
        <ol className="ae-plan__steps">
          {plan.map((line, index) => (
            <li key={`${index}-${line}`}>{line}</li>
          ))}
        </ol>
      ) : (
        <ol className="ae-thread">
          {proposed.map((step) => (
            <StepItem key={step.index} step={step} />
          ))}
        </ol>
      )}
      <div className="ae-plan__actions">
        <Button
          variant="primary"
          busy={busy}
          onClick={() => void run(() => commands.approvePlan(task.task_id, "background"))}
        >
          {t("plan.runBackground")}
        </Button>
        <Button busy={busy} icon="cursor" onClick={() => void run(() => commands.approvePlan(task.task_id, "control"))}>
          {t("plan.runControl")}
        </Button>
        <Button variant="ghost" busy={busy} onClick={() => void run(() => commands.cancelTask(task.task_id))}>
          {t("plan.discard")}
        </Button>
      </div>
      <p className="ae-plan__note">{t("plan.controlNote")}</p>
    </section>
  );
}

function ThreadView({ items, steps }: { items: readonly ThreadItem[]; steps: Readonly<Record<number, TaskStep>> }) {
  if (items.length === 0) return null;
  return (
    <ol className="ae-thread">
      {items.map((item) => {
        if (item.kind === "say") {
          return (
            <li key={item.id} className="ae-say" data-final={item.final || undefined}>
              <p>{item.text}</p>
            </li>
          );
        }
        const step = steps[item.index];
        return step ? <StepItem key={`s-${item.index}`} step={step} /> : null;
      })}
    </ol>
  );
}

/** A task as it unfolds: state, live steps and what Aeris says, plan review and the outcome. */
export function TaskCard({ taskId, showText }: { taskId: string; showText: boolean }) {
  const { t } = useI18n();
  const { state } = useStore();
  const task = state.tasks.byId[taskId];
  const items = state.conversation.threads[taskId] ?? [];
  const stepMap = state.tasks.steps[taskId] ?? {};

  if (!task) {
    return (
      <article className="ae-taskcard" aria-busy="true">
        <p className="ae-taskcard__pending">{t("common.loading")}</p>
        <ThreadView items={items} steps={stepMap} />
      </article>
    );
  }

  const planPending = awaitsPlanApproval(task);
  const steps = Object.values(stepMap);
  const live = task.state === "running" || task.state === "queued";

  return (
    <article className="ae-taskcard" data-state={task.state} aria-label={task.text}>
      <header className="ae-taskcard__head">
        {showText ? <p className="ae-taskcard__text">{task.text}</p> : null}
        <div className="ae-taskcard__meta">
          <TaskStateChip state={task.state} />
          <span className="ae-taskcard__mode">{t(`mode.${task.mode}`)}</span>
          {live && task.phase ? <span className="ae-taskcard__phase">{t(`phase.${task.phase}`)}</span> : null}
        </div>
      </header>
      {planPending ? <PlanReview task={task} steps={steps} /> : <ThreadView items={items} steps={stepMap} />}
      {task.result ? (
        <p className={task.result.success ? "ae-result ae-result--ok" : "ae-result ae-result--fail"}>
          <strong>{t(task.result.success ? "task.achieved" : "task.notAchieved")}</strong>
          {task.result.summary ? <span>{task.result.summary}</span> : null}
        </p>
      ) : null}
      {planPending ? null : <TaskControls task={task} />}
    </article>
  );
}
