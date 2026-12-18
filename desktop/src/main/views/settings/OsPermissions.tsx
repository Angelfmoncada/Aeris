import { useCallback, useEffect, useId, useRef, useState } from "react";
import { OS_PERMISSION_KINDS, type OsPermissionKind, type OsPermissions } from "../../../bridge/types";
import { Button } from "../../../components/Button";
import { Chip } from "../../../components/Chips";
import { useI18n } from "../../../i18n";
import { describeError } from "../../../lib/errors";
import { platformOf } from "../../../lib/platform";
import { useStore } from "../../../state/AppStore";

interface OsPermissionsState {
  /** Undefined until the first answer; null outside macOS. */
  permissions: OsPermissions | null | undefined;
  loadError: unknown;
  reload: () => void;
  /** Stores a status returned by a request (newer than any read still in flight). */
  apply: (permissions: OsPermissions) => void;
}

/** Focus and visibility often change together when the window comes back: one read for both. */
export const RECHECK_DELAY_MS = 500;

/**
 * The macOS permission status, read on mount and again whenever the window comes back: the
 * person may have changed it in System Settings meanwhile. Those automatic reads stop outside
 * macOS (the answer is null) and after a failed read, until the person checks again by hand.
 */
export function useOsPermissions(): OsPermissionsState {
  const { bridge } = useStore();
  const [permissions, setPermissions] = useState<OsPermissions | null | undefined>(undefined);
  const [loadError, setLoadError] = useState<unknown>(null);
  // Only the newest read or request may change the status.
  const latest = useRef(0);
  const automatic = useRef(true);

  const reload = useCallback(() => {
    const request = ++latest.current;
    bridge.osPermissions().then(
      (value) => {
        if (request !== latest.current) return;
        automatic.current = value !== null;
        setPermissions(value);
        setLoadError(null);
      },
      (error: unknown) => {
        if (request !== latest.current) return;
        automatic.current = false;
        setLoadError(error);
      },
    );
  }, [bridge]);

  const apply = useCallback((value: OsPermissions) => {
    latest.current += 1;
    setPermissions(value);
    setLoadError(null);
  }, []);

  useEffect(() => {
    reload();
    let timer: number | undefined;
    const recheck = () => {
      if (!automatic.current) return;
      window.clearTimeout(timer);
      timer = window.setTimeout(reload, RECHECK_DELAY_MS);
    };
    const onVisibility = () => {
      if (document.visibilityState === "visible") recheck();
    };
    window.addEventListener("focus", recheck);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      // Answers that arrive after unmounting are ignored, and no read is left waiting.
      latest.current += 1;
      window.clearTimeout(timer);
      window.removeEventListener("focus", recheck);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [reload]);

  return { permissions, loadError, reload, apply };
}

interface RowProps {
  kind: OsPermissionKind;
  granted: boolean;
  busy: boolean;
  /** A request for this permission came back without it. */
  asked: boolean;
  error: unknown;
  onRequest: (kind: OsPermissionKind) => void;
  onOpen: (kind: OsPermissionKind) => void;
}

function PermissionRow({ kind, granted, busy, asked, error, onRequest, onOpen }: RowProps) {
  const { t } = useI18n();
  const name = t(`osperm.${kind}`);
  const notes: string[] = [];
  if (asked && !granted) {
    notes.push(t("osperm.notGranted"));
    // macOS often applies Screen Recording only after the app restarts.
    if (kind === "screen_recording") notes.push(t("osperm.restart"));
  }
  return (
    <li className="ae-osperm">
      <div className="ae-osperm__text">
        <span className="ae-osperm__name">{name}</span>
        <span className="ae-osperm__why">{t(`osperm.${kind}.why`)}</span>
      </div>
      <Chip tone={granted ? "success" : "warning"}>{granted ? t("osperm.granted") : t("osperm.missing")}</Chip>
      <div className="ae-osperm__actions">
        {granted ? null : (
          <Button
            size="sm"
            variant="primary"
            busy={busy}
            aria-label={`${t("osperm.request")}: ${name}`}
            onClick={() => onRequest(kind)}
          >
            {t("osperm.request")}
          </Button>
        )}
        <Button size="sm" icon="open" aria-label={`${t("osperm.open")}: ${name}`} onClick={() => onOpen(kind)}>
          {t("osperm.open")}
        </Button>
      </div>
      {/* Always present, so screen readers announce the notes that appear after a request. */}
      <div className="ae-osperm__status" role="status">
        {notes.map((note) => (
          <p key={note} className="ae-osperm__note">
            {note}
          </p>
        ))}
      </div>
      {error ? (
        <p className="ae-field__error ae-osperm__note" role="alert">
          {t("osperm.actionError", { message: describeError(t, error) })}
        </p>
      ) : null}
    </li>
  );
}

interface OsPermissionsBlockProps {
  /** Level of the block's heading in the page that contains it. */
  headingLevel?: 2 | 3;
}

/**
 * The macOS privacy permissions, kept apart from the Aeris consent: both are needed. Shown only
 * when the shell reports them (macOS); the calls never hold up the rest of the page.
 */
export function OsPermissionsBlock({ headingLevel = 3 }: OsPermissionsBlockProps) {
  const { t } = useI18n();
  const { bridge, state } = useStore();
  const ids = useId();
  const { permissions, loadError, reload, apply } = useOsPermissions();
  const [busy, setBusy] = useState<OsPermissionKind | null>(null);
  const [asked, setAsked] = useState<ReadonlySet<OsPermissionKind>>(() => new Set());
  const [failure, setFailure] = useState<{ kind: OsPermissionKind; error: unknown } | null>(null);
  const macos = platformOf(state.desktop.info) === "macos";

  // Nothing to show outside macOS, nor while the first answer is pending. A first read that
  // failed is shown only on macOS, where the permissions matter.
  if (permissions === null) return null;
  if (permissions === undefined && !(loadError && macos)) return null;

  async function request(kind: OsPermissionKind) {
    setBusy(kind);
    setFailure(null);
    try {
      const next = await bridge.requestOsPermission(kind);
      apply(next);
      setAsked((current) => new Set(current).add(kind));
    } catch (error: unknown) {
      setFailure({ kind, error });
    } finally {
      setBusy(null);
    }
  }

  async function open(kind: OsPermissionKind) {
    setFailure(null);
    try {
      await bridge.openOsPrivacySettings(kind);
    } catch (error: unknown) {
      setFailure({ kind, error });
    }
  }

  const Heading = headingLevel === 2 ? "h2" : "h3";
  return (
    <section className="ae-group ae-osperms" aria-labelledby={`${ids}-title`}>
      <Heading className="ae-group__title" id={`${ids}-title`}>
        {t("osperm.title")}
      </Heading>
      <p className="ae-field__hint">{t("osperm.intro")}</p>
      {permissions ? (
        <ul className="ae-osperms__list">
          {OS_PERMISSION_KINDS.map((kind) => (
            <PermissionRow
              key={kind}
              kind={kind}
              granted={permissions[kind]}
              busy={busy === kind}
              asked={asked.has(kind)}
              error={failure?.kind === kind ? failure.error : null}
              onRequest={(which) => void request(which)}
              onOpen={(which) => void open(which)}
            />
          ))}
        </ul>
      ) : null}
      {loadError ? (
        <p className="ae-field__error" role="alert">
          {t("osperm.loadError", { message: describeError(t, loadError) })}
        </p>
      ) : null}
      <div className="ae-osperms__tools">
        <Button size="sm" variant="ghost" icon="refresh" onClick={reload}>
          {t("osperm.recheck")}
        </Button>
      </div>
    </section>
  );
}
