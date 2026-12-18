import { useId, useState } from "react";
import type { ProviderSettings, SettingsDoc, SettingsSection } from "../../../bridge/types";
import { Button } from "../../../components/Button";
import { SwitchField, TextField, type Option } from "../../../components/Form";
import { useI18n, type MessageKey } from "../../../i18n";
import { describeError } from "../../../lib/errors";
import { useStore } from "../../../state/AppStore";
import { EngineGate, SaveBar, useDraft, useEngineSettings } from "./EngineSettings";
import { anyOutOfRange, DraftNumber, Group } from "./fields";
import { isVendor, joinSpec, RANGES, specProblem, splitSpec, VENDORS } from "./model";

const SECTIONS: readonly SettingsSection[] = ["models", "agent", "providers"];

const SPEC_ERRORS: Readonly<Record<"required" | "invalid" | "too_long", MessageKey>> = {
  required: "settings.required",
  invalid: "error.invalid_params",
  too_long: "settings.tooLong",
};

interface SpecFieldProps {
  label: string;
  hint: string;
  value: string;
  allowEmpty: boolean;
  onChange: (spec: string) => void;
}

/** A "provider:model" setting: provider list plus a model name, with the provider's catalogue. */
export function SpecField({ label, hint, value, allowEmpty, onChange }: SpecFieldProps) {
  const { t } = useI18n();
  const { bridge } = useStore();
  const ids = useId();
  const { vendor, model } = splitSpec(value);
  const [models, setModels] = useState<string[]>([]);
  const [status, setStatus] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const problem = specProblem(value, allowEmpty);
  const usesMain = allowEmpty && value === "";

  const vendorOptions: Option<string>[] = [
    ...(allowEmpty ? [{ value: "", label: t("models.useMain") }] : []),
    ...VENDORS.map((name) => ({ value: name, label: t(`provider.${name}`) })),
    ...(vendor !== "" && !isVendor(vendor) ? [{ value: vendor, label: t("models.otherProvider", { provider: vendor }) }] : []),
  ];

  async function loadModels() {
    if (!vendor) return;
    setLoading(true);
    try {
      const result = await bridge.engineCall("models.list", { provider: vendor });
      const found = Array.isArray(result?.models)
        ? result.models.flatMap((item) => (typeof item?.id === "string" ? [item.id] : [])).slice(0, 500)
        : [];
      setModels(found);
      setStatus(t("models.loaded", { count: found.length }));
    } catch (error: unknown) {
      setModels([]);
      setStatus(describeError(t, error));
    } finally {
      setLoading(false);
    }
  }

  return (
    <fieldset className="ae-spec">
      <legend className="ae-field__label">{label}</legend>
      <p className="ae-field__hint">{hint}</p>
      <div className="ae-spec__row">
        <label className="visually-hidden" htmlFor={`${ids}-vendor`}>
          {t("models.provider")}
        </label>
        <select
          id={`${ids}-vendor`}
          className="ae-input ae-select"
          value={usesMain ? "" : vendor}
          onChange={(event) => {
            setModels([]);
            setStatus(null);
            onChange(event.target.value === "" ? "" : joinSpec(event.target.value, model));
          }}
        >
          {vendorOptions.map((option) => (
            <option key={option.value || "main"} value={option.value}>
              {option.label}
            </option>
          ))}
        </select>
        {usesMain ? null : (
          <>
            <label className="visually-hidden" htmlFor={`${ids}-model`}>
              {t("models.model")}
            </label>
            <input
              id={`${ids}-model`}
              className="ae-input"
              list={`${ids}-models`}
              value={model}
              maxLength={190}
              spellCheck={false}
              autoComplete="off"
              placeholder={t("models.model")}
              aria-invalid={problem ? true : undefined}
              onChange={(event) => onChange(joinSpec(vendor, event.target.value))}
            />
            <datalist id={`${ids}-models`}>
              {models.map((id) => (
                <option key={id} value={id} />
              ))}
            </datalist>
            <Button size="sm" variant="ghost" busy={loading} disabled={!vendor} onClick={() => void loadModels()}>
              {t("models.loadModels")}
            </Button>
          </>
        )}
      </div>
      {problem ? (
        <p className="ae-field__error" role="alert">
          {t(SPEC_ERRORS[problem], { max: 200, message: value })}
        </p>
      ) : null}
      {status ? (
        <p className="ae-field__hint" aria-live="polite">
          {status}
        </p>
      ) : null}
    </fieldset>
  );
}

const PROVIDER_FIELDS: readonly (keyof ProviderSettings)[] = [
  "anthropic_base",
  "openai_base",
  "gemini_base",
  "openrouter_base",
  "ollama_base",
  "lmstudio_base",
  "compatible_base",
];

function ModelsForm({ doc }: { doc: SettingsDoc }) {
  const { t } = useI18n();
  const { save } = useEngineSettings();
  const draft = useDraft(doc, SECTIONS);
  const { models, agent, providers } = draft.draft;
  const invalid =
    specProblem(models.planner, false) !== null ||
    specProblem(models.decision, false) !== null ||
    specProblem(models.vision, true) !== null ||
    anyOutOfRange([
      [models.temperature, RANGES.models.temperature],
      [models.max_tokens, RANGES.models.max_tokens],
      [models.request_timeout_s, RANGES.models.request_timeout_s],
      [agent.max_image_edge, RANGES.agent.max_image_edge],
      [agent.image_quality, RANGES.agent.image_quality],
      [agent.elements_max, RANGES.agent.elements_max],
    ]);

  return (
    <>
      <Group title={t("models.group.models")}>
        <SpecField
          label={t("models.planner")}
          hint={t("models.planner.hint")}
          value={models.planner}
          allowEmpty={false}
          onChange={(spec) => draft.set("models", "planner", spec)}
        />
        <SpecField
          label={t("models.decision")}
          hint={t("models.decision.hint")}
          value={models.decision}
          allowEmpty={false}
          onChange={(spec) => draft.set("models", "decision", spec)}
        />
        <SpecField
          label={t("models.vision")}
          hint={t("models.vision.hint")}
          value={models.vision}
          allowEmpty
          onChange={(spec) => draft.set("models", "vision", spec)}
        />
      </Group>
      <Group title={t("models.group.generation")}>
        <DraftNumber
          draft={draft}
          section="models"
          field="temperature"
          range={RANGES.models.temperature}
          label={t("models.temperature")}
          hint={t("models.temperature.hint")}
        />
        <DraftNumber draft={draft} section="models" field="max_tokens" range={RANGES.models.max_tokens} label={t("models.max_tokens")} />
        <DraftNumber
          draft={draft}
          section="models"
          field="request_timeout_s"
          range={RANGES.models.request_timeout_s}
          label={t("models.request_timeout_s")}
        />
      </Group>
      <Group title={t("models.group.vision")}>
        <SwitchField
          label={t("agent.screenshots_to_model")}
          hint={t("agent.screenshots_to_model.hint")}
          checked={agent.screenshots_to_model}
          onChange={(value) => draft.set("agent", "screenshots_to_model", value)}
        />
        <DraftNumber draft={draft} section="agent" field="max_image_edge" range={RANGES.agent.max_image_edge} label={t("agent.max_image_edge")} />
        <DraftNumber draft={draft} section="agent" field="image_quality" range={RANGES.agent.image_quality} label={t("agent.image_quality")} />
        <DraftNumber draft={draft} section="agent" field="elements_max" range={RANGES.agent.elements_max} label={t("agent.elements_max")} />
      </Group>
      <Group title={t("models.group.providers")}>
        {PROVIDER_FIELDS.map((field) => (
          <TextField
            key={field}
            label={t(`providers.${field}`)}
            type="url"
            value={providers[field]}
            maxLength={500}
            onChange={(value) => draft.set("providers", field, value)}
          />
        ))}
        <TextField
          label={t("providers.ollama_keep_alive")}
          hint={t("providers.ollama_keep_alive.hint")}
          value={providers.ollama_keep_alive}
          maxLength={16}
          onChange={(value) => draft.set("providers", "ollama_keep_alive", value)}
        />
      </Group>
      <SaveBar draft={draft} invalid={invalid} onSave={save} />
    </>
  );
}

export function ModelsSection() {
  return <EngineGate>{(doc) => <ModelsForm doc={doc} />}</EngineGate>;
}
