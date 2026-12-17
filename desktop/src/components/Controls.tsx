import { useId } from "react";
import { MODES, type Mode, type TaskSummary } from "../bridge/types";
import { useI18n } from "../i18n";
import { useStore } from "../state/AppStore";
import { isTerminal } from "../state/tasks";
import { Button, IconButton } from "./Button";
import { Icon } from "./Icon";

/** Push-to-talk toggle: press to start talking, press again to finish. */
export function MicButton({ size = "md" }: { size?: "md" | "lg" }) {
  const { t } = useI18n();
  const { state, ui, commands, connected } = useStore();
  const active = ui.micStreamId !== null || state.agent.state === "listening";
  const label = active ? t("mic.stop") : t("mic.start");
  const title = !connected ? t("mic.needsEngine") : active ? t("mic.listening") : label;
  return (
    <button
      type="button"
      className={`ae-mic ae-mic--${size}`}
      data-active={active || undefined}
      aria-pressed={active}
      aria-label={label}
      title={title}
      disabled={!connected || ui.micBusy}
      onClick={() => void commands.toggleMic()}
    >
      <Icon name={active ? "stop" : "mic"} size={size === "lg" ? 20 : 18} />
    </button>
  );
}

interface ModePickerProps {
  value: Mode;
  onChange: (mode: Mode) => void;
  /** Hides the description line (the assistant has no room for it). */
  compact?: boolean;
}

/** The four ways of working, with what each one means for the person's mouse and keyboard. */
export function ModePicker({ value, onChange, compact = false }: ModePickerProps) {
  const { t } = useI18n();
  const name = useId();
  return (
    <fieldset className={compact ? "ae-modes ae-modes--compact" : "ae-modes"} aria-describedby={`${name}-desc`}>
      <legend className="visually-hidden">{t("mode.label")}</legend>
      <div className="ae-modes__options">
        {MODES.map((mode) => (
          <label key={mode} className="ae-modes__option" data-checked={mode === value || undefined} title={t(`mode.${mode}.desc`)}>
            <input
              type="radio"
              className="ae-modes__radio"
              name={name}
              value={mode}
              checked={mode === value}
              onChange={() => onChange(mode)}
            />
            <span>{t(`mode.${mode}`)}</span>
          </label>
        ))}
      </div>
      <p className={compact ? "visually-hidden" : "ae-modes__desc"} id={`${name}-desc`}>
        {t(`mode.${value}.desc`)}
      </p>
    </fieldset>
  );
}

/** Pause, resume and stop for one open task. */
export function TaskControls({ task, compact = false }: { task: TaskSummary; compact?: boolean }) {
  const { t } = useI18n();
  const { commands } = useStore();
  if (isTerminal(task)) return null;
  const paused = task.state === "paused";
  if (compact) {
    return (
      <div className="ae-taskctl ae-taskctl--compact">
        {paused ? (
          <IconButton icon="play" label={t("task.resume")} onClick={() => void commands.resumeTask(task.task_id)} />
        ) : (
          <IconButton icon="pause" label={t("task.pause")} onClick={() => void commands.pauseTask(task.task_id)} />
        )}
        <IconButton icon="stop" label={t("task.stop")} onClick={() => void commands.cancelTask(task.task_id)} />
      </div>
    );
  }
  return (
    <div className="ae-taskctl">
      {paused ? (
        <Button size="sm" variant="primary" icon="play" onClick={() => void commands.resumeTask(task.task_id)}>
          {t("task.resume")}
        </Button>
      ) : (
        <Button size="sm" icon="pause" onClick={() => void commands.pauseTask(task.task_id)}>
          {t("task.pause")}
        </Button>
      )}
      <Button size="sm" variant="quiet-danger" icon="stop" onClick={() => void commands.cancelTask(task.task_id)}>
        {t("task.stop")}
      </Button>
    </div>
  );
}
