import { useEffect } from "react";
import { useI18n } from "../i18n";
import type { Notice } from "../state/actions";
import { useStore } from "../state/AppStore";
import { IconButton } from "./Button";
import { Icon, type IconName } from "./Icon";

const LIFETIME_MS: Readonly<Record<Notice["level"], number>> = {
  info: 6000,
  success: 4000,
  warning: 10000,
  error: 9000,
};

const ICONS: Readonly<Record<Notice["level"], IconName>> = {
  info: "info",
  success: "check",
  warning: "alert",
  error: "alert",
};

function NoticeItem({ notice, onDismiss }: { notice: Notice; onDismiss: (id: string) => void }) {
  const { t } = useI18n();
  useEffect(() => {
    if (notice.sticky) return undefined;
    const timer = window.setTimeout(() => onDismiss(notice.id), LIFETIME_MS[notice.level]);
    return () => window.clearTimeout(timer);
  }, [notice.id, notice.level, notice.sticky, onDismiss]);

  return (
    <li className={`ae-notice ae-notice--${notice.level}`} role={notice.level === "error" ? "alert" : "status"}>
      <Icon name={ICONS[notice.level]} size={16} className="ae-notice__icon" />
      <div className="ae-notice__body">
        <p className="ae-notice__text">{t(notice.key, notice.vars)}</p>
        {notice.detail ? <p className="ae-notice__detail">{notice.detail}</p> : null}
      </div>
      <IconButton icon="close" size="sm" label={t("common.dismiss")} onClick={() => onDismiss(notice.id)} />
    </li>
  );
}

interface NoticeStackProps {
  /** Laid out in the flow of a small window instead of floating over the content. */
  compact?: boolean;
  /** Shows only the newest notices; older ones wait their turn (their timers start when shown). */
  limit?: number;
}

/** Transient feedback and the host's warnings (those stay until dismissed). */
export function NoticeStack({ compact = false, limit }: NoticeStackProps) {
  const { state, commands } = useStore();
  const items = state.notices.items;
  if (items.length === 0) return null;
  const visible = limit === undefined ? items : items.slice(-limit);
  return (
    <ol className={compact ? "ae-notices ae-notices--compact" : "ae-notices"}>
      {visible.map((notice) => (
        <NoticeItem key={notice.id} notice={notice} onDismiss={commands.dismissNotice} />
      ))}
    </ol>
  );
}
