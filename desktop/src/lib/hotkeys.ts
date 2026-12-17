/**
 * Key combinations in the protocol's canonical form (`^[a-z0-9]+(\+[a-z0-9]+)*$`, modifiers in the
 * order ctrl, alt, shift, win). Parsing mirrors native/aeris-platform/src/keys.rs so the UI, the
 * host and the engine agree on every combination.
 */
import type { HotkeyAction, HotkeyMap, Platform } from "../bridge/types";

export type Modifier = "ctrl" | "alt" | "shift" | "win";
export const MODIFIERS: readonly Modifier[] = ["ctrl", "alt", "shift", "win"];

export const NAMED_KEYS: readonly string[] = [
  "enter", "tab", "esc", "space", "backspace", "delete", "insert", "home", "end", "pageup",
  "pagedown", "up", "down", "left", "right", "capslock", "printscreen", "menu", "plus", "minus",
  "comma", "period", "slash", "backslash", "semicolon", "quote", "bracketleft", "bracketright",
  "backquote", "equal", "volumeup", "volumedown", "volumemute", "mediaplaypause", "medianext",
  "mediaprev",
];

const ALIASES: Readonly<Record<string, string>> = {
  control: "ctrl", ctl: "ctrl",
  cmd: "win", command: "win", super: "win", meta: "win", windows: "win",
  option: "alt", opt: "alt",
  return: "enter", escape: "esc", del: "delete", ins: "insert",
  pgup: "pageup", page_up: "pageup", pgdn: "pagedown", page_down: "pagedown",
  arrowup: "up", arrowdown: "down", arrowleft: "left", arrowright: "right",
  spacebar: "space", bksp: "backspace", back: "backspace", prtsc: "printscreen",
  "+": "plus", "-": "minus", ",": "comma", ".": "period", "/": "slash", "\\": "backslash",
  ";": "semicolon", "'": "quote", "[": "bracketleft", "]": "bracketright", "`": "backquote",
  "=": "equal",
};

export const CANONICAL_COMBO = /^[a-z0-9]+(\+[a-z0-9]+)*$/;

export type ComboError =
  | { kind: "empty" }
  | { kind: "unknown"; part: string }
  | { kind: "too_many_keys" };

export type ComboResult = { ok: true; combo: string } | { ok: false; error: ComboError };

function isModifier(name: string): name is Modifier {
  return (MODIFIERS as readonly string[]).includes(name);
}

function isKeyName(name: string): boolean {
  if (NAMED_KEYS.includes(name)) return true;
  const fn = /^f([1-9][0-9]?)$/.exec(name);
  if (fn?.[1] !== undefined) {
    const n = Number(fn[1]);
    return n >= 1 && n <= 24;
  }
  return /^[a-z0-9]$/.test(name);
}

/** Port of `KeyCombo::from_str` followed by `Display`. */
export function normalizeCombo(input: string): ComboResult {
  const raw = input.trim().toLowerCase().replace(/ /g, "");
  if (raw === "") return { ok: false, error: { kind: "empty" } };
  const parts = raw === "+" ? ["+"] : raw.split("+").filter((part) => part !== "");
  if (raw.endsWith("++")) parts.push("+");

  const modifiers = new Set<Modifier>();
  let key: string | null = null;
  for (const part of parts) {
    const name = ALIASES[part] ?? part;
    if (isModifier(name)) {
      modifiers.add(name);
      continue;
    }
    if (!isKeyName(name)) return { ok: false, error: { kind: "unknown", part } };
    if (key !== null && key !== name) return { ok: false, error: { kind: "too_many_keys" } };
    key = name;
  }
  const ordered: string[] = MODIFIERS.filter((m) => modifiers.has(m));
  if (key !== null) ordered.push(key);
  return { ok: true, combo: ordered.join("+") };
}

/** Subset of `KeyboardEvent` used to capture a combination (layout-independent `code`). */
export interface KeyInput {
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

export type CaptureResult =
  | { kind: "combo"; combo: string; modifiers: Modifier[]; key: string }
  | { kind: "modifiers"; modifiers: Modifier[] }
  | { kind: "unsupported"; code: string };

const CODE_NAMES: Readonly<Record<string, string>> = {
  Space: "space", Enter: "enter", NumpadEnter: "enter", Tab: "tab", Escape: "esc",
  Backspace: "backspace", Delete: "delete", Insert: "insert", Home: "home", End: "end",
  PageUp: "pageup", PageDown: "pagedown", ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left",
  ArrowRight: "right", CapsLock: "capslock", PrintScreen: "printscreen", ContextMenu: "menu",
  Minus: "minus", Equal: "equal", Comma: "comma", Period: "period", Slash: "slash",
  Backslash: "backslash", Semicolon: "semicolon", Quote: "quote", BracketLeft: "bracketleft",
  BracketRight: "bracketright", Backquote: "backquote", AudioVolumeUp: "volumeup",
  AudioVolumeDown: "volumedown", AudioVolumeMute: "volumemute", MediaPlayPause: "mediaplaypause",
  MediaTrackNext: "medianext", MediaTrackPrevious: "mediaprev",
};

const MODIFIER_CODES = new Set([
  "ControlLeft", "ControlRight", "AltLeft", "AltRight", "ShiftLeft", "ShiftRight",
  "MetaLeft", "MetaRight", "OSLeft", "OSRight",
]);

function keyFromCode(code: string): string | null {
  const letter = /^Key([A-Z])$/.exec(code);
  if (letter?.[1] !== undefined) return letter[1].toLowerCase();
  const digit = /^Digit([0-9])$/.exec(code);
  if (digit?.[1] !== undefined) return digit[1];
  const fn = /^F([1-9][0-9]?)$/.exec(code);
  if (fn?.[1] !== undefined && Number(fn[1]) <= 24) return `f${fn[1]}`;
  return CODE_NAMES[code] ?? null;
}

function modifiersOf(input: KeyInput): Modifier[] {
  const out: Modifier[] = [];
  if (input.ctrlKey) out.push("ctrl");
  if (input.altKey) out.push("alt");
  if (input.shiftKey) out.push("shift");
  if (input.metaKey) out.push("win");
  return out;
}

/** Converts a keydown into a canonical combination, using the physical key (`code`). */
export function comboFromKeyboard(input: KeyInput): CaptureResult {
  const modifiers = modifiersOf(input);
  if (MODIFIER_CODES.has(input.code)) return { kind: "modifiers", modifiers };
  const key = keyFromCode(input.code);
  if (key === null) return { kind: "unsupported", code: input.code };
  return { kind: "combo", combo: [...modifiers, key].join("+"), modifiers, key };
}

export type HotkeyProblem = "invalid" | "needs_key" | "needs_modifier" | "reserved" | "duplicate";

// Keys that are fine alone as a global hotkey: they never produce text.
const STANDALONE_OK = /^(f([1-9]|1[0-9]|2[0-4])|printscreen|volumeup|volumedown|volumemute|mediaplaypause|medianext|mediaprev)$/;

/** Checks a canonical combination before it is proposed as a global hotkey. */
export function hotkeyProblem(
  combo: string,
  action: HotkeyAction,
  hotkeys: Readonly<HotkeyMap>,
): HotkeyProblem | null {
  const normalized = normalizeCombo(combo);
  if (!normalized.ok || !CANONICAL_COMBO.test(normalized.combo)) return "invalid";
  const parts = normalized.combo.split("+");
  const key = parts[parts.length - 1] ?? "";
  if (isModifier(key)) return "needs_key";
  // Shift alone does not count: shift+a would swallow a capital letter everywhere.
  const strongModifier = parts.some((part) => part === "ctrl" || part === "alt" || part === "win");
  if (!strongModifier && !STANDALONE_OK.test(key)) return "needs_modifier";
  if (parts.includes("ctrl") && parts.includes("alt") && key === "delete") return "reserved";
  const duplicate = (Object.keys(hotkeys) as HotkeyAction[]).some(
    (other) => other !== action && normalizeCombo(hotkeys[other]).ok && hotkeys[other] === normalized.combo,
  );
  return duplicate ? "duplicate" : null;
}

const MAC_SYMBOLS: Readonly<Record<Modifier, string>> = { ctrl: "⌃", alt: "⌥", shift: "⇧", win: "⌘" };
const PC_NAMES: Readonly<Record<Modifier, string>> = { ctrl: "Ctrl", alt: "Alt", shift: "Shift", win: "Win" };
const ARROWS: Readonly<Record<string, string>> = { up: "↑", down: "↓", left: "←", right: "→" };

/** Human-readable keycaps for a canonical combination. `keyLabel` localizes named keys. */
export function comboKeycaps(
  combo: string,
  platform: Platform,
  keyLabel: (name: string) => string | null,
): string[] {
  if (combo === "") return [];
  return combo.split("+").map((part) => {
    if (isModifier(part)) return platform === "macos" ? MAC_SYMBOLS[part] : PC_NAMES[part];
    const arrow = ARROWS[part];
    if (arrow) return arrow;
    const localized = keyLabel(part);
    if (localized) return localized;
    if (/^f[0-9]+$/.test(part)) return part.toUpperCase();
    return part.length === 1 ? part.toUpperCase() : part.charAt(0).toUpperCase() + part.slice(1);
  });
}
