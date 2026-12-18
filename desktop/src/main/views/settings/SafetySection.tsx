import { DEFAULT_HOTKEYS, type SettingsDoc, type SettingsSection } from "../../../bridge/types";
import { SwitchField } from "../../../components/Form";
import { Icon } from "../../../components/Icon";
import { useI18n } from "../../../i18n";
import { formatCombo } from "../../../lib/keycaps";
import { platformOf } from "../../../lib/platform";
import { useStore } from "../../../state/AppStore";
import { EngineGate, SaveBar, useDraft, useEngineSettings } from "./EngineSettings";
import { anyOutOfRange, DraftNumber } from "./fields";
import { RANGES } from "./model";

const SECTIONS: readonly SettingsSection[] = ["safety"];

function SafetyForm({ doc }: { doc: SettingsDoc }) {
  const { t } = useI18n();
  const { save } = useEngineSettings();
  const draft = useDraft(doc, SECTIONS);
  const safety = draft.draft.safety;
  const invalid = anyOutOfRange([[safety.rate_limit_per_sec, RANGES.safety.rate_limit_per_sec]]);
  return (
    <>
      <div className="ae-group__body">
        <SwitchField
          label={t("safety.confirm_medium_risk")}
          hint={t("safety.confirm_medium_risk.hint")}
          checked={safety.confirm_medium_risk}
          onChange={(value) => draft.set("safety", "confirm_medium_risk", value)}
        />
        <SwitchField
          label={t("safety.goal_alignment_check")}
          hint={t("safety.goal_alignment_check.hint")}
          checked={safety.goal_alignment_check}
          onChange={(value) => draft.set("safety", "goal_alignment_check", value)}
        />
        <SwitchField
          label={t("safety.allow_open_url")}
          hint={t("safety.allow_open_url.hint")}
          checked={safety.allow_open_url}
          onChange={(value) => draft.set("safety", "allow_open_url", value)}
        />
        <DraftNumber
          draft={draft}
          section="safety"
          field="rate_limit_per_sec"
          range={RANGES.safety.rate_limit_per_sec}
          label={t("safety.rate_limit_per_sec")}
        />
      </div>
      <SaveBar draft={draft} invalid={invalid} onSave={save} />
    </>
  );
}

export function SafetySection() {
  const { t } = useI18n();
  const { state } = useStore();
  const combo = state.desktop.config?.hotkeys.emergency_stop ?? DEFAULT_HOTKEYS.emergency_stop;
  return (
    <>
      <div className="ae-callout">
        <Icon name="shield" size={20} />
        <div>
          <p className="ae-callout__title">{t("safety.emergency.title")}</p>
          <p className="ae-callout__text">
            {t("safety.emergency.body", { combo: formatCombo(combo, platformOf(state.desktop.info), t) })}
          </p>
        </div>
      </div>
      <EngineGate>{(doc) => <SafetyForm doc={doc} />}</EngineGate>
    </>
  );
}
