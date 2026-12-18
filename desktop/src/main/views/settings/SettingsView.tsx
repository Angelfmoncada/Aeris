import { useState, type ComponentType } from "react";
import { useI18n } from "../../../i18n";
import { AboutSection } from "./AboutSection";
import { AgentSection } from "./AgentSection";
import { AppearanceSection, DisplaySection, HotkeysSection } from "./DesktopSections";
import { EngineSettingsProvider } from "./EngineSettings";
import { KeysSection } from "./KeysSection";
import { ModelsSection } from "./ModelsSection";
import { PrivacySection } from "./PrivacySection";
import { SafetySection } from "./SafetySection";
import { VoiceSection } from "./VoiceSection";

type SectionId =
  | "agent"
  | "models"
  | "keys"
  | "voice"
  | "privacy"
  | "safety"
  | "hotkeys"
  | "display"
  | "appearance"
  | "about";

const SECTIONS: readonly { id: SectionId; Component: ComponentType }[] = [
  { id: "agent", Component: AgentSection },
  { id: "models", Component: ModelsSection },
  { id: "keys", Component: KeysSection },
  { id: "voice", Component: VoiceSection },
  { id: "privacy", Component: PrivacySection },
  { id: "safety", Component: SafetySection },
  { id: "hotkeys", Component: HotkeysSection },
  { id: "display", Component: DisplaySection },
  { id: "appearance", Component: AppearanceSection },
  { id: "about", Component: AboutSection },
];

export function SettingsView() {
  const { t } = useI18n();
  const [current, setCurrent] = useState<SectionId>("agent");
  const section = SECTIONS.find((item) => item.id === current) ?? SECTIONS[0];
  if (!section) return null;
  const { Component } = section;

  return (
    <section className="ae-view ae-settings" aria-labelledby="settings-title">
      <header className="ae-view__head">
        <h1 className="ae-view__title" id="settings-title">
          {t("settings.title")}
        </h1>
      </header>
      <div className="ae-settings__body">
        <nav className="ae-subnav" aria-label={t("settings.sectionsLabel")}>
          <ul>
            {SECTIONS.map((item) => (
              <li key={item.id}>
                <button
                  type="button"
                  className="ae-subnav__item"
                  aria-current={item.id === current ? "page" : undefined}
                  onClick={() => setCurrent(item.id)}
                >
                  {t(`settings.section.${item.id}`)}
                </button>
              </li>
            ))}
          </ul>
        </nav>
        <EngineSettingsProvider>
          <div className="ae-settings__page" key={current}>
            <h2 className="ae-settings__heading">{t(`settings.section.${current}`)}</h2>
            <Component />
          </div>
        </EngineSettingsProvider>
      </div>
    </section>
  );
}
