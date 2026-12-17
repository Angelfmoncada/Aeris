import { useEffect, useState } from "react";
import { INTERRUPT_KINDS, type HostStatus, type InterruptKind } from "../bridge/types";
import { useI18n } from "../i18n";
import { formatList } from "../lib/format";
import { useNow } from "../lib/hooks";
import { useStore } from "../state/AppStore";
import { Button, IconButton } from "./Button";
import { Icon } from "./Icon";

/** Shown whenever the engine is not linked; offers a restart once the host gave up on it. */
export function EngineBanner({ compact = false }: { compact?: boolean }) {
  const { t } = useI18n();
  const { state, ui, commands } = useStore();
  const engine = state.host?.engine;
  if (engine?.state === "connected") return null;
  const failed = engine?.state === "failed";
  const status = engine ? t(`engine.state.${engine.state}`) : t("engine.state.unknown");
  return (
    <section className={compact ? "ae-banner ae-banner--engine ae-banner--compact" : "ae-banner ae-banner--engine"} role="status">
      <Icon name={failed ? "alert" : "info"} size={18} className="ae-banner__icon" />
      <div className="ae-banner__body">
        <p className="ae-banner__title">{failed ? status : t("engine.unavailable.title")}</p>
        {compact ? null : <p className="ae-banner__text">{t("engine.unavailable.body")}</p>}
        <p className="ae-banner__detail">{engine?.message ? `${status}: ${engine.message}` : status}</p>
      </div>
      {failed ? (
        <Button size="sm" icon="refresh" busy={ui.restarting} onClick={() => void commands.restartEngine()}>
          {ui.restarting ? t("engine.restarting") : t("engine.restart")}
        </Button>
      ) : null}
    </section>
  );
}

const VISIBLE_MS = 20_000;

function isKnownKind(kind: string): kind is InterruptKind {
  return (INTERRUPT_KINDS as readonly string[]).includes(kind);
}

function interruptKey(host: HostStatus | null): string | null {
  const interrupt = host?.last_interrupt;
  return interrupt ? `${interrupt.kind}:${interrupt.at_ms ?? ""}:${interrupt.task_id ?? ""}` : null;
}

/** Explains the last interruption (takeover, Escape, stop or pause shortcut) for a short while. */
export function InterruptBanner() {
  const { t, language } = useI18n();
  const { state, commands } = useStore();
  const host = state.host;
  const interrupt = host?.last_interrupt;
  const key = interruptKey(host);
  const [seen, setSeen] = useState<{ key: string; at: number } | null>(null);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const now = useNow(1000, key !== null && key !== dismissed);

  useEffect(() => {
    if (key !== null) setSeen((previous) => (previous?.key === key ? previous : { key, at: Date.now() }));
  }, [key]);

  if (!interrupt || key === null || key === dismissed || seen?.key !== key) return null;
  const startedAt = interrupt.at_ms ?? seen.at;
  if (now - startedAt > VISIBLE_MS) return null;

  const message = isKnownKind(interrupt.kind)
    ? t(`interrupt.${interrupt.kind}`)
    : t("interrupt.other", { kind: interrupt.kind });
  const released = interrupt.released ?? [];
  const paused = host?.paused_task_id;

  return (
    <section className="ae-banner ae-banner--interrupt" role="status">
      <Icon name={interrupt.kind === "resume" ? "play" : "pause"} size={18} className="ae-banner__icon" />
      <div className="ae-banner__body">
        <p className="ae-banner__title">{message}</p>
        {released.length > 0 ? (
          <p className="ae-banner__detail">{t("interrupt.released", { keys: formatList(released, language) })}</p>
        ) : null}
      </div>
      {paused ? (
        <Button size="sm" variant="primary" icon="play" onClick={() => void commands.resumeTask(paused)}>
          {t("task.resume")}
        </Button>
      ) : null}
      <IconButton icon="close" size="sm" label={t("common.dismiss")} onClick={() => setDismissed(key)} />
    </section>
  );
}
