import { useEffect, useState } from "react";
import { parseTaskSummary } from "../../bridge/guards";
import type { TaskSummary } from "../../bridge/types";
import { Button } from "../../components/Button";
import { TaskStateChip } from "../../components/Chips";
import { TaskControls } from "../../components/Controls";
import { StepItem } from "../../components/StepItem";
import { useI18n } from "../../i18n";
import { formatDateTime, formatTime } from "../../lib/format";
import { useStore } from "../../state/AppStore";
import { sortedTasks, stepsOf } from "../../state/tasks";

function TaskDetail({ task }: { task: TaskSummary }) {
  const { t, language } = useI18n();
  const { state } = useStore();
  const steps = stepsOf(state.tasks, task.task_id);
  const plan = task.plan ?? [];

  return (
    <article className="ae-detail" aria-labelledby="task-detail-title">
      <header className="ae-detail__head">
        <h2 className="ae-detail__title" id="task-detail-title">
          {task.text}
        </h2>
        <TaskControls task={task} />
      </header>
      <dl className="ae-facts">
        <div>
          <dt>{t("tasks.state")}</dt>
          <dd>
            <TaskStateChip state={task.state} />
          </dd>
        </div>
        <div>
          <dt>{t("mode.label")}</dt>
          <dd>{t(`mode.${task.mode}`)}</dd>
        </div>
        {task.phase ? (
          <div>
            <dt>{t("tasks.phase")}</dt>
            <dd>{t(`phase.${task.phase}`)}</dd>
          </div>
        ) : null}
        <div>
          <dt>{t("tasks.created")}</dt>
          <dd className="tabular">{formatDateTime(task.created_ms, language)}</dd>
        </div>
        <div>
          <dt>{t("tasks.updated")}</dt>
          <dd className="tabular">{formatDateTime(task.updated_ms, language)}</dd>
        </div>
      </dl>
      {task.result ? (
        <section className="ae-detail__section">
          <h3>{t("tasks.result")}</h3>
          <p className={task.result.success ? "ae-result ae-result--ok" : "ae-result ae-result--fail"}>
            <strong>{t(task.result.success ? "task.achieved" : "task.notAchieved")}</strong>
            {task.result.summary ? <span>{task.result.summary}</span> : null}
          </p>
        </section>
      ) : null}
      {plan.length > 0 ? (
        <section className="ae-detail__section">
          <h3>{t("tasks.plan")}</h3>
          <ol className="ae-plan__steps">
            {plan.map((line, index) => (
              <li key={`${index}-${line}`}>{line}</li>
            ))}
          </ol>
        </section>
      ) : null}
      <section className="ae-detail__section">
        <h3>
          {t("tasks.steps")}{" "}
          <span className="ae-detail__count">
            {task.steps === 1 ? t("task.stepsOne") : t("task.stepsMany", { count: task.steps })}
          </span>
        </h3>
        {steps.length > 0 ? (
          <ol className="ae-thread">
            {steps.map((step) => (
              <StepItem key={step.index} step={step} />
            ))}
          </ol>
        ) : task.steps > 0 ? (
          <p className="ae-muted">{t("tasks.stepsUnavailable", { count: task.steps })}</p>
        ) : null}
      </section>
    </article>
  );
}

export function TasksView() {
  const { t, language } = useI18n();
  const { bridge, state, commands, connected } = useStore();
  const tasks = sortedTasks(state.tasks);
  const [selected, setSelected] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const current = (selected ? state.tasks.byId[selected] : undefined) ?? tasks[0];
  const currentId = current?.task_id;

  // Fresh summary of the selected task (steps count, result) straight from the engine.
  useEffect(() => {
    if (!connected || !currentId) return undefined;
    let cancelled = false;
    bridge
      .engineCall("task.get", { task_id: currentId })
      .then(
        (value) => {
          const task = parseTaskSummary(value);
          if (!cancelled && task) commands.mergeTasks([task]);
        },
        (error: unknown) => {
          if (!cancelled) commands.reportError(error);
        },
      );
    return () => {
      cancelled = true;
    };
  }, [bridge, connected, currentId, commands]);

  async function refresh() {
    setLoading(true);
    try {
      await commands.loadTasks();
    } finally {
      setLoading(false);
    }
  }

  return (
    <section className="ae-view ae-tasks" aria-labelledby="tasks-title">
      <header className="ae-view__head">
        <h1 className="ae-view__title" id="tasks-title">
          {t("tasks.title")}
        </h1>
        <div className="ae-view__tools">
          <Button size="sm" variant="ghost" icon="refresh" busy={loading} disabled={!connected} onClick={() => void refresh()}>
            {t("common.refresh")}
          </Button>
        </div>
      </header>
      {tasks.length === 0 ? (
        <p className="ae-placeholder">{connected ? t("tasks.empty") : t("settings.needsEngine")}</p>
      ) : (
        <div className="ae-split">
          <ul className="ae-tasklist" aria-label={t("tasks.listLabel")}>
            {tasks.map((task) => (
              <li key={task.task_id}>
                <button
                  type="button"
                  className="ae-tasklist__item"
                  aria-current={task.task_id === currentId ? "true" : undefined}
                  onClick={() => setSelected(task.task_id)}
                >
                  <span className="ae-tasklist__text">{task.text}</span>
                  <span className="ae-tasklist__meta">
                    <TaskStateChip state={task.state} />
                    <span className="tabular">{formatTime(task.created_ms, language)}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
          {current ? <TaskDetail task={current} /> : <p className="ae-placeholder">{t("tasks.select")}</p>}
        </div>
      )}
    </section>
  );
}
