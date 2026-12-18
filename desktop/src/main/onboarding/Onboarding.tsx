import { useEffect, useRef, useState, type ReactNode } from "react";
import { DEFAULT_HOTKEYS } from "../../bridge/types";
import { Button } from "../../components/Button";
import { Orb } from "../../components/Orb";
import { useI18n, type MessageKey } from "../../i18n";
import { formatCombo } from "../../lib/keycaps";
import { platformOf } from "../../lib/platform";
import { useStore } from "../../state/AppStore";
import { EngineSettingsProvider } from "../views/settings/EngineSettings";
import { HotkeysStep, ModelStep, ModesStep, PrivacyStep, VoiceStep } from "./steps";

type StepId = "welcome" | "privacy" | "model" | "voice" | "hotkeys" | "modes" | "done";

interface Step {
  id: StepId;
  title: MessageKey;
  body: MessageKey;
  /** Steps that can be left for later in Settings. */
  optional: boolean;
  content?: () => ReactNode;
}

const STEPS: readonly Step[] = [
  { id: "welcome", title: "onb.welcome.title", body: "onb.welcome.body", optional: false },
  { id: "privacy", title: "onb.privacy.title", body: "onb.privacy.body", optional: false, content: () => <PrivacyStep /> },
  { id: "model", title: "onb.model.title", body: "onb.model.body", optional: true, content: () => <ModelStep /> },
  { id: "voice", title: "onb.voice.title", body: "onb.voice.body", optional: true, content: () => <VoiceStep /> },
  { id: "hotkeys", title: "onb.hotkeys.title", body: "onb.hotkeys.body", optional: true, content: () => <HotkeysStep /> },
  { id: "modes", title: "onb.modes.title", body: "onb.modes.body", optional: false, content: () => <ModesStep /> },
  { id: "done", title: "onb.done.title", body: "onb.done.body", optional: false },
];

/** First run: privacy and explicit consent first, then the model, voice, shortcuts and modes. */
export function Onboarding() {
  const { t } = useI18n();
  const { state, commands } = useStore();
  const [index, setIndex] = useState(0);
  const [finishing, setFinishing] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const step = STEPS[index] ?? STEPS[0];
  const combo = state.desktop.config?.hotkeys.emergency_stop ?? DEFAULT_HOTKEYS.emergency_stop;

  useEffect(() => {
    heading.current?.focus();
  }, [index]);

  if (!step) return null;
  const last = index === STEPS.length - 1;

  async function finish() {
    setFinishing(true);
    try {
      await commands.updateDesktopConfig({ onboarding_done: true });
    } finally {
      setFinishing(false);
    }
  }

  return (
    <EngineSettingsProvider>
      <main className="ae-onb" aria-labelledby="onb-title">
        <div className="ae-onb__aside" aria-hidden="true">
          <Orb state={step.id === "done" ? "speaking" : "idle"} size="lg" />
        </div>
        <div className="ae-onb__panel">
          <p className="ae-onb__progress tabular">{t("onb.progress", { current: index + 1, total: STEPS.length })}</p>
          <ol className="ae-onb__dots" aria-hidden="true">
            {STEPS.map((item, i) => (
              <li key={item.id} data-state={i < index ? "done" : i === index ? "current" : "todo"} />
            ))}
          </ol>
          <h1 className="ae-onb__title" id="onb-title" ref={heading} tabIndex={-1}>
            {t(step.title)}
          </h1>
          <p className="ae-onb__body">
            {t(step.body, { combo: formatCombo(combo, platformOf(state.desktop.info), t) })}
          </p>
          {step.content ? <div className="ae-onb__content">{step.content()}</div> : null}
          <div className="ae-onb__nav">
            {index > 0 && !last ? (
              <Button variant="ghost" onClick={() => setIndex(index - 1)}>
                {t("common.back")}
              </Button>
            ) : null}
            <div className="ae-onb__spacer" />
            {step.optional ? (
              <Button variant="ghost" onClick={() => setIndex(index + 1)}>
                {t("common.skip")}
              </Button>
            ) : null}
            {last ? (
              <Button variant="primary" size="lg" busy={finishing} onClick={() => void finish()}>
                {t("onb.done.finish")}
              </Button>
            ) : (
              <Button variant="primary" size="lg" onClick={() => setIndex(index + 1)}>
                {index === 0 ? t("onb.welcome.start") : t("common.continue")}
              </Button>
            )}
          </div>
        </div>
      </main>
    </EngineSettingsProvider>
  );
}
