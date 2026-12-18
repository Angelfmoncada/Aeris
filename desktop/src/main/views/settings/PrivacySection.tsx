import { useId, useState, type FormEvent } from "react";
import type { SettingsDoc, SettingsSection } from "../../../bridge/types";
import { Button, IconButton } from "../../../components/Button";
import { SwitchField } from "../../../components/Form";
import { useI18n } from "../../../i18n";
import { useStore } from "../../../state/AppStore";
import { EngineGate, SaveBar, useDraft, useEngineSettings } from "./EngineSettings";
import { anyOutOfRange, DraftNumber, Group } from "./fields";
import { normalizeApps, RANGES } from "./model";
import { OsPermissionsBlock } from "./OsPermissions";

const SECTIONS: readonly SettingsSection[] = ["privacy"];

/** Screen and microphone consent, each granted or revoked on its own (stored by the shell). */
export function ConsentToggles() {
  const { t } = useI18n();
  const { state, commands } = useStore();
  const consent = state.host?.consent;
  const [busy, setBusy] = useState(false);

  async function change(screen: boolean, microphone: boolean) {
    setBusy(true);
    try {
      await commands.setConsent(screen, microphone);
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <SwitchField
        label={t("privacy.screen")}
        hint={t("privacy.screen.hint")}
        checked={consent?.screen === true}
        disabled={!consent || busy}
        onChange={(value) => void change(value, consent?.microphone === true)}
      />
      <SwitchField
        label={t("privacy.mic")}
        hint={t("privacy.mic.hint")}
        checked={consent?.microphone === true}
        disabled={!consent || busy}
        onChange={(value) => void change(consent?.screen === true, value)}
      />
    </>
  );
}

function ExcludedApps({ apps, onChange }: { apps: readonly string[]; onChange: (apps: string[]) => void }) {
  const { t } = useI18n();
  const ids = useId();
  const [entry, setEntry] = useState("");

  function add(event: FormEvent) {
    event.preventDefault();
    const name = entry.trim().toLowerCase();
    if (name === "") return;
    onChange(normalizeApps([...apps, name]));
    setEntry("");
  }

  return (
    <div className="ae-apps">
      <p className="ae-field__hint">{t("privacy.excluded.hint")}</p>
      {apps.length === 0 ? (
        <p className="ae-muted">{t("privacy.excluded.empty")}</p>
      ) : (
        <ul className="ae-apps__list">
          {apps.map((app) => (
            <li key={app} className="ae-apps__item">
              <span>{app}</span>
              <IconButton
                icon="close"
                size="sm"
                label={`${t("common.remove")}: ${app}`}
                onClick={() => onChange(apps.filter((item) => item !== app))}
              />
            </li>
          ))}
        </ul>
      )}
      <form className="ae-apps__add" onSubmit={add}>
        <label className="visually-hidden" htmlFor={`${ids}-app`}>
          {t("privacy.excluded.add")}
        </label>
        <input
          id={`${ids}-app`}
          className="ae-input"
          value={entry}
          maxLength={260}
          spellCheck={false}
          autoComplete="off"
          placeholder={t("privacy.excluded.placeholder")}
          onChange={(event) => setEntry(event.target.value)}
        />
        <Button type="submit" size="sm" icon="plus" disabled={entry.trim() === ""}>
          {t("privacy.excluded.add")}
        </Button>
      </form>
    </div>
  );
}

function PrivacyForm({ doc }: { doc: SettingsDoc }) {
  const { t } = useI18n();
  const { save } = useEngineSettings();
  const draft = useDraft(doc, SECTIONS);
  const privacy = draft.draft.privacy;
  const invalid = anyOutOfRange([[privacy.history_days, RANGES.privacy.history_days]]);
  return (
    <>
      <Group title={t("privacy.group.apps")}>
        <ExcludedApps apps={privacy.excluded_apps} onChange={(apps) => draft.set("privacy", "excluded_apps", apps)} />
      </Group>
      <Group title={t("privacy.group.history")}>
        <SwitchField
          label={t("privacy.store_history")}
          checked={privacy.store_history}
          onChange={(value) => draft.set("privacy", "store_history", value)}
        />
        <DraftNumber
          draft={draft}
          section="privacy"
          field="history_days"
          range={RANGES.privacy.history_days}
          label={t("privacy.history_days")}
          hint={t("privacy.history_days.hint")}
        />
      </Group>
      <Group title={t("privacy.group.mcp")}>
        <SwitchField
          label={t("privacy.mcp_allow_capture")}
          hint={t("privacy.mcp_allow_capture.hint")}
          checked={privacy.mcp_allow_capture}
          onChange={(value) => draft.set("privacy", "mcp_allow_capture", value)}
        />
        <SwitchField
          label={t("privacy.mcp_allow_actions")}
          hint={t("privacy.mcp_allow_actions.hint")}
          checked={privacy.mcp_allow_actions}
          onChange={(value) => draft.set("privacy", "mcp_allow_actions", value)}
        />
      </Group>
      <SaveBar draft={draft} invalid={invalid} onSave={save} />
    </>
  );
}

export function PrivacySection() {
  const { t } = useI18n();
  return (
    <>
      <Group title={t("privacy.group.permissions")}>
        <ConsentToggles />
      </Group>
      <OsPermissionsBlock />
      <EngineGate>{(doc) => <PrivacyForm doc={doc} />}</EngineGate>
    </>
  );
}
