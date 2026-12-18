/**
 * Pure helpers for the engine settings forms. Ranges and lengths mirror
 * engine/src/aeris_engine/config/settings.py so the form rejects what the engine would.
 */
import { isRecord } from "../../../bridge/guards";
import type { SecretName, SettingsDoc, SettingsPatch, SettingsSection } from "../../../bridge/types";

export const SECTIONS: readonly SettingsSection[] = [
  "agent",
  "models",
  "providers",
  "voice",
  "privacy",
  "safety",
  "server",
];

export interface Range {
  min: number;
  max: number;
  /** Integer fields reject decimals. */
  integer: boolean;
}

const int = (min: number, max: number): Range => ({ min, max, integer: true });
const real = (min: number, max: number): Range => ({ min, max, integer: false });

export const RANGES = {
  agent: {
    max_steps: int(1, 200),
    max_seconds: int(10, 3600),
    max_actions_per_turn: int(1, 20),
    max_no_progress: int(1, 20),
    max_retries_per_step: int(0, 5),
    max_image_edge: int(512, 2560),
    image_quality: int(40, 95),
    elements_max: int(20, 1500),
    settle_timeout_ms: int(200, 15000),
  },
  models: {
    temperature: real(0, 1.5),
    max_tokens: int(128, 16000),
    request_timeout_s: real(5, 600),
  },
  voice: { vad_hangover_ms: int(200, 3000) },
  privacy: { history_days: int(0, 3650) },
  safety: { rate_limit_per_sec: real(0.5, 50) },
  server: { port: int(0, 65535) },
} as const;

export const MAX_LENGTHS = {
  language: 16,
  spec: 200,
  stt_model: 100,
  tts_voice: 128,
  tts_model: 100,
  wake_word: 32,
  local_whisper_model: 64,
} as const;

export function inRange(value: number, range: Range): boolean {
  if (!Number.isFinite(value) || value < range.min || value > range.max) return false;
  return !range.integer || Number.isInteger(value);
}

/** The engine's settings document, accepted only when every section is present. */
export function parseSettingsDoc(value: unknown): SettingsDoc | null {
  if (!isRecord(value)) return null;
  for (const section of SECTIONS) {
    if (!isRecord(value[section])) return null;
  }
  return value as unknown as SettingsDoc;
}

function sameValue(a: unknown, b: unknown): boolean {
  if (Array.isArray(a) || Array.isArray(b)) return JSON.stringify(a) === JSON.stringify(b);
  return Object.is(a, b);
}

/** Fields of `sections` that differ between the saved document and the draft. */
export function diffDoc(saved: SettingsDoc, draft: SettingsDoc, sections: readonly SettingsSection[]): SettingsPatch {
  const patch: Record<string, Record<string, unknown>> = {};
  for (const section of sections) {
    const before = saved[section] as unknown as Record<string, unknown>;
    const after = draft[section] as unknown as Record<string, unknown>;
    const changed: Record<string, unknown> = {};
    for (const key of Object.keys(after)) {
      if (!sameValue(before[key], after[key])) changed[key] = after[key];
    }
    if (Object.keys(changed).length > 0) patch[section] = changed;
  }
  return patch as SettingsPatch;
}

export function isEmptyPatch(patch: SettingsPatch): boolean {
  return Object.keys(patch).length === 0;
}

// ---------------------------------------------------------------- model specs ("provider:model")

export type Vendor = "openai" | "anthropic" | "gemini" | "openrouter" | "ollama" | "lmstudio" | "compatible";

/** Providers offered in the interface (the engine's test vendor is not listed). */
export const VENDORS: readonly Vendor[] = [
  "anthropic",
  "openai",
  "gemini",
  "openrouter",
  "ollama",
  "lmstudio",
  "compatible",
];

/** Spellings the engine accepts for the same vendor. */
const ALIASES: Readonly<Record<string, string>> = {
  google: "gemini",
  openai_compatible: "compatible",
  lm_studio: "lmstudio",
  claude: "anthropic",
};

export const LOCAL_VENDORS: readonly Vendor[] = ["ollama", "lmstudio"];

/** Key each vendor needs (local servers need none). */
export const VENDOR_SECRET: Readonly<Record<Vendor, SecretName | null>> = {
  openai: "openai",
  anthropic: "anthropic",
  gemini: "gemini",
  openrouter: "openrouter",
  ollama: null,
  lmstudio: null,
  compatible: "openai_compatible",
};

export interface ModelSpec {
  /** Canonical vendor, or the raw vendor text when the interface does not know it. */
  vendor: string;
  model: string;
}

export function isVendor(value: string): value is Vendor {
  return (VENDORS as readonly string[]).includes(value);
}

export function splitSpec(spec: string): ModelSpec {
  const index = spec.indexOf(":");
  if (index < 0) return { vendor: "", model: spec.trim() };
  const raw = spec.slice(0, index).trim().toLowerCase();
  return { vendor: ALIASES[raw] ?? raw, model: spec.slice(index + 1).trim() };
}

export function joinSpec(vendor: string, model: string): string {
  const name = model.trim();
  return vendor === "" && name === "" ? "" : `${vendor}:${name}`;
}

/** Same rule as the engine: a known vendor followed by a model name. */
export function specProblem(spec: string, allowEmpty: boolean): "required" | "invalid" | "too_long" | null {
  if (spec === "") return allowEmpty ? null : "required";
  if (spec.length > MAX_LENGTHS.spec) return "too_long";
  const { vendor, model } = splitSpec(spec);
  if (model === "" || !(isVendor(vendor) || vendor === "mock")) return "invalid";
  return null;
}

/** Language values used by the engine (`auto` or a short tag); unknown tags are kept. */
export function languageOptions(current: string): string[] {
  const base = ["auto", "es", "en"];
  return base.includes(current) || current === "" ? base : [...base, current];
}

/** Excluded apps the way the engine stores them: trimmed, lower case, unique, sorted. */
export function normalizeApps(apps: readonly string[]): string[] {
  return [...new Set(apps.map((app) => app.trim().toLowerCase()).filter((app) => app !== ""))].sort();
}
