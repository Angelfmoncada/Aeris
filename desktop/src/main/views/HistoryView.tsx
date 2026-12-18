import { useCallback, useEffect, useId, useRef, useState } from "react";
import { parseTaskList } from "../../bridge/guards";
import type { TaskSummary } from "../../bridge/types";
import { Button } from "../../components/Button";
import { TaskStateChip } from "../../components/Chips";
import { Modal } from "../../components/Modal";
import { useI18n } from "../../i18n";
import { formatDateTime } from "../../lib/format";
import { useStore } from "../../state/AppStore";

const PAGE = 50;

function ClearDialog({ onCancel, onConfirm }: { onCancel: () => void; onConfirm: () => Promise<void> }) {
  const { t } = useI18n();
  const ids = useId();
  const cancelRef = useRef<HTMLButtonElement>(null);
  const [busy, setBusy] = useState(false);
  return (
    <Modal
      role="alertdialog"
      labelledBy={`${ids}-title`}
      describedBy={`${ids}-body`}
      initialFocus={cancelRef}
      onEscape={onCancel}
      className="ae-gate"
    >
      <h2 className="ae-gate__title" id={`${ids}-title`}>
        {t("history.clear.title")}
      </h2>
      <p className="ae-gate__summary" id={`${ids}-body`}>
        {t("history.clear.body")}
      </p>
      <div className="ae-gate__actions">
        <Button ref={cancelRef} onClick={onCancel} disabled={busy}>
          {t("common.cancel")}
        </Button>
        <Button
          variant="danger"
          busy={busy}
          onClick={() => {
            setBusy(true);
            void onConfirm().finally(() => setBusy(false));
          }}
        >
          {t("history.clear.confirm")}
        </Button>
      </div>
    </Modal>
  );
}

export function HistoryView() {
  const { t, language } = useI18n();
  const { bridge, commands, connected } = useStore();
  const [items, setItems] = useState<TaskSummary[]>([]);
  const [loading, setLoading] = useState(false);
  const [hasMore, setHasMore] = useState(false);
  const [query, setQuery] = useState("");
  const [confirming, setConfirming] = useState(false);
  const [storing, setStoring] = useState<boolean | null>(null);

  const load = useCallback(
    async (before?: number) => {
      setLoading(true);
      try {
        const page = parseTaskList(
          await bridge.engineCall("history.list", before === undefined ? { limit: PAGE } : { limit: PAGE, before_ms: before }),
        ) ?? [];
        setItems((previous) => {
          const known = new Set(previous.map((item) => item.task_id));
          const fresh = page.filter((item) => !known.has(item.task_id));
          return before === undefined ? page : [...previous, ...fresh];
        });
        setHasMore(page.length >= PAGE);
      } catch (error: unknown) {
        commands.reportError(error);
      } finally {
        setLoading(false);
      }
    },
    [bridge, commands],
  );

  useEffect(() => {
    if (!connected) return;
    void load();
    bridge.engineCall("settings.get", {}).then(
      (doc) => setStoring(typeof doc?.privacy?.store_history === "boolean" ? doc.privacy.store_history : null),
      () => setStoring(null),
    );
  }, [bridge, connected, load]);

  async function clear() {
    try {
      const result = await bridge.engineCall("history.clear", {});
      commands.notify("success", "history.cleared", { count: typeof result?.count === "number" ? result.count : 0 });
      setItems([]);
      setHasMore(false);
      setConfirming(false);
    } catch (error: unknown) {
      commands.reportError(error);
    }
  }

  const needle = query.trim().toLowerCase();
  const visible = needle === "" ? items : items.filter((item) => item.text.toLowerCase().includes(needle));
  const oldest = items.reduce<number | undefined>(
    (min, item) => (min === undefined || item.created_ms < min ? item.created_ms : min),
    undefined,
  );

  return (
    <section className="ae-view ae-history" aria-labelledby="history-title">
      <header className="ae-view__head">
        <h1 className="ae-view__title" id="history-title">
          {t("history.title")}
        </h1>
        <div className="ae-view__tools">
          <label className="visually-hidden" htmlFor="history-search">
            {t("history.search")}
          </label>
          <input
            id="history-search"
            className="ae-input ae-input--search"
            type="search"
            value={query}
            placeholder={t("history.search")}
            onChange={(event) => setQuery(event.target.value)}
          />
          <Button
            size="sm"
            variant="quiet-danger"
            icon="trash"
            disabled={!connected || items.length === 0}
            onClick={() => setConfirming(true)}
          >
            {t("history.clear")}
          </Button>
        </div>
      </header>
      {storing === false ? <p className="ae-inline-note">{t("history.disabled")}</p> : null}
      {!connected ? (
        <p className="ae-placeholder">{t("settings.needsEngine")}</p>
      ) : visible.length === 0 && !loading ? (
        <p className="ae-placeholder">{needle ? t("history.noMatches", { query: query.trim() }) : t("history.empty")}</p>
      ) : (
        <div className="ae-scroll">
          <ul className="ae-history__list">
            {visible.map((item) => (
              <li key={item.task_id} className="ae-history__item">
                <div className="ae-history__main">
                  <p className="ae-history__text">{item.text}</p>
                  {item.result?.summary ? <p className="ae-history__summary">{item.result.summary}</p> : null}
                </div>
                <div className="ae-history__meta">
                  <TaskStateChip state={item.state} />
                  <span>{t(`mode.${item.mode}`)}</span>
                  <span className="tabular">{formatDateTime(item.created_ms, language)}</span>
                </div>
              </li>
            ))}
          </ul>
          {hasMore && needle === "" ? (
            <Button size="sm" busy={loading} onClick={() => void load(oldest)}>
              {t("history.loadMore")}
            </Button>
          ) : null}
        </div>
      )}
      {confirming ? <ClearDialog onCancel={() => setConfirming(false)} onConfirm={clear} /> : null}
    </section>
  );
}
