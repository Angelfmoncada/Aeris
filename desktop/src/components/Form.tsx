import { useId, type ReactNode } from "react";

interface FieldShellProps {
  id: string;
  label: string;
  hint?: string | undefined;
  error?: string | null | undefined;
  children: ReactNode;
  inline?: boolean;
}

/** Label, control, hint and error, wired together for assistive technologies. */
function FieldShell({ id, label, hint, error, children, inline = false }: FieldShellProps) {
  return (
    <div className={inline ? "ae-field ae-field--inline" : "ae-field"}>
      <label className="ae-field__label" htmlFor={id}>
        {label}
      </label>
      <div className="ae-field__control">{children}</div>
      {hint ? (
        <p className="ae-field__hint" id={`${id}-hint`}>
          {hint}
        </p>
      ) : null}
      {error ? (
        <p className="ae-field__error" id={`${id}-error`} role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}

function describedBy(id: string, hint?: string, error?: string | null): string | undefined {
  const ids = [hint ? `${id}-hint` : "", error ? `${id}-error` : ""].filter(Boolean);
  return ids.length > 0 ? ids.join(" ") : undefined;
}

interface TextFieldProps {
  label: string;
  value: string;
  onChange: (value: string) => void;
  hint?: string | undefined;
  error?: string | null | undefined;
  placeholder?: string;
  maxLength?: number;
  disabled?: boolean;
  type?: "text" | "url" | "password";
  autoComplete?: string;
}

export function TextField({
  label,
  value,
  onChange,
  hint,
  error,
  placeholder,
  maxLength,
  disabled,
  type = "text",
  autoComplete = "off",
}: TextFieldProps) {
  const id = useId();
  return (
    <FieldShell id={id} label={label} hint={hint} error={error}>
      <input
        id={id}
        className="ae-input"
        type={type}
        value={value}
        placeholder={placeholder}
        maxLength={maxLength}
        disabled={disabled}
        autoComplete={autoComplete}
        spellCheck={false}
        aria-invalid={error ? true : undefined}
        aria-describedby={describedBy(id, hint, error)}
        onChange={(event) => onChange(event.target.value)}
      />
    </FieldShell>
  );
}

interface NumberFieldProps {
  label: string;
  value: number;
  onChange: (value: number) => void;
  min: number;
  max: number;
  step?: number;
  hint?: string | undefined;
  error?: string | null | undefined;
  disabled?: boolean;
}

export function NumberField({ label, value, onChange, min, max, step = 1, hint, error, disabled }: NumberFieldProps) {
  const id = useId();
  return (
    <FieldShell id={id} label={label} hint={hint} error={error} inline>
      <input
        id={id}
        className="ae-input ae-input--number tabular"
        type="number"
        inputMode="decimal"
        value={Number.isFinite(value) ? value : ""}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        aria-invalid={error ? true : undefined}
        aria-describedby={describedBy(id, hint, error)}
        onChange={(event) => onChange(event.target.value === "" ? Number.NaN : Number(event.target.value))}
      />
    </FieldShell>
  );
}

export interface Option<T extends string> {
  value: T;
  label: string;
  disabled?: boolean;
}

interface SelectFieldProps<T extends string> {
  label: string;
  value: T;
  options: readonly Option<T>[];
  onChange: (value: T) => void;
  hint?: string | undefined;
  error?: string | null | undefined;
  disabled?: boolean;
  onBlur?: () => void;
}

export function SelectField<T extends string>({
  label,
  value,
  options,
  onChange,
  hint,
  error,
  disabled,
  onBlur,
}: SelectFieldProps<T>) {
  const id = useId();
  return (
    <FieldShell id={id} label={label} hint={hint} error={error}>
      <select
        id={id}
        className="ae-input ae-select"
        value={value}
        disabled={disabled}
        aria-describedby={describedBy(id, hint, error)}
        onChange={(event) => {
          const chosen = options.find((option) => option.value === event.target.value);
          if (chosen) onChange(chosen.value);
        }}
        onBlur={onBlur}
      >
        {options.map((option) => (
          <option key={option.value} value={option.value} disabled={option.disabled}>
            {option.label}
          </option>
        ))}
      </select>
    </FieldShell>
  );
}

interface SwitchFieldProps {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  hint?: string | undefined;
  disabled?: boolean;
}

/** On/off setting: the whole row is the switch's label. */
export function SwitchField({ label, checked, onChange, hint, disabled }: SwitchFieldProps) {
  const id = useId();
  return (
    <div className="ae-switchrow">
      <div className="ae-switchrow__text">
        <label className="ae-field__label" htmlFor={id}>
          {label}
        </label>
        {hint ? (
          <p className="ae-field__hint" id={`${id}-hint`}>
            {hint}
          </p>
        ) : null}
      </div>
      <button
        id={id}
        type="button"
        role="switch"
        className="ae-switch"
        aria-checked={checked}
        aria-describedby={hint ? `${id}-hint` : undefined}
        disabled={disabled}
        onClick={() => onChange(!checked)}
      >
        <span className="ae-switch__thumb" />
      </button>
    </div>
  );
}

interface CheckboxProps {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
}

export function Checkbox({ label, checked, onChange, disabled }: CheckboxProps) {
  const id = useId();
  return (
    <div className="ae-check">
      <input
        id={id}
        type="checkbox"
        className="ae-check__box"
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
      />
      <label htmlFor={id}>{label}</label>
    </div>
  );
}

interface ChoiceListProps<T extends string> {
  legend: string;
  value: T;
  options: readonly (Option<T> & { description?: string })[];
  onChange: (value: T) => void;
  name: string;
}

/** Radio choices with descriptions (theme, language, capture target, …). */
export function ChoiceList<T extends string>({ legend, value, options, onChange, name }: ChoiceListProps<T>) {
  return (
    <fieldset className="ae-choices">
      <legend className="ae-field__label">{legend}</legend>
      {options.map((option) => {
        const id = `${name}-${option.value}`;
        return (
          <div className="ae-choice" key={option.value} data-checked={option.value === value || undefined}>
            <input
              id={id}
              type="radio"
              name={name}
              className="ae-choice__radio"
              value={option.value}
              checked={option.value === value}
              disabled={option.disabled}
              onChange={() => onChange(option.value)}
            />
            <label htmlFor={id} className="ae-choice__label">
              <span className="ae-choice__title">{option.label}</span>
              {option.description ? <span className="ae-choice__desc">{option.description}</span> : null}
            </label>
          </div>
        );
      })}
    </fieldset>
  );
}
