// @vitest-environment jsdom
import { act, cleanup, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { EVENTS } from "../bridge/types";
import { en } from "../i18n/en";
import { es } from "../i18n/es";
import { desktopConfig } from "../testing/fixtures";
import { renderWithShell } from "../testing/shell";
import { NoticeStack } from "./NoticeStack";

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

afterEach(() => {
  cleanup();
});

describe("host audio warnings", () => {
  it("are shown in plain words with the host's detail, and stay until dismissed", async () => {
    const { shell } = renderWithShell(<NoticeStack />);
    act(() => {
      shell.emit(EVENTS.warning, { code: "microphone_lost", message: "USB microphone unplugged" });
      shell.emit(EVENTS.warning, { code: "speaker_unavailable", message: "no output device" });
    });
    expect(await screen.findByText(es["warning.microphone_lost"])).toBeTruthy();
    expect(screen.getByText(es["warning.speaker_unavailable"])).toBeTruthy();
    expect(screen.getByText("USB microphone unplugged")).toBeTruthy();
    expect(screen.getByText("no output device")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: es["common.dismiss"] })).toHaveLength(2);
  });

  it("follow the interface language", async () => {
    const { shell } = renderWithShell(<NoticeStack />, { config: desktopConfig({ language: "en" }) });
    act(() => {
      shell.emit(EVENTS.warning, { code: "speaker_unavailable", message: "device busy" });
    });
    expect(await screen.findByText(en["warning.speaker_unavailable"])).toBeTruthy();
  });
});
