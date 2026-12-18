import { useId, useRef, useState, type KeyboardEvent } from "react";
import type { Platform } from "../bridge/types";
import { useI18n } from "../i18n";
import { useArmed } from "../lib/hooks";
import { formatCombo } from "../lib/keycaps";
import type { PendingControl } from "../state/dialogs";
import { Button } from "./Button";
import { ARM_DELAY_MS } from "./ConfirmDialog";
import { Icon, type IconName } from "./Icon";
import { Modal } from "./Modal";

interface ControlDialogProps {
  pending: PendingControl;
  emergencyCombo: string;
  platform: Platform;
  onReply: (requestId: string, granted: boolean) => Promise<void> | void;
  compact?: boolean;
}

/**
 * Authorization of the Control mode for one task. Focus starts on Reject, Escape rejects and
 * Enter never grants: granting real mouse and keyboard takes a deliberate click or Space.
 */
export function ControlDialog({ pending, emergencyCombo, platform, onReply, compact = false }: ControlDialogProps) {
  const { t } = useI18n();
  const ids = useId();
  const rejectRef = useRef<HTMLButtonElement>(null);
  const armed = useArmed(ARM_DELAY_MS);
  const [busy, setBusy] = useState(false);
  const { params, requestId } = pending;
  const apps = params.apps ?? [];

  async function reply(granted: boolean) {
    if (busy || (granted && !armed)) return;
    setBusy(true);
    try {
      await onReply(requestId, granted);
    } finally {
      setBusy(false);
    }
  }

  function onGrantKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
    }
  }

  const points: { icon: IconName; text: string }[] = [
    { icon: "cursor", text: t("control.point.real") },
    { icon: "pause", text: t("control.point.takeover") },
    { icon: "keyboard", text: t("control.point.escape") },
    { icon: "stop", text: t("control.point.emergency", { combo: formatCombo(emergencyCombo, platform, t) }) },
  ];

  return (
    <Modal
      role="alertdialog"
      labelledBy={`${ids}-title`}
      describedBy={`${ids}-points`}
      initialFocus={rejectRef}
      onEscape={() => void reply(false)}
      className={compact ? "ae-gate ae-gate--control ae-gate--compact" : "ae-gate ae-gate--control"}
    >
      <h2 className="ae-gate__title" id={`${ids}-title`}>
        {t("control.heading")}
      </h2>
      {params.reason ? (
        <div className="ae-gate__reason">
          <span className="ae-gate__label">{t("control.reasonLabel")}</span>
          <p>{params.reason}</p>
          <p className="ae-gate__source">{t("gate.describedByAssistant")}</p>
        </div>
      ) : null}
      <div className="ae-gate__apps">
        <span className="ae-gate__label">{t("control.appsLabel")}</span>
        {apps.length > 0 ? (
          <ul className="ae-gate__applist">
            {apps.map((app) => (
              <li key={app}>{app}</li>
            ))}
          </ul>
        ) : (
          <p className="ae-gate__muted">{t("control.appsUnknown")}</p>
        )}
      </div>
      <ul className="ae-gate__points" id={`${ids}-points`}>
        {points.map((point) => (
          <li key={point.icon}>
            <Icon name={point.icon} size={16} />
            <span>{point.text}</span>
          </li>
        ))}
      </ul>
      <p className="ae-gate__note">{t("control.taskOnly")}</p>
      <div className="ae-gate__actions">
        <Button ref={rejectRef} variant="secondary" busy={busy} onClick={() => void reply(false)}>
          {t("control.deny")}
        </Button>
        <Button
          variant="primary"
          icon="cursor"
          disabled={!armed || busy}
          onKeyDown={onGrantKeyDown}
          onClick={() => void reply(true)}
        >
          {t("control.grant")}
        </Button>
      </div>
    </Modal>
  );
}
