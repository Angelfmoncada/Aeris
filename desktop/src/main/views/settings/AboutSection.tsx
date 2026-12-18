import { useEffect, useState } from "react";
import type { TelemetrySummary } from "../../../bridge/types";
import { Button } from "../../../components/Button";
import { Glyph } from "../../../components/Orb";
import { useI18n } from "../../../i18n";
import { describeError } from "../../../lib/errors";
import { formatNumber } from "../../../lib/format";
import { useStore } from "../../../state/AppStore";

function parseTelemetry(value: unknown): TelemetrySummary | null {
  if (typeof value !== "object" || value === null) return null;
  const record = value as Record<string, unknown>;
  if (!Array.isArray(record.metrics)) return null;
  const metrics = record.metrics.flatMap((item: unknown) => {
    if (typeof item !== "object" || item === null) return [];
    const m = item as Record<string, unknown>;
    return typeof m.name === "string" &&
      typeof m.count === "number" &&
      typeof m.p50_ms === "number" &&
      typeof m.p95_ms === "number"
      ? [{ name: m.name, count: m.count, p50_ms: m.p50_ms, p95_ms: m.p95_ms }]
      : [];
  });
  const process = typeof record.process === "object" && record.process !== null ? (record.process as TelemetrySummary["process"]) : undefined;
  return process ? { metrics, process } : { metrics };
}

function Performance() {
  const { t, language } = useI18n();
  const { bridge, connected } = useStore();
  const [summary, setSummary] = useState<TelemetrySummary | null>(null);
  const [error, setError] = useState<unknown>(null);

  useEffect(() => {
    if (!connected) return undefined;
    let cancelled = false;
    bridge.engineCall("telemetry.summary", {}).then(
      (value) => {
        if (!cancelled) setSummary(parseTelemetry(value));
      },
      (failure: unknown) => {
        if (!cancelled) setError(failure);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [bridge, connected]);

  if (!connected) return null;
  if (error) return <p className="ae-field__error">{describeError(t, error)}</p>;
  if (!summary) return <p className="ae-muted">{t("common.loading")}</p>;
  const cpu = summary.process?.cpu_percent;
  const rss = summary.process?.rss_mb;
  return (
    <section className="ae-group">
      <h3 className="ae-group__title">{t("about.performance")}</h3>
      {summary.metrics.length === 0 ? (
        <p className="ae-muted">{t("about.noMetrics")}</p>
      ) : (
        <table className="ae-table">
          <thead>
            <tr>
              <th scope="col">{t("about.metric")}</th>
              <th scope="col">{t("about.count")}</th>
              <th scope="col">{t("about.p50")}</th>
              <th scope="col">{t("about.p95")}</th>
            </tr>
          </thead>
          <tbody>
            {summary.metrics.map((metric) => (
              <tr key={metric.name}>
                <th scope="row">{metric.name}</th>
                <td className="tabular">{formatNumber(metric.count, language, 0)}</td>
                <td className="tabular">{t("common.ms", { value: formatNumber(metric.p50_ms, language) })}</td>
                <td className="tabular">{t("common.ms", { value: formatNumber(metric.p95_ms, language) })}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {typeof cpu === "number" && typeof rss === "number" ? (
        <p className="ae-muted">
          {t("about.process", { cpu: formatNumber(cpu, language), rss: formatNumber(rss, language, 0) })}
        </p>
      ) : null}
    </section>
  );
}

export function AboutSection() {
  const { t } = useI18n();
  const { state, commands } = useStore();
  const info = state.desktop.info;
  const engine = state.host?.engine;
  return (
    <>
      <div className="ae-about">
        <Glyph size={48} />
        <div>
          <p className="ae-about__name">{t("app.name")}</p>
          <p className="ae-about__tagline">{t("about.tagline")}</p>
        </div>
      </div>
      <dl className="ae-facts">
        <div>
          <dt>{t("about.versionLabel")}</dt>
          <dd className="tabular">{info?.version ?? "…"}</dd>
        </div>
        <div>
          <dt>{t("about.platform")}</dt>
          <dd>{info ? `${info.platform} ${info.arch}`.trim() : "…"}</dd>
        </div>
        <div>
          <dt>{t("about.engine")}</dt>
          <dd>{engine ? `${t(`engine.state.${engine.state}`)}${engine.version ? ` ${engine.version}` : ""}` : "…"}</dd>
        </div>
      </dl>
      <Performance />
      <div className="ae-quit">
        <Button variant="quiet-danger" icon="power" onClick={() => void commands.quitApp()}>
          {t("about.quit")}
        </Button>
        <p className="ae-field__hint">{t("about.quitHint")}</p>
      </div>
    </>
  );
}
