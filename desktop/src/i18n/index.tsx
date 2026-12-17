import { createContext, useContext, useMemo, type ReactNode } from "react";
import type { LanguagePreference } from "../bridge/types";
import { en } from "./en";
import { es, type MessageKey } from "./es";

export type Language = "es" | "en";
export type { MessageKey };

export const DICTIONARIES: Readonly<Record<Language, Readonly<Record<MessageKey, string>>>> = { es, en };

export type Vars = Readonly<Record<string, string | number>>;
export type Translate = (key: MessageKey, vars?: Vars) => string;

/** `auto` follows the system language: Spanish for any `es-*` locale, English otherwise. */
export function resolveLanguage(preference: LanguagePreference, systemLanguage: string | undefined): Language {
  if (preference === "es" || preference === "en") return preference;
  return systemLanguage?.toLowerCase().startsWith("es") ? "es" : "en";
}

/** Replaces `{name}` placeholders; unknown placeholders are left untouched. */
export function interpolate(template: string, vars?: Vars): string {
  if (!vars) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) => {
    const value = vars[name];
    return value === undefined ? match : String(value);
  });
}

/** True when `key` names an interface string (used for codes that come from the host). */
export function hasKey(key: string): key is MessageKey {
  return Object.prototype.hasOwnProperty.call(es, key);
}

export function createTranslator(language: Language): Translate {
  const dictionary = DICTIONARIES[language];
  return (key, vars) => interpolate(dictionary[key], vars);
}

/** Placeholder names used by a template, sorted (used to check that dictionaries agree). */
export function placeholdersOf(template: string): string[] {
  return [...template.matchAll(/\{(\w+)\}/g)].map((m) => m[1] ?? "").sort();
}

/** Locale tag for `Intl` formatters. */
export function localeOf(language: Language): string {
  return language === "es" ? "es" : "en";
}

interface I18nValue {
  language: Language;
  t: Translate;
}

const I18nContext = createContext<I18nValue>({ language: "es", t: createTranslator("es") });

export function I18nProvider({ language, children }: { language: Language; children: ReactNode }) {
  const value = useMemo<I18nValue>(() => ({ language, t: createTranslator(language) }), [language]);
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nValue {
  return useContext(I18nContext);
}

export function useT(): Translate {
  return useContext(I18nContext).t;
}

export function systemLanguage(): string | undefined {
  return typeof navigator === "undefined" ? undefined : navigator.language;
}
