import { useId, useRef, useState, type KeyboardEvent } from "react";
import type { RiskLevel } from "../bridge/types";
import { hasKey, useI18n } from "../i18n";
import { useArmed, useNow } from "../lib/hooks";
import type { PendingConfirm } from "../state/dialogs";
import { Button } from "./Button";
import { RiskChip } from "./Chips";
import { Modal } from "./Modal";

/** Clicks and keys that were in flight when the dialog appeared are ignored for this long. */
export const ARM_DELAY_MS = 600;

const STRICT_RISKS: readonly RiskLevel[] = ["high", "critical"];

interface ConfirmDialogProps {
  pending: PendingConfirm;
  /** Other confirmations waiting behind this one. */
  queued: number;
  onReply: (confirmId: string, approved: boolean) => Promise<void> | void;
  /** Removes the request locally once its time is over and the host has not closed it. */
  onDismiss: (confirmId: string) => void;
  compact?: boolean;
}

/**
 * Human gate for one risky action. Focus starts on Deny, Escape denies, and Enter never approves
 * (the risk shown comes from the engine and may be understated): approving takes a deliberate
 * click or Space.
 */
export function ConfirmDialog({ pending, queued, onReply, onDismiss, compact = false }: ConfirmDialogProps) {
  const { t } = useI18n();
  const { params } = pending;
  const ids = useId();
  const denyRef = useRef<HTMLButtonElement>(null);
  const armed = useArmed(ARM_DELAY_MS);
  const [busy, setBusy] = useState(false);
  const now = useNow(250);
  const deadline = pending.deadline ?? pending.receivedAt + params.timeout_s * 1000;
  const remaining = Math.max(0, Math.ceil((deadline - now) / 1000));
  const expired = remaining === 0;
  const strict = STRICT_RISKS.includes(params.risk);

  const categoryKey = `category.${params.category ? params.category : "general"}`;
  const category = hasKey(categoryKey) ? t(categoryKey) : (params.category ?? "");

  async function reply(approved: boolean) {
    if (busy || (approved && (!armed || expired))) return;
    setBusy(true);
    try {
      await onReply(params.confirm_id, approved);
    } finally {
      setBusy(false);
    }
  }

  function onApproveKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
    }
  }

  return (
    <Modal
      role="alertdialog"
      labelledBy={`${ids}-title`}
      describedBy={`${ids}-summary`}
      initialFocus={denyRef}
      onEscape={() => (expired ? onDismiss(params.confirm_id) : void reply(false))}
      className={compact ? "ae-gate ae-gate--compact" : "ae-gate"}
    >
      <p className="ae-gate__lead">{t("confirm.heading")}</p>
      <p className="ae-gate__source">{t("gate.describedByAssistant")}</p>
      <h2 className="ae-gate__title" id={`${ids}-title`}>
        {params.title}
      </h2>
      <p className="ae-gate__summary" id={`${ids}-summary`}>
        {params.summary}
      </p>
      <dl className="ae-gate__facts">
        <div>
          <dt>{t("confirm.categoryLabel")}</dt>
          <dd>{category}</dd>
        </div>
        <div>
          <dt>{t("confirm.riskLabel")}</dt>
          <dd>
            <RiskChip risk={params.risk} />
          </dd>
        </div>
      </dl>
      <p className={expired ? "ae-gate__timer ae-gate__timer--expired" : "ae-gate__timer tabular"}>
        {expired ? t("confirm.expired") : t("confirm.countdown", { seconds: remaining })}
      </p>
      {!expired && pending.timeUncertain ? <p className="ae-gate__note">{t("confirm.timeUncertain")}</p> : null}
      {!expired ? <p className="ae-gate__note">{t("confirm.enterNote")}</p> : null}
      <div className="ae-gate__actions">
        {expired ? (
          <Button variant="secondary" onClick={() => onDismiss(params.confirm_id)}>
            {t("common.close")}
          </Button>
        ) : (
          <>
            <Button ref={denyRef} variant="secondary" busy={busy} onClick={() => void reply(false)}>
              {t("confirm.deny")}
            </Button>
            <Button
              variant={strict ? "danger" : "primary"}
              disabled={!armed || busy}
              onKeyDown={onApproveKeyDown}
              onClick={() => void reply(true)}
            >
              {t("confirm.approve")}
            </Button>
          </>
        )}
      </div>
      {queued > 0 ? <p className="ae-gate__queue">{t("confirm.more", { count: queued })}</p> : null}
    </Modal>
  );
}
