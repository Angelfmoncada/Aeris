import type { ReactNode } from "react";
import type { SettingsDoc, SettingsSection } from "../../../bridge/types";
import { NumberField, SelectField, type Option } from "../../../components/Form";
import { useI18n, type Translate } from "../../../i18n";
import type { Draft } from "./EngineSettings";
import { inRange, languageOptions, type Range } from "./model";

export function rangeError(t: Translate, value: number, range: Range): string | null {
  return inRange(value, range) ? null : t("settings.outOfRange", { min: range.min, max: range.max });
}

/** True when any of the numeric values is outside its range. */
export function anyOutOfRange(pairs: readonly (readonly [number, Range])[]): boolean {
  return pairs.some(([value, range]) => !inRange(value, range));
}

type NumericKey<S extends SettingsSection> = {
  [K in keyof SettingsDoc[S]]: SettingsDoc[S][K] extends number ? K : never;
}[keyof SettingsDoc[S]];

interface DraftNumberProps<S extends SettingsSection> {
  draft: Draft;
  section: S;
  field: NumericKey<S>;
  range: Range;
  label: string;
  hint?: string | undefined;
}

/** Numeric setting bound to the draft, with the engine's range. */
export function DraftNumber<S extends SettingsSection>({ draft, section, field, range, label, hint }: DraftNumberProps<S>) {
  const { t } = useI18n();
  const value = draft.draft[section][field] as unknown as number;
  return (
    <NumberField
      label={label}
      hint={hint}
      value={value}
      min={range.min}
      max={range.max}
      step={range.integer ? 1 : 0.1}
      error={rangeError(t, value, range)}
      onChange={(next) => draft.set(section, field, next as SettingsDoc[S][NumericKey<S>])}
    />
  );
}

interface LanguageSelectProps {
  label: string;
  value: string;
  onChange: (value: string) => void;
  hint?: string;
}

/** `auto`, Spanish or English; another stored tag is kept as an option. */
export function LanguageSelect({ label, value, onChange, hint }: LanguageSelectProps) {
  const { t } = useI18n();
  const options: Option<string>[] = languageOptions(value).map((code) => ({
    value: code,
    label: code === "auto" ? t("lang.auto") : code === "es" ? t("lang.es") : code === "en" ? t("lang.en") : code,
  }));
  return <SelectField label={label} value={value === "" ? "auto" : value} options={options} onChange={onChange} hint={hint} />;
}

/** A titled group of settings inside a page. */
export function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="ae-group">
      <h3 className="ae-group__title">{title}</h3>
      <div className="ae-group__body">{children}</div>
    </section>
  );
}
