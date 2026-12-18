import { useState } from "react";
import { InterruptBanner } from "../../../components/Banners";
import { Button } from "../../../components/Button";
import { ConsentCard } from "../../../components/ConsentCard";
import { Orb } from "../../../components/Orb";
import { useI18n, type MessageKey } from "../../../i18n";
import { useStore } from "../../../state/AppStore";
import { Composer } from "./Composer";
import { Feed } from "./Feed";

const EXAMPLES: readonly MessageKey[] = ["conv.example.1", "conv.example.2", "conv.example.3"];

function EmptyState({ onPick }: { onPick: (text: string) => void }) {
  const { t } = useI18n();
  const { state } = useStore();
  return (
    <div className="ae-empty">
      <Orb state={state.agent.state} size="lg" />
      <h2 className="ae-empty__title">{t("conv.empty.title")}</h2>
      <p className="ae-empty__body">{t("conv.empty.body")}</p>
      <div className="ae-empty__examples">
        <p className="ae-empty__label">{t("conv.examples.label")}</p>
        <ul>
          {EXAMPLES.map((key) => (
            <li key={key}>
              <button type="button" className="ae-example" onClick={() => onPick(t(key))}>
                {t(key)}
              </button>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

export function ConversationView() {
  const { t } = useI18n();
  const { state, ui, commands, connected } = useStore();
  const [draft, setDraft] = useState("");
  const [screenNoteHidden, setScreenNoteHidden] = useState(false);
  const empty = state.conversation.entries.length === 0;
  // Without screen consent no task can run: the main window keeps offering it (requests from the
  // floating assistant end here too, since only this window may grant permissions).
  const screenMissing = state.host !== null && !state.host.consent.screen;
  const consent = ui.consentPrompt ?? (screenMissing && !screenNoteHidden ? "screen" : null);
  const dismissConsent = () => {
    commands.dismissConsentPrompt();
    setScreenNoteHidden(true);
  };

  return (
    <section className="ae-view ae-conversation" aria-labelledby="conv-title">
      <header className="ae-view__head">
        <h1 className="ae-view__title" id="conv-title">
          {t("conv.title")}
        </h1>
        <div className="ae-view__tools">
          <Button
            size="sm"
            variant="ghost"
            icon="eye"
            busy={ui.describing}
            disabled={!connected}
            onClick={() => void commands.describeScreen()}
          >
            {ui.describing ? t("conv.describing") : t("conv.describe")}
          </Button>
          {empty ? null : (
            <Button size="sm" variant="ghost" icon="trash" onClick={commands.clearConversation}>
              {t("conv.clear")}
            </Button>
          )}
        </div>
      </header>
      <InterruptBanner />
      {empty ? <EmptyState onPick={setDraft} /> : <Feed />}
      {consent ? <ConsentCard kind={consent} onDismiss={dismissConsent} /> : null}
      <Composer draft={draft} onDraftChange={setDraft} />
    </section>
  );
}
