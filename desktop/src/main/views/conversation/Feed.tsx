import { useEffect, useRef } from "react";
import { Icon } from "../../../components/Icon";
import { useI18n } from "../../../i18n";
import { formatTime } from "../../../lib/format";
import { useStore } from "../../../state/AppStore";
import type { Entry } from "../../../state/conversation";
import { TaskCard } from "./TaskCard";

function Time({ at }: { at: number }) {
  const { language } = useI18n();
  return (
    <time className="ae-entry__time tabular" dateTime={new Date(at).toISOString()}>
      {formatTime(at, language)}
    </time>
  );
}

function EntryView({ entry }: { entry: Entry }) {
  const { t } = useI18n();
  switch (entry.kind) {
    case "request":
      return (
        <li className="ae-entry ae-entry--request" data-status={entry.status}>
          <div className="ae-request">
            <p className="ae-request__text">{entry.text}</p>
            <p className="ae-request__meta">
              <span>{t(`mode.${entry.mode}`)}</span>
              <Time at={entry.at} />
            </p>
            {entry.status === "sending" ? <p className="ae-request__status">{t("conv.sending")}</p> : null}
            {entry.status === "failed" && entry.error ? (
              <p className="ae-request__error" role="alert">
                {t("conv.sendFailed", { message: entry.error })}
              </p>
            ) : null}
          </div>
          {entry.taskId ? <TaskCard taskId={entry.taskId} showText={false} /> : null}
        </li>
      );
    case "task":
      return (
        <li className="ae-entry ae-entry--task">
          <TaskCard taskId={entry.taskId} showText />
        </li>
      );
    case "agent":
      return (
        <li className="ae-entry ae-entry--agent" data-final={entry.final || undefined}>
          <p className="ae-agent__text">{entry.text}</p>
          <Time at={entry.at} />
        </li>
      );
    case "heard":
      return (
        <li className="ae-entry ae-entry--heard">
          <Icon name="mic" size={14} />
          <p>
            <span className="ae-heard__label">{t("conv.heard")}</span> {entry.text}
          </p>
        </li>
      );
    case "describe":
      return (
        <li className="ae-entry ae-entry--describe">
          <p className="ae-describe__label">
            <Icon name="eye" size={14} />
            {t("conv.describeResult")}
          </p>
          <p className="ae-describe__text">{entry.text}</p>
        </li>
      );
    case "error":
      return (
        <li className="ae-entry ae-entry--error" role="alert">
          <Icon name="alert" size={14} />
          <p>
            <span className="ae-error__label">{t("conv.engineNotice")}</span> {entry.message}
          </p>
        </li>
      );
  }
}

/** The conversation log; follows new activity unless the person scrolled up to read. */
export function Feed() {
  const { t } = useI18n();
  const { state } = useStore();
  const { entries, threads } = state.conversation;
  const scroller = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);

  useEffect(() => {
    const element = scroller.current;
    if (element && pinned.current) element.scrollTop = element.scrollHeight;
  }, [entries, threads, state.tasks]);

  return (
    <div
      className="ae-feed"
      ref={scroller}
      onScroll={(event) => {
        const element = event.currentTarget;
        pinned.current = element.scrollHeight - element.scrollTop - element.clientHeight < 48;
      }}
    >
      <ol className="ae-feed__list" aria-label={t("conv.log")} aria-live="polite" aria-relevant="additions">
        {entries.map((entry) => (
          <EntryView key={entry.id} entry={entry} />
        ))}
      </ol>
    </div>
  );
}
