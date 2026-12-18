import { describe, expect, it } from "vitest";
import { BRIDGE_ERROR_CODES } from "../bridge/errors";
import {
  AGENT_STATES,
  ENGINE_STATES,
  HOTKEY_ACTIONS,
  INTERRUPT_KINDS,
  MODES,
  PHASES,
  RISK_LEVELS,
  SECRET_NAMES,
  TASK_STATES,
  TASK_STEP_STATUSES,
} from "../bridge/types";
import { en } from "./en";
import { es } from "./es";
import { createTranslator, hasKey, interpolate, placeholdersOf, resolveLanguage } from "./index";

describe("dictionaries", () => {
  it("define exactly the same keys in Spanish and English", () => {
    expect(Object.keys(en).sort()).toEqual(Object.keys(es).sort());
  });

  it("use the same placeholders for every key", () => {
    const english: Readonly<Record<string, string>> = en;
    const mismatched = Object.entries(es).filter(
      ([key, text]) => placeholdersOf(text).join(",") !== placeholdersOf(english[key] ?? "").join(","),
    );
    expect(mismatched.map(([key]) => key)).toEqual([]);
  });

  it("have no empty strings", () => {
    const empty = [...Object.entries(es), ...Object.entries(en)].filter(([, text]) => text.trim() === "");
    expect(empty).toEqual([]);
  });

  it("cover every value the protocol can send", () => {
    const keys = [
      ...AGENT_STATES.map((s) => `agent.${s}`),
      ...MODES.flatMap((m) => [`mode.${m}`, `mode.${m}.desc`]),
      ...ENGINE_STATES.map((s) => `engine.state.${s}`),
      ...INTERRUPT_KINDS.map((k) => `interrupt.${k}`),
      ...BRIDGE_ERROR_CODES.map((c) => `error.${c}`),
      ...TASK_STATES.map((s) => `task.state.${s}`),
      ...TASK_STEP_STATUSES.map((s) => `step.status.${s}`),
      ...RISK_LEVELS.map((r) => `risk.${r}`),
      ...PHASES.map((p) => `phase.${p}`),
      ...HOTKEY_ACTIONS.map((a) => `hotkey.${a}`),
      ...SECRET_NAMES.map((n) => `secret.${n}`),
    ];
    expect(keys.filter((key) => !hasKey(key))).toEqual([]);
  });
});

describe("translation helpers", () => {
  it("resolves the automatic language from the system locale", () => {
    expect(resolveLanguage("auto", "es-MX")).toBe("es");
    expect(resolveLanguage("auto", "ES")).toBe("es");
    expect(resolveLanguage("auto", "en-US")).toBe("en");
    expect(resolveLanguage("auto", "pt-BR")).toBe("en");
    expect(resolveLanguage("auto", undefined)).toBe("en");
    expect(resolveLanguage("es", "en-US")).toBe("es");
    expect(resolveLanguage("en", "es-ES")).toBe("en");
  });

  it("interpolates known placeholders and leaves unknown ones", () => {
    expect(interpolate("{count} pasos", { count: 3 })).toBe("3 pasos");
    expect(interpolate("Pulsa {combo} y {other}", { combo: "Ctrl+Alt+V" })).toBe("Pulsa Ctrl+Alt+V y {other}");
    expect(interpolate("Sin variables")).toBe("Sin variables");
  });

  it("knows its own keys only", () => {
    expect(hasKey("agent.idle")).toBe(true);
    expect(hasKey("agent.unknown")).toBe(false);
    expect(hasKey("constructor")).toBe(false);
    expect(hasKey("__proto__")).toBe(false);
  });

  it("translates with the chosen dictionary", () => {
    expect(createTranslator("en")("agent.idle")).toBe(en["agent.idle"]);
    expect(createTranslator("es")("common.ms", { value: 12 })).toBe("12 ms");
  });

  it("lists placeholders sorted", () => {
    expect(placeholdersOf("{b} y {a} y {b}")).toEqual(["a", "b", "b"]);
  });
});
