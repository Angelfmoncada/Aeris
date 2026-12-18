// @vitest-environment jsdom
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { UNREADABLE_DEVICE, type AudioDevice } from "../../../bridge/types";
import { createTranslator } from "../../../i18n";
import { es } from "../../../i18n/es";
import { desktopConfig } from "../../../testing/fixtures";
import { renderWithShell, type CommandHandler, type ShellSetup } from "../../../testing/shell";
import { deviceOptions, SYSTEM_DEFAULT, UNREADABLE } from "./AudioDevices";
import { EngineSettingsProvider } from "./EngineSettings";
import { VoiceSection } from "./VoiceSection";

const t = createTranslator("es");

const MICS: AudioDevice[] = [
  { id: "mic-usb", name: "Micrófono USB", default: true },
  { id: "mic-headset", name: "Auriculares", default: false },
];
const MICS_THREE: AudioDevice[] = [...MICS, { id: "mic-desk", name: "Micrófono de mesa", default: false }];
const SPEAKERS: AudioDevice[] = [{ id: "spk-desk", name: "Altavoces", default: true }];

const lists = (microphones: unknown = MICS, speakers: unknown = SPEAKERS): CommandHandler => () => ({ microphones, speakers });

/** Echoes the patch into the saved configuration, like the shell does. */
const saveEcho = (args: Record<string, unknown>) => {
  const patch = args.patch as Record<string, unknown>;
  return { config: { ...desktopConfig(), ...patch }, hotkey_failures: [] };
};

function deferred<T>() {
  let resolve: (value: T) => void = () => undefined;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

afterEach(() => {
  cleanup();
});

function renderVoice(setup: ShellSetup) {
  return renderWithShell(
    <EngineSettingsProvider>
      <VoiceSection />
    </EngineSettingsProvider>,
    setup,
  );
}

/** The picker once the device list arrived (enabled) or settled as unavailable. */
async function picker(label: string): Promise<HTMLSelectElement> {
  const element = await screen.findByRole("combobox", { name: label });
  if (!(element instanceof HTMLSelectElement)) throw new Error(`${label} is not a select`);
  return element;
}

async function readyPicker(label: string): Promise<HTMLSelectElement> {
  const select = await picker(label);
  await waitFor(() => expect(select.disabled).toBe(false));
  return select;
}

function labels(select: HTMLSelectElement): string[] {
  return Array.from(select.options, (option) => option.textContent ?? "");
}

describe("deviceOptions", () => {
  it("starts with the system default and names unnamed devices", () => {
    expect(deviceOptions(t, [{ id: "a", name: "", default: false }], null)).toEqual([
      { value: SYSTEM_DEFAULT, label: es["audio.systemDefault"] },
      { value: "a", label: es["audio.unnamed"] },
    ]);
  });

  it("keeps a saved device even without a list", () => {
    expect(deviceOptions(t, null, "old")).toEqual([
      { value: SYSTEM_DEFAULT, label: es["audio.systemDefault"] },
      { value: "old", label: es["audio.saved"] },
    ]);
  });

  it("names a saved device it cannot read with a value no device can have", () => {
    expect(deviceOptions(t, [], UNREADABLE_DEVICE)).toEqual([
      { value: SYSTEM_DEFAULT, label: es["audio.systemDefault"] },
      { value: UNREADABLE, label: es["audio.unreadable"] },
    ]);
  });
});

describe("microphone and speaker pickers", () => {
  it("lists the devices after the system default and marks the system's own default", async () => {
    renderVoice({ handlers: { audio_devices: lists() } });
    const mic = await readyPicker(es["audio.microphone"]);
    expect(labels(mic)).toEqual([
      es["audio.systemDefault"],
      t("audio.deviceDefault", { name: "Micrófono USB" }),
      "Auriculares",
    ]);
    expect(mic.value).toBe(SYSTEM_DEFAULT);
    const speaker = await readyPicker(es["audio.speaker"]);
    expect(labels(speaker)).toEqual([es["audio.systemDefault"], t("audio.deviceDefault", { name: "Altavoces" })]);
  });

  it("works without the engine (the engine settings below ask for it)", async () => {
    renderVoice({ handlers: { audio_devices: lists() } });
    await readyPicker(es["audio.microphone"]);
    expect(screen.getByText(es["settings.needsEngine"])).toBeTruthy();
  });

  it("selects the saved device", async () => {
    renderVoice({ config: desktopConfig({ microphone: "mic-headset" }), handlers: { audio_devices: lists() } });
    const mic = await readyPicker(es["audio.microphone"]);
    expect(mic.value).toBe("mic-headset");
  });

  it("keeps a saved device that is not connected visible", async () => {
    renderVoice({ config: desktopConfig({ speaker: "spk-gone" }), handlers: { audio_devices: lists() } });
    const speaker = await readyPicker(es["audio.speaker"]);
    expect(speaker.value).toBe("spk-gone");
    expect(labels(speaker)).toContain(es["audio.missing"]);
    expect(screen.getByText(es["audio.missing.hint"])).toBeTruthy();
  });

  it("disables a picker whose list is not available on this system", async () => {
    renderVoice({ handlers: { audio_devices: lists(null, SPEAKERS) } });
    await readyPicker(es["audio.speaker"]);
    const mic = await picker(es["audio.microphone"]);
    expect(mic.disabled).toBe(true);
    expect(screen.getByText(es["audio.unavailable"])).toBeTruthy();
  });

  it("saves the choice with a patch of that device only", async () => {
    const { shell } = renderVoice({ handlers: { audio_devices: lists(), set_desktop_config: saveEcho } });
    const mic = await readyPicker(es["audio.microphone"]);
    fireEvent.change(mic, { target: { value: "mic-headset" } });
    expect(mic.value).toBe("mic-headset");
    await waitFor(() => expect(shell.callsTo("set_desktop_config")).toHaveLength(1));
    await waitFor(() => expect(screen.queryByText(es["common.saving"])).toBeNull());
    fireEvent.change(mic, { target: { value: SYSTEM_DEFAULT } });
    await waitFor(() => expect(shell.callsTo("set_desktop_config")).toHaveLength(2));
    expect(shell.callsTo("set_desktop_config")).toEqual([
      { patch: { microphone: "mic-headset" } },
      { patch: { microphone: null } },
    ]);
    await waitFor(() => expect(mic.value).toBe(SYSTEM_DEFAULT));
  });

  it("saves only the choice the keyboard settles on, and keeps the field usable", async () => {
    const answer = deferred<unknown>();
    const { shell } = renderVoice({
      handlers: { audio_devices: lists(MICS_THREE), set_desktop_config: () => answer.promise },
    });
    const mic = await readyPicker(es["audio.microphone"]);
    mic.focus();
    // Arrow keys change a closed select at each press.
    for (const value of ["mic-usb", "mic-headset", "mic-desk"]) fireEvent.change(mic, { target: { value } });
    expect(shell.callsTo("set_desktop_config")).toEqual([]);
    expect(screen.getByText(es["common.saving"])).toBeTruthy();
    await waitFor(() => expect(shell.callsTo("set_desktop_config")).toHaveLength(1));
    expect(shell.callsTo("set_desktop_config")).toEqual([{ patch: { microphone: "mic-desk" } }]);
    // Still enabled and focused while the save is on its way.
    expect(mic.disabled).toBe(false);
    expect(document.activeElement).toBe(mic);
    await act(async () => {
      answer.resolve(saveEcho({ patch: { microphone: "mic-desk" } }));
      await answer.promise;
    });
    await waitFor(() => expect(screen.queryByText(es["common.saving"])).toBeNull());
    expect(mic.value).toBe("mic-desk");
  });

  it("saves at once when the field loses focus", async () => {
    const { shell } = renderVoice({ handlers: { audio_devices: lists(), set_desktop_config: saveEcho } });
    const speaker = await readyPicker(es["audio.speaker"]);
    speaker.focus();
    fireEvent.change(speaker, { target: { value: "spk-desk" } });
    fireEvent.blur(speaker);
    await act(async () => undefined);
    expect(shell.callsTo("set_desktop_config")).toEqual([{ patch: { speaker: "spk-desk" } }]);
  });

  it("sends only the newest choice made while a save was on its way", async () => {
    const first = deferred<unknown>();
    let saves = 0;
    const { shell } = renderVoice({
      handlers: {
        audio_devices: lists(MICS_THREE),
        set_desktop_config: (args) => {
          saves += 1;
          return saves === 1 ? first.promise : saveEcho(args);
        },
      },
    });
    const mic = await readyPicker(es["audio.microphone"]);
    fireEvent.change(mic, { target: { value: "mic-headset" } });
    fireEvent.blur(mic);
    await waitFor(() => expect(shell.callsTo("set_desktop_config")).toHaveLength(1));
    fireEvent.change(mic, { target: { value: "mic-usb" } });
    fireEvent.change(mic, { target: { value: "mic-desk" } });
    fireEvent.blur(mic);
    await act(async () => undefined);
    // One save at a time.
    expect(shell.callsTo("set_desktop_config")).toHaveLength(1);
    await act(async () => {
      first.resolve(saveEcho({ patch: { microphone: "mic-headset" } }));
      await first.promise;
    });
    await waitFor(() => expect(shell.callsTo("set_desktop_config")).toHaveLength(2));
    expect(shell.callsTo("set_desktop_config")).toEqual([
      { patch: { microphone: "mic-headset" } },
      { patch: { microphone: "mic-desk" } },
    ]);
    await waitFor(() => expect(screen.queryByText(es["common.saving"])).toBeNull());
    expect(mic.value).toBe("mic-desk");
  });

  it("saves nothing when the choice comes back to the saved device", async () => {
    const { shell } = renderVoice({
      config: desktopConfig({ microphone: "mic-headset" }),
      handlers: { audio_devices: lists(), set_desktop_config: saveEcho },
    });
    const mic = await readyPicker(es["audio.microphone"]);
    fireEvent.change(mic, { target: { value: "mic-usb" } });
    fireEvent.change(mic, { target: { value: "mic-headset" } });
    await waitFor(() => expect(screen.queryByText(es["common.saving"])).toBeNull());
    expect(shell.callsTo("set_desktop_config")).toEqual([]);
    expect(mic.value).toBe("mic-headset");
  });

  it("says why a list is missing", async () => {
    renderVoice({
      handlers: {
        audio_devices: () => ({
          microphones: null,
          speakers: null,
          microphones_reason: "host_stopped",
          speakers_reason: "timeout",
        }),
      },
    });
    expect(await screen.findByText(es["audio.hostStopped"])).toBeTruthy();
    expect(screen.getByText(es["audio.timeout"])).toBeTruthy();
    expect((await picker(es["audio.microphone"])).disabled).toBe(true);
    expect((await picker(es["audio.speaker"])).disabled).toBe(true);
  });

  it("shows a saved device it cannot read as such, never as the system default", async () => {
    const { shell } = renderVoice({
      handlers: {
        audio_devices: lists(),
        get_desktop_config: () => ({ ...desktopConfig(), microphone: 42 }),
        set_desktop_config: saveEcho,
      },
    });
    const mic = await readyPicker(es["audio.microphone"]);
    await waitFor(() => expect(mic.value).toBe(UNREADABLE));
    expect(labels(mic)).toContain(es["audio.unreadable"]);
    expect(screen.getByText(es["audio.unreadable.hint"])).toBeTruthy();
    // The system default is a real choice here: it replaces the unreadable one.
    fireEvent.change(mic, { target: { value: SYSTEM_DEFAULT } });
    await waitFor(() => expect(shell.callsTo("set_desktop_config")).toEqual([{ patch: { microphone: null } }]));
    await waitFor(() => expect(labels(mic)).not.toContain(es["audio.unreadable"]));
  });

  it("explains a device that disappeared and refreshes the list", async () => {
    let reads = 0;
    const { shell } = renderVoice({
      handlers: {
        audio_devices: () => {
          reads += 1;
          return { microphones: reads === 1 ? MICS : MICS.slice(0, 1), speakers: SPEAKERS };
        },
        set_desktop_config: () => Promise.reject({ code: "invalid_params", message: "unknown microphone" }),
      },
    });
    const mic = await readyPicker(es["audio.microphone"]);
    fireEvent.change(mic, { target: { value: "mic-headset" } });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(es["audio.gone"]);
    await waitFor(() => expect(shell.callsTo("audio_devices")).toHaveLength(2));
    await waitFor(() => expect(labels(mic)).not.toContain("Auriculares"));
    expect(mic.value).toBe(SYSTEM_DEFAULT);
  });

  it("says Aeris stopped, not that the device is gone, when the list read again is missing", async () => {
    let reads = 0;
    renderVoice({
      handlers: {
        audio_devices: () => {
          reads += 1;
          return reads === 1
            ? { microphones: MICS, speakers: SPEAKERS }
            : { microphones: null, speakers: null, microphones_reason: "host_stopped", speakers_reason: "host_stopped" };
        },
        set_desktop_config: () => Promise.reject({ code: "invalid_params", message: "host stopped" }),
      },
    });
    const mic = await readyPicker(es["audio.microphone"]);
    fireEvent.change(mic, { target: { value: "mic-headset" } });
    await waitFor(() => expect(mic.disabled).toBe(true), { timeout: 2000 });
    expect(screen.getAllByText(es["audio.hostStopped"])).toHaveLength(2);
    expect(screen.queryByText(es["audio.gone"])).toBeNull();
  });

  it("shows other save failures next to the picker", async () => {
    renderVoice({
      handlers: {
        audio_devices: lists(),
        set_desktop_config: () => Promise.reject({ code: "internal", message: "disk full" }),
      },
    });
    const speaker = await readyPicker(es["audio.speaker"]);
    fireEvent.change(speaker, { target: { value: "spk-desk" } });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(t("audio.saveError", { message: t("error.internal", { message: "disk full" }) }));
  });

  it("reports a failed read and reads again on refresh", async () => {
    let reads = 0;
    const { shell } = renderVoice({
      handlers: {
        audio_devices: () => {
          reads += 1;
          return reads === 1 ? Promise.reject({ code: "timeout", message: "slow" }) : { microphones: MICS, speakers: SPEAKERS };
        },
      },
    });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(t("audio.loadError", { message: es["error.timeout"] }));
    expect((await picker(es["audio.microphone"])).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: es["audio.refresh"] }));
    await readyPicker(es["audio.microphone"]);
    expect(shell.callsTo("audio_devices")).toHaveLength(2);
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
