import type { HostStatus } from "../bridge/types";
import { useI18n } from "../i18n";
import { Icon } from "./Icon";

/** Engine link: a colored dot plus its state in words. */
export function EngineLink({ host }: { host: HostStatus | null }) {
  const { t } = useI18n();
  const state = host?.engine.state;
  const label = state ? t(`engine.state.${state}`) : t("engine.state.unknown");
  return (
    <span className="ae-link" data-state={state ?? "unknown"}>
      <span className="ae-link__dot" aria-hidden="true" />
      <span>{label}</span>
    </span>
  );
}

/**
 * The visible indicators required while Aeris captures the screen, listens, holds Control or
 * waits after a takeover. Rendered only while they apply; never hidden behind a menu.
 */
export function ActivityIndicators({ host, compact = false }: { host: HostStatus | null; compact?: boolean }) {
  const { t } = useI18n();
  if (!host) return null;
  const items = [
    host.capture_active ? { key: "capture", icon: "screen" as const, label: t("status.capture") } : null,
    host.mic_active ? { key: "mic", icon: "mic" as const, label: t("status.mic") } : null,
    host.control_task_id ? { key: "control", icon: "cursor" as const, label: t("status.control") } : null,
    host.paused_task_id ? { key: "paused", icon: "pause" as const, label: t("status.paused") } : null,
  ].filter((item) => item !== null);
  if (items.length === 0) return null;
  return (
    <ul className={compact ? "ae-indicators ae-indicators--compact" : "ae-indicators"} aria-label={t("status.region")}>
      {items.map((item) => (
        <li key={item.key} className={`ae-indicator ae-indicator--${item.key}`} title={item.label}>
          <Icon name={item.icon} size={14} />
          <span className={compact ? "visually-hidden" : undefined}>{item.label}</span>
        </li>
      ))}
    </ul>
  );
}
