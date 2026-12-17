import type { Platform } from "../bridge/types";
import { hasKey, type Translate } from "../i18n";
import { comboKeycaps } from "./hotkeys";

/** Localized names for named keys (`space`, `end`, …); null keeps the default rendering. */
export function keyLabelFor(t: Translate): (name: string) => string | null {
  return (name) => {
    const key = `key.${name}`;
    return hasKey(key) ? t(key) : null;
  };
}

/** Keycaps of a canonical combination for the person's platform. */
export function keycapsOf(combo: string, platform: Platform, t: Translate): string[] {
  return comboKeycaps(combo, platform, keyLabelFor(t));
}

/** One-line rendering for running text: "Ctrl+Alt+Fin" on Windows, "⌃⌥End" on macOS. */
export function formatCombo(combo: string, platform: Platform, t: Translate): string {
  const caps = keycapsOf(combo, platform, t);
  return platform === "macos" ? caps.join("") : caps.join("+");
}
