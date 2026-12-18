import { MODES, type Mode, type SettingsDoc, type SettingsSection } from "../../../bridge/types";
import { SelectField, SwitchField } from "../../../components/Form";
import { useI18n } from "../../../i18n";
import { useStore } from "../../../state/AppStore";
import { EngineGate, SaveBar, useDraft, useEngineSettings } from "./EngineSettings";
import { anyOutOfRange, DraftNumber, Group, LanguageSelect } from "./fields";
import { RANGES } from "./model";

const SECTIONS: readonly SettingsSection[] = ["agent", "server"];

function DesktopModeField() {
  const { t } = useI18n();
  const { state, commands } = useStore();
  const value = state.desktop.config?.default_mode ?? "background";
  return (
    <SelectField<Mode>
      label={t("agent.desktopMode")}
      hint={t("agent.desktopMode.hint")}
      value={value}
      options={MODES.map((mode) => ({ value: mode, label: t(`mode.${mode}`) }))}
      disabled={!state.desktop.config}
      onChange={(mode) => void commands.updateDesktopConfig({ default_mode: mode })}
    />
  );
}

function AgentForm({ doc }: { doc: SettingsDoc }) {
  const { t } = useI18n();
  const { save } = useEngineSettings();
  const draft = useDraft(doc, SECTIONS);
  const agent = draft.draft.agent;
  const invalid =
    agent.language.length > 16 ||
    anyOutOfRange([
      [agent.max_steps, RANGES.agent.max_steps],
      [agent.max_seconds, RANGES.agent.max_seconds],
      [agent.max_actions_per_turn, RANGES.agent.max_actions_per_turn],
      [agent.max_no_progress, RANGES.agent.max_no_progress],
      [agent.max_retries_per_step, RANGES.agent.max_retries_per_step],
      [agent.settle_timeout_ms, RANGES.agent.settle_timeout_ms],
      [draft.draft.server.port, RANGES.server.port],
    ]);

  return (
    <>
      <Group title={t("agent.group.modes")}>
        <DesktopModeField />
        <SelectField<Mode>
          label={t("agent.default_mode")}
          hint={t("agent.default_mode.hint")}
          value={agent.default_mode}
          options={MODES.map((mode) => ({ value: mode, label: t(`mode.${mode}`) }))}
          onChange={(mode) => draft.set("agent", "default_mode", mode)}
        />
        <LanguageSelect
          label={t("agent.language")}
          value={agent.language}
          onChange={(language) => draft.set("agent", "language", language)}
        />
      </Group>
      <Group title={t("agent.group.limits")}>
        <DraftNumber draft={draft} section="agent" field="max_steps" range={RANGES.agent.max_steps} label={t("agent.max_steps")} />
        <DraftNumber draft={draft} section="agent" field="max_seconds" range={RANGES.agent.max_seconds} label={t("agent.max_seconds")} />
        <DraftNumber
          draft={draft}
          section="agent"
          field="max_actions_per_turn"
          range={RANGES.agent.max_actions_per_turn}
          label={t("agent.max_actions_per_turn")}
        />
        <DraftNumber
          draft={draft}
          section="agent"
          field="max_no_progress"
          range={RANGES.agent.max_no_progress}
          label={t("agent.max_no_progress")}
        />
        <DraftNumber
          draft={draft}
          section="agent"
          field="max_retries_per_step"
          range={RANGES.agent.max_retries_per_step}
          label={t("agent.max_retries_per_step")}
        />
      </Group>
      <Group title={t("agent.group.behavior")}>
        <SwitchField
          label={t("agent.instant_commands")}
          hint={t("agent.instant_commands.hint")}
          checked={agent.instant_commands}
          onChange={(value) => draft.set("agent", "instant_commands", value)}
        />
        <SwitchField
          label={t("agent.verify_with_model")}
          hint={t("agent.verify_with_model.hint")}
          checked={agent.verify_with_model}
          onChange={(value) => draft.set("agent", "verify_with_model", value)}
        />
        <DraftNumber
          draft={draft}
          section="agent"
          field="settle_timeout_ms"
          range={RANGES.agent.settle_timeout_ms}
          label={t("agent.settle_timeout_ms")}
          hint={t("agent.settle_timeout_ms.hint")}
        />
      </Group>
      <Group title={t("agent.group.advanced")}>
        <DraftNumber
          draft={draft}
          section="server"
          field="port"
          range={RANGES.server.port}
          label={t("server.port")}
          hint={t("server.port.hint")}
        />
      </Group>
      <SaveBar draft={draft} invalid={invalid} onSave={save} />
    </>
  );
}

export function AgentSection() {
  return <EngineGate>{(doc) => <AgentForm doc={doc} />}</EngineGate>;
}
