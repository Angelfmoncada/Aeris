import { describe, expect, it } from "vitest";
import type { SettingsDoc } from "../../../bridge/types";
import {
  diffDoc,
  inRange,
  isEmptyPatch,
  joinSpec,
  normalizeApps,
  parseSettingsDoc,
  RANGES,
  SECTIONS,
  specProblem,
  splitSpec,
} from "./model";

/** Only the fields a test reads; the helpers never look at the rest. */
function doc(partial: Record<string, Record<string, unknown>>): SettingsDoc {
  const full = Object.fromEntries(SECTIONS.map((section) => [section, partial[section] ?? {}]));
  return full as unknown as SettingsDoc;
}

describe("settings form helpers", () => {
  it("accepts a settings document only with every section", () => {
    expect(parseSettingsDoc(doc({}))).not.toBeNull();
    expect(parseSettingsDoc({ agent: {} })).toBeNull();
    expect(parseSettingsDoc(null)).toBeNull();
  });

  it("sends only the fields that changed", () => {
    const saved = doc({
      agent: { max_steps: 40, language: "auto" },
      privacy: { excluded_apps: ["keepass.exe"], store_history: true },
    });
    const draft = doc({
      agent: { max_steps: 60, language: "auto" },
      privacy: { excluded_apps: ["keepass.exe"], store_history: true },
    });
    expect(diffDoc(saved, draft, ["agent", "privacy"])).toEqual({ agent: { max_steps: 60 } });
    expect(isEmptyPatch(diffDoc(saved, saved, SECTIONS))).toBe(true);
    const apps = doc({ privacy: { excluded_apps: ["1password.exe", "keepass.exe"] } });
    expect(diffDoc(saved, apps, ["privacy"])).toEqual({ privacy: { excluded_apps: ["1password.exe", "keepass.exe"] } });
    expect(diffDoc(saved, draft, ["privacy"])).toEqual({});
  });

  it("checks numbers with the engine's limits", () => {
    expect(inRange(200, RANGES.agent.max_steps)).toBe(true);
    expect(inRange(201, RANGES.agent.max_steps)).toBe(false);
    expect(inRange(10.5, RANGES.agent.max_steps)).toBe(false);
    expect(inRange(1.5, RANGES.models.temperature)).toBe(true);
    expect(inRange(0.75, RANGES.models.temperature)).toBe(true);
    expect(inRange(Number.NaN, RANGES.server.port)).toBe(false);
    expect(inRange(0, RANGES.server.port)).toBe(true);
  });

  it("splits model specs and understands the engine's vendor spellings", () => {
    expect(splitSpec("anthropic:claude-sonnet-5-5")).toEqual({ vendor: "anthropic", model: "claude-sonnet-5-5" });
    expect(splitSpec("Google: gemini-pro")).toEqual({ vendor: "gemini", model: "gemini-pro" });
    expect(splitSpec("openai_compatible:local")).toEqual({ vendor: "compatible", model: "local" });
    expect(splitSpec("lm_studio:qwen")).toEqual({ vendor: "lmstudio", model: "qwen" });
    expect(splitSpec("ollama:llama3:8b")).toEqual({ vendor: "ollama", model: "llama3:8b" });
    expect(splitSpec("no-vendor")).toEqual({ vendor: "", model: "no-vendor" });
    expect(joinSpec("openai", " gpt-5 ")).toBe("openai:gpt-5");
    expect(joinSpec("", "")).toBe("");
  });

  it("validates a spec like the engine does", () => {
    expect(specProblem("", true)).toBeNull();
    expect(specProblem("", false)).toBe("required");
    expect(specProblem("anthropic:claude-haiku-5-5", false)).toBeNull();
    expect(specProblem("claude:claude-haiku-5-5", false)).toBeNull();
    expect(specProblem("acme:model", false)).toBe("invalid");
    expect(specProblem("openai:", false)).toBe("invalid");
    expect(specProblem(`openai:${"m".repeat(300)}`, false)).toBe("too_long");
  });

  it("stores excluded apps the way the engine does", () => {
    expect(normalizeApps([" KeePass.exe", "keepass.exe", "", "1Password.exe "])).toEqual(["1password.exe", "keepass.exe"]);
  });
});
