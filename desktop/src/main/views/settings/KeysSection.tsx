import { useCallback, useEffect, useId, useState, type FormEvent } from "react";
import { BridgeFailure, parseBridgeError, redactSecret } from "../../../bridge/errors";
import { SECRET_NAMES, type SecretName, type SecretStatus } from "../../../bridge/types";
import { Button } from "../../../components/Button";
import { useI18n } from "../../../i18n";
import { describeError } from "../../../lib/errors";
import { useStore } from "../../../state/AppStore";

/** A failure message never repeats the key that was just typed. */
export function redactedFailure(error: unknown, secret: string): BridgeFailure {
  const parsed = parseBridgeError(error);
  return new BridgeFailure({ ...parsed, message: redactSecret(parsed.message, secret) });
}

function parseStatus(value: unknown): SecretStatus | null {
  if (typeof value !== "object" || value === null) return null;
  const record = value as Record<string, unknown>;
  const name = SECRET_NAMES.find((item) => item === record.name);
  if (!name || typeof record.configured !== "boolean") return null;
  const source = record.source === "keystore" || record.source === "environment" ? record.source : "none";
  return { name, configured: record.configured, source };
}

interface KeyFormProps {
  name: SecretName;
  /** Called with the new status after a key was stored or deleted. */
  onChanged: (status: SecretStatus) => void;
  compact?: boolean;
}

/**
 * Write-only key input: the value goes out once with `secrets.set` and the field is emptied
 * before the request leaves. Nothing ever reads a key back.
 */
export function KeyForm({ name, onChanged, compact = false }: KeyFormProps) {
  const { t } = useI18n();
  const { bridge, commands } = useStore();
  const ids = useId();
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const label = t(`secret.${name}`);

  async function submit(event: FormEvent) {
    event.preventDefault();
    const secret = value.trim();
    setValue("");
    if (secret === "" || busy) return;
    setBusy(true);
    try {
      const status = parseStatus(await bridge.engineCall("secrets.set", { name, value: secret }));
      if (status) onChanged(status);
      commands.notify("success", "keys.saved", { name: label });
    } catch (error: unknown) {
      commands.reportError(redactedFailure(error, secret));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className={compact ? "ae-keyform ae-keyform--compact" : "ae-keyform"} onSubmit={(event) => void submit(event)}>
      <label className={compact ? "ae-field__label" : "visually-hidden"} htmlFor={`${ids}-key`}>
        {t("keys.input", { name: label })}
      </label>
      <div className="ae-keyform__row">
        <input
          id={`${ids}-key`}
          className="ae-input"
          type="password"
          value={value}
          autoComplete="off"
          spellCheck={false}
          maxLength={4096}
          placeholder={t("keys.input", { name: label })}
          onChange={(event) => setValue(event.target.value)}
        />
        <Button type="submit" size="sm" variant="primary" busy={busy} disabled={value.trim() === ""}>
          {t("keys.save")}
        </Button>
      </div>
    </form>
  );
}

function KeyRow({ status, onChanged }: { status: SecretStatus; onChanged: (status: SecretStatus) => void }) {
  const { t } = useI18n();
  const { bridge, commands } = useStore();
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const label = t(`secret.${status.name}`);
  const source = status.source ?? (status.configured ? "keystore" : "none");

  async function remove() {
    setBusy(true);
    try {
      const next = parseStatus(await bridge.engineCall("secrets.delete", { name: status.name }));
      if (next) onChanged(next);
      commands.notify("success", "keys.deleted", { name: label });
      setConfirming(false);
    } catch (error: unknown) {
      commands.reportError(error);
    } finally {
      setBusy(false);
    }
  }

  return (
    <li className="ae-keyrow">
      <div className="ae-keyrow__head">
        <span className="ae-keyrow__name">{label}</span>
        <span className="ae-keyrow__source" data-source={source}>
          {t(`keys.source.${source}`)}
        </span>
      </div>
      {source === "environment" ? <p className="ae-field__hint">{t("keys.envNote")}</p> : null}
      <KeyForm name={status.name} onChanged={onChanged} />
      {source === "keystore" ? (
        confirming ? (
          <div className="ae-keyrow__confirm" role="group" aria-label={t("keys.deleteConfirm", { name: label })}>
            <span>{t("keys.deleteConfirm", { name: label })}</span>
            <Button size="sm" onClick={() => setConfirming(false)} disabled={busy}>
              {t("common.cancel")}
            </Button>
            <Button size="sm" variant="danger" busy={busy} onClick={() => void remove()}>
              {t("keys.delete")}
            </Button>
          </div>
        ) : (
          <Button size="sm" variant="quiet-danger" icon="trash" onClick={() => setConfirming(true)}>
            {t("keys.delete")}
          </Button>
        )
      ) : null}
    </li>
  );
}

/** Current key status for every provider; reloads with the engine. */
export function useSecretStatus(): { items: SecretStatus[]; update: (status: SecretStatus) => void; error: unknown } {
  const { bridge, connected } = useStore();
  const [items, setItems] = useState<SecretStatus[]>([]);
  const [error, setError] = useState<unknown>(null);

  useEffect(() => {
    if (!connected) return undefined;
    let cancelled = false;
    bridge.engineCall("secrets.status", {}).then(
      (value) => {
        if (cancelled) return;
        const list = Array.isArray(value?.items) ? value.items.map(parseStatus) : [];
        setItems(list.filter((item): item is SecretStatus => item !== null));
        setError(null);
      },
      (failure: unknown) => {
        if (!cancelled) setError(failure);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [bridge, connected]);

  const update = useCallback((status: SecretStatus) => {
    setItems((current) => {
      const others = current.filter((item) => item.name !== status.name);
      return [...others, status];
    });
  }, []);
  return { items, update, error };
}

export function KeysSection() {
  const { t } = useI18n();
  const { connected } = useStore();
  const { items, update, error } = useSecretStatus();
  if (!connected) return <p className="ae-placeholder">{t("settings.needsEngine")}</p>;
  const byName = new Map(items.map((item) => [item.name, item]));
  return (
    <>
      <p className="ae-section__intro">{t("keys.intro")}</p>
      {error ? (
        <p className="ae-field__error" role="alert">
          {describeError(t, error)}
        </p>
      ) : null}
      <ul className="ae-keys">
        {SECRET_NAMES.map((name) => (
          <KeyRow key={name} status={byName.get(name) ?? { name, configured: false, source: "none" }} onChanged={update} />
        ))}
      </ul>
    </>
  );
}
