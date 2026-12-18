import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { useEffect, useState, type FormEvent } from "react";
import { EngineBanner } from "../components/Banners";
import { IconButton } from "../components/Button";
import { ConsentCard } from "../components/ConsentCard";
import { MicButton, TaskControls } from "../components/Controls";
import { EmergencyStop } from "../components/EmergencyStop";
import { GateDialogs } from "../components/GateDialogs";
import { Icon } from "../components/Icon";
import { NoticeStack } from "../components/NoticeStack";
import { Orb } from "../components/Orb";
import { ActivityIndicators } from "../components/StatusIndicators";
import { StepItem } from "../components/StepItem";
import { useI18n } from "../i18n";
import { useStore } from "../state/AppStore";
import { activeTask, stepsOf } from "../state/tasks";

export const COMPACT_SIZE = { width: 380, height: 132 } as const;
export const EXPANDED_SIZE = { width: 380, height: 460 } as const;
const RECENT_STEPS = 6;

/** Resizes the floating window between its pill and its expanded panel. */
function useWindowSize(expanded: boolean, onError: (error: unknown) => void) {
  useEffect(() => {
    const size = expanded ? EXPANDED_SIZE : COMPACT_SIZE;
    getCurrentWindow()
      .setSize(new LogicalSize(size.width, size.height))
      .catch(onError);
  }, [expanded, onError]);
}

/** There is no "config changed" event: the assistant reloads the shared preferences when focused. */
function useRefreshOnFocus(refresh: () => Promise<void>) {
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    getCurrentWindow()
      .onFocusChanged(({ payload: focused }) => {
        if (focused) void refresh();
      })
      .then(
        (fn) => {
          if (disposed) fn();
          else unlisten = fn;
        },
        () => undefined,
      );
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [refresh]);
}

function QuickInput() {
  const { t } = useI18n();
  const { state, commands, connected } = useStore();
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (sending || text.trim() === "") return;
    setSending(true);
    try {
      const mode = state.desktop.config?.default_mode ?? "background";
      if ((await commands.startTask(text, mode)) === "started") setText("");
    } finally {
      setSending(false);
    }
  }

  return (
    <form className="ae-quick" onSubmit={(event) => void submit(event)}>
      <label className="visually-hidden" htmlFor="assistant-input">
        {t("assistant.inputLabel")}
      </label>
      <input
        id="assistant-input"
        className="ae-quick__input"
        value={text}
        maxLength={4000}
        autoComplete="off"
        placeholder={connected ? t("assistant.placeholder") : t("composer.needsEngine")}
        onChange={(event) => setText(event.target.value)}
      />
      <MicButton />
      <button
        type="submit"
        className="ae-send ae-send--small"
        aria-label={t("composer.send")}
        title={t("composer.send")}
        disabled={!connected || sending || text.trim() === ""}
      >
        <Icon name="send" size={16} />
      </button>
    </form>
  );
}

export function AssistantApp() {
  const { t } = useI18n();
  const { state, ui, commands } = useStore();
  const [showActivity, setShowActivity] = useState(false);
  const task = activeTask(state.tasks, state.agent);
  const gatesPending = state.dialogs.confirms.length > 0 || state.dialogs.controls.length > 0;
  const expanded = gatesPending || showActivity || ui.consentPrompt !== null;
  useWindowSize(expanded, commands.reportError);
  useRefreshOnFocus(commands.refreshDesktopConfig);

  const agent = state.agent;
  const partial = state.conversation.partial?.text;
  const line = partial ? partial : (state.conversation.lastSay?.text ?? t("assistant.idleHint"));
  const steps = task ? stepsOf(state.tasks, task.task_id).slice(-RECENT_STEPS) : [];
  // In the pill the newest notice takes the place of the status line; expanded, the panel lists them.
  const noticeInPill = !expanded && state.notices.items.length > 0;

  return (
    <div className="ae-assistant" data-expanded={expanded || undefined} aria-label={t("assistant.label")} role="region">
      <div className="ae-pill">
        <div className="ae-pill__top" data-tauri-drag-region>
          <Orb state={agent.state} size="sm" />
          <p className="ae-pill__state" aria-live="polite" data-tauri-drag-region>
            {t(`agent.${agent.state}`)}
          </p>
          <ActivityIndicators host={state.host} compact />
          <div className="ae-pill__tools">
            <IconButton
              icon={showActivity ? "chevronDown" : "chevronRight"}
              size="sm"
              label={showActivity ? t("assistant.hideActivity") : t("assistant.showActivity")}
              pressed={showActivity}
              onClick={() => setShowActivity((value) => !value)}
            />
            <IconButton icon="open" size="sm" label={t("assistant.openMain")} onClick={() => void commands.showWindow("main")} />
            <IconButton icon="minimize" size="sm" label={t("assistant.hide")} onClick={() => void commands.hideWindow("assistant")} />
          </div>
        </div>
        {noticeInPill ? (
          <NoticeStack compact limit={1} />
        ) : (
          <p className={partial ? "ae-pill__line ae-pill__line--live" : "ae-pill__line"} title={line}>
            {line}
          </p>
        )}
        <div className="ae-pill__bottom">
          <QuickInput />
          {task ? <TaskControls task={task} compact /> : null}
          <EmergencyStop compact />
        </div>
      </div>
      {expanded ? (
        <div className="ae-assistant__panel">
          <NoticeStack compact limit={3} />
          <EngineBanner compact />
          {ui.consentPrompt ? <ConsentCard kind={ui.consentPrompt} grantIn="main" /> : null}
          {showActivity ? (
            steps.length > 0 ? (
              <ol className="ae-thread ae-thread--compact">
                {steps.map((step) => (
                  <StepItem key={step.index} step={step} />
                ))}
              </ol>
            ) : (
              <p className="ae-muted">{t("assistant.noActivity")}</p>
            )
          ) : null}
        </div>
      ) : null}
      <GateDialogs compact />
    </div>
  );
}
