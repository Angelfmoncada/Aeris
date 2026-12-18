import { describe, expect, it } from "vitest";
import { DEFAULT_HOTKEYS, HOTKEY_ACTIONS } from "../bridge/types";
import {
  CANONICAL_COMBO,
  comboFromKeyboard,
  comboKeycaps,
  hotkeyProblem,
  NAMED_KEYS,
  normalizeCombo,
  type KeyInput,
} from "./hotkeys";

function canonical(input: string): string {
  const result = normalizeCombo(input);
  if (!result.ok) throw new Error(`"${input}" was rejected: ${result.error.kind}`);
  return result.combo;
}

function key(code: string, modifiers: Partial<Omit<KeyInput, "code">> = {}): KeyInput {
  return { code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...modifiers };
}

describe("normalizeCombo (same rules as the host's key parser)", () => {
  it.each([
    ["Ctrl + Shift + S", "ctrl+shift+s"],
    ["shift+ctrl+s", "ctrl+shift+s"],
    ["win+alt+ctrl+shift+k", "ctrl+alt+shift+win+k"],
    ["cmd+c", "win+c"],
    ["Command+Option+Space", "alt+win+space"],
    ["control+escape", "ctrl+esc"],
    ["Escape", "esc"],
    ["ctrl++", "ctrl+plus"],
    ["+", "plus"],
    ["ctrl+ctrl+a", "ctrl+a"],
    ["a+a", "a"],
    ["alt+f4", "alt+f4"],
    ["F24", "f24"],
    ["win", "win"],
    ["ctrl+alt+space", "ctrl+alt+space"],
    ["ctrl+PgUp", "ctrl+pageup"],
    ["alt+ArrowLeft", "alt+left"],
    ["ctrl+/", "ctrl+slash"],
  ])("%s → %s", (input, expected) => {
    expect(canonical(input)).toBe(expected);
    expect(CANONICAL_COMBO.test(expected)).toBe(true);
  });

  it.each([
    ["", "empty"],
    ["   ", "empty"],
    ["ctrl+hyper", "unknown"],
    ["f25", "unknown"],
    ["f0", "unknown"],
    ["f01", "unknown"],
    ["ñ", "unknown"],
    ["a+b", "too_many_keys"],
    ["ctrl+a+f4", "too_many_keys"],
  ])("rejects %j (%s)", (input, kind) => {
    const result = normalizeCombo(input);
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.error.kind).toBe(kind);
  });

  it("keeps every named key and the default shortcuts unchanged", () => {
    for (const name of NAMED_KEYS) {
      expect(canonical(name)).toBe(name);
      expect(canonical(`ctrl+${name}`)).toBe(`ctrl+${name}`);
    }
    for (const action of HOTKEY_ACTIONS) {
      expect(canonical(DEFAULT_HOTKEYS[action])).toBe(DEFAULT_HOTKEYS[action]);
    }
  });
});

describe("comboFromKeyboard", () => {
  it("uses the physical key and the modifier order of the protocol", () => {
    expect(comboFromKeyboard(key("KeyS", { shiftKey: true, ctrlKey: true }))).toEqual({
      kind: "combo",
      combo: "ctrl+shift+s",
      modifiers: ["ctrl", "shift"],
      key: "s",
    });
    expect(comboFromKeyboard(key("Digit7", { altKey: true, metaKey: true }))).toMatchObject({ combo: "alt+win+7" });
    expect(comboFromKeyboard(key("F12"))).toMatchObject({ combo: "f12" });
    expect(comboFromKeyboard(key("NumpadEnter", { ctrlKey: true }))).toMatchObject({ combo: "ctrl+enter" });
    expect(comboFromKeyboard(key("Space", { ctrlKey: true, altKey: true }))).toMatchObject({
      combo: DEFAULT_HOTKEYS.toggle_assistant,
    });
  });

  it("waits while only modifiers are held and reports unsupported keys", () => {
    expect(comboFromKeyboard(key("ControlLeft", { ctrlKey: true }))).toEqual({ kind: "modifiers", modifiers: ["ctrl"] });
    expect(comboFromKeyboard(key("IntlBackslash"))).toEqual({ kind: "unsupported", code: "IntlBackslash" });
    expect(comboFromKeyboard(key("F25"))).toEqual({ kind: "unsupported", code: "F25" });
  });

  it("only produces combinations the parser accepts", () => {
    const codes = ["KeyA", "Digit0", "F1", "Escape", "ArrowUp", "Minus", "BracketLeft", "MediaPlayPause"];
    for (const code of codes) {
      const result = comboFromKeyboard(key(code, { ctrlKey: true, shiftKey: true }));
      expect(result.kind).toBe("combo");
      if (result.kind === "combo") expect(canonical(result.combo)).toBe(result.combo);
    }
  });
});

describe("hotkeyProblem", () => {
  it("accepts the defaults and safe standalone keys", () => {
    for (const action of HOTKEY_ACTIONS) {
      expect(hotkeyProblem(DEFAULT_HOTKEYS[action], action, DEFAULT_HOTKEYS)).toBeNull();
    }
    expect(hotkeyProblem("f9", "pause", DEFAULT_HOTKEYS)).toBeNull();
    expect(hotkeyProblem("mediaplaypause", "pause", DEFAULT_HOTKEYS)).toBeNull();
  });

  it("rejects combinations that would break typing or the system", () => {
    expect(hotkeyProblem("ctrl+hyper", "pause", DEFAULT_HOTKEYS)).toBe("invalid");
    expect(hotkeyProblem("ctrl+alt", "pause", DEFAULT_HOTKEYS)).toBe("needs_key");
    expect(hotkeyProblem("a", "pause", DEFAULT_HOTKEYS)).toBe("needs_modifier");
    expect(hotkeyProblem("shift+a", "pause", DEFAULT_HOTKEYS)).toBe("needs_modifier");
    expect(hotkeyProblem("ctrl+alt+delete", "pause", DEFAULT_HOTKEYS)).toBe("reserved");
    expect(hotkeyProblem(DEFAULT_HOTKEYS.toggle_assistant, "push_to_talk", DEFAULT_HOTKEYS)).toBe("duplicate");
  });
});

describe("comboKeycaps", () => {
  const noLabel = () => null;

  it("uses platform names for modifiers", () => {
    expect(comboKeycaps("ctrl+alt+end", "windows", noLabel)).toEqual(["Ctrl", "Alt", "End"]);
    expect(comboKeycaps("ctrl+alt+shift+win+k", "macos", noLabel)).toEqual(["⌃", "⌥", "⇧", "⌘", "K"]);
  });

  it("shows arrows, function keys and localized names", () => {
    expect(comboKeycaps("alt+up", "windows", noLabel)).toEqual(["Alt", "↑"]);
    expect(comboKeycaps("f5", "linux", noLabel)).toEqual(["F5"]);
    expect(comboKeycaps("ctrl+space", "windows", (name) => (name === "space" ? "Espacio" : null))).toEqual([
      "Ctrl",
      "Espacio",
    ]);
    expect(comboKeycaps("", "windows", noLabel)).toEqual([]);
  });
});
