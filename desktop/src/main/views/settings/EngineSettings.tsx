import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import type { SettingsDoc, SettingsPatch, SettingsSection } from "../../../bridge/types";
import { Button } from "../../../components/Button";
import { useI18n } from "../../../i18n";
import { describeError } from "../../../lib/errors";
import { useStore } from "../../../state/AppStore";
import { diffDoc, isEmptyPatch, parseSettingsDoc } from "./model";

interface EngineSettingsValue {
  doc: SettingsDoc | null;
  loading: boolean;
  /** Why the document could not be loaded (described in the current language when shown). */
  loadError: unknown;
  reload: () => void;
  /** Sends a partial update; resolves to an error message, or null when saved. */
  save: (patch: SettingsPatch) => Promise<string | null>;
}

const EngineSettingsContext = createContext<EngineSettingsValue | null>(null);

/** Loads `settings.get` once for every settings page and applies `settings.update` patches. */
export function EngineSettingsProvider({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  const { bridge, connected } = useStore();
  const [doc, setDoc] = useState<SettingsDoc | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState<unknown>(null);
  const [generation, setGeneration] = useState(0);

  useEffect(() => {
    if (!connected) return undefined;
    let cancelled = false;
    setLoading(true);
    bridge.engineCall("settings.get", {}).then(
      (value) => {
        if (cancelled) return;
        const parsed = parseSettingsDoc(value);
        setDoc(parsed);
        setLoadError(parsed ? null : new Error("settings.get returned an invalid document"));
        setLoading(false);
      },
      (error: unknown) => {
        if (cancelled) return;
        setLoadError(error);
        setLoading(false);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [bridge, connected, generation]);

  const save = useCallback(
    async (patch: SettingsPatch): Promise<string | null> => {
      if (isEmptyPatch(patch)) return null;
      try {
        const updated = parseSettingsDoc(await bridge.engineCall("settings.update", { patch }));
        if (updated) setDoc(updated);
        else setGeneration((value) => value + 1);
        return null;
      } catch (error: unknown) {
        return describeError(t, error);
      }
    },
    [bridge, t],
  );

  const value = useMemo<EngineSettingsValue>(
    () => ({ doc, loading, loadError, reload: () => setGeneration((n) => n + 1), save }),
    [doc, loading, loadError, save],
  );
  return <EngineSettingsContext.Provider value={value}>{children}</EngineSettingsContext.Provider>;
}

export function useEngineSettings(): EngineSettingsValue {
  const value = useContext(EngineSettingsContext);
  if (!value) throw new Error("useEngineSettings must be used inside EngineSettingsProvider");
  return value;
}

export interface Draft {
  draft: SettingsDoc;
  patch: SettingsPatch;
  dirty: boolean;
  set: <S extends SettingsSection, K extends keyof SettingsDoc[S]>(section: S, key: K, value: SettingsDoc[S][K]) => void;
  reset: () => void;
}

/** Local edits of some sections; `patch` holds only the fields that changed. */
export function useDraft(doc: SettingsDoc, sections: readonly SettingsSection[]): Draft {
  const [draft, setDraft] = useState<SettingsDoc>(doc);
  useEffect(() => setDraft(doc), [doc]);
  const patch = useMemo(() => diffDoc(doc, draft, sections), [doc, draft, sections]);
  const set = useCallback(
    <S extends SettingsSection, K extends keyof SettingsDoc[S]>(section: S, key: K, value: SettingsDoc[S][K]) => {
      setDraft((current) => ({ ...current, [section]: { ...current[section], [key]: value } }));
    },
    [],
  );
  return { draft, patch, dirty: !isEmptyPatch(patch), set, reset: () => setDraft(doc) };
}

interface SaveBarProps {
  draft: Draft;
  invalid: boolean;
  onSave: (patch: SettingsPatch) => Promise<string | null>;
}

/** Appears only with unsaved changes: discard or save them as one patch. */
export function SaveBar({ draft, invalid, onSave }: SaveBarProps) {
  const { t } = useI18n();
  const { commands } = useStore();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!draft.dirty && !error) return null;

  async function save() {
    setBusy(true);
    const message = await onSave(draft.patch);
    setBusy(false);
    setError(message);
    if (message === null) commands.notify("success", "settings.saved");
  }

  return (
    <div className="ae-savebar" role="region" aria-label={t("settings.unsaved")}>
      <p className="ae-savebar__text">
        {error ? <span role="alert">{t("settings.saveError", { message: error })}</span> : t("settings.unsaved")}
      </p>
      <Button
        size="sm"
        variant="ghost"
        disabled={busy}
        onClick={() => {
          draft.reset();
          setError(null);
        }}
      >
        {t("common.discard")}
      </Button>
      <Button size="sm" variant="primary" busy={busy} disabled={invalid || !draft.dirty} onClick={() => void save()}>
        {busy ? t("common.saving") : t("common.save")}
      </Button>
    </div>
  );
}

/** Wraps the pages that edit the engine's settings: they need it connected and loaded. */
export function EngineGate({ children }: { children: (doc: SettingsDoc) => ReactNode }) {
  const { t } = useI18n();
  const { connected } = useStore();
  const { doc, loading, loadError, reload } = useEngineSettings();
  if (!connected) return <p className="ae-placeholder">{t("settings.needsEngine")}</p>;
  if (loadError) {
    return (
      <div className="ae-placeholder">
        <p role="alert">{describeError(t, loadError)}</p>
        <Button size="sm" icon="refresh" onClick={reload}>
          {t("common.retry")}
        </Button>
      </div>
    );
  }
  if (!doc || loading) return <p className="ae-placeholder">{t("common.loading")}</p>;
  return <>{children(doc)}</>;
}
