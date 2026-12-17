import { useId, useState } from "react";
import { useI18n } from "../i18n";
import type { ConsentKind } from "../state/commands";
import { useStore } from "../state/AppStore";
import { Button, IconButton } from "./Button";
import { Icon } from "./Icon";

/**
 * Asks for the one permission a request needs. Nothing is granted implicitly: the person reads
 * what the permission allows and presses the explicit button.
 */
export function ConsentCard({ kind }: { kind: ConsentKind }) {
  const { t } = useI18n();
  const { commands } = useStore();
  const ids = useId();
  const [busy, setBusy] = useState(false);
  const screen = kind === "screen";

  async function grant() {
    setBusy(true);
    try {
      await commands.grantConsent(kind);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="ae-consent" role="region" aria-labelledby={`${ids}-title`}>
      <Icon name={screen ? "screen" : "mic"} size={20} className="ae-consent__icon" />
      <div className="ae-consent__body">
        <h3 className="ae-consent__title" id={`${ids}-title`}>
          {t(screen ? "consent.screen.title" : "consent.mic.title")}
        </h3>
        <p className="ae-consent__text">{t(screen ? "consent.screen.body" : "consent.mic.body")}</p>
        <div className="ae-consent__actions">
          <Button variant="primary" size="sm" busy={busy} onClick={() => void grant()}>
            {t(screen ? "consent.screen.grant" : "consent.mic.grant")}
          </Button>
        </div>
      </div>
      <IconButton icon="close" size="sm" label={t("common.cancel")} onClick={commands.dismissConsentPrompt} />
    </section>
  );
}
