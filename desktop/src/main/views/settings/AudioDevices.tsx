import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type {
  AudioDevice,
  AudioDeviceKind,
  AudioDevices,
  AudioListReason,
  SavedDevice,
} from "../../../bridge/types";
import { Button } from "../../../components/Button";
import { SelectField, type Option } from "../../../components/Form";
import { useI18n, type MessageKey, type Translate } from "../../../i18n";
import { describeError } from "../../../lib/errors";
import { useStore } from "../../../state/AppStore";
import type { DeviceChoice } from "../../../state/commands";
import { Group } from "./fields";

/** Select value of the system default: a device id is never empty. */
export const SYSTEM_DEFAULT = "";
/** Select value of a saved device that cannot be read: a device id never has control characters. */
export const UNREADABLE = "\u0000unreadable";
/** A choice is saved once the select stays still this long: arrow keys change it at each press. */
export const SAVE_DELAY_MS = 300;

const REASON_HINTS: Readonly<Record<AudioListReason, MessageKey>> = {
  unsupported: "audio.unavailable",
  host_stopped: "audio.hostStopped",
  timeout: "audio.timeout",
};

function isUnreadable(saved: SavedDevice): boolean {
  return typeof saved === "object" && saved !== null;
}

function selectValue(saved: SavedDevice): string {
  if (saved === null) return SYSTEM_DEFAULT;
  return typeof saved === "string" ? saved : UNREADABLE;
}

/**
 * Options of one picker: the system default, then each device (the system's own default is
 * marked), then the saved device when it is not in the list (or cannot be read), so the person
 * still sees it. `devices` is null when no list is known (loading, failed or not available).
 */
export function deviceOptions(t: Translate, devices: readonly AudioDevice[] | null, saved: SavedDevice): Option<string>[] {
  const options: Option<string>[] = [{ value: SYSTEM_DEFAULT, label: t("audio.systemDefault") }];
  for (const device of devices ?? []) {
    const name = device.name === "" ? t("audio.unnamed") : device.name;
    options.push({ value: device.id, label: device.default ? t("audio.deviceDefault", { name }) : name });
  }
  if (typeof saved === "string" && !(devices ?? []).some((device) => device.id === saved)) {
    options.push({ value: saved, label: t(devices === null ? "audio.saved" : "audio.missing") });
  } else if (isUnreadable(saved)) {
    options.push({ value: UNREADABLE, label: t("audio.unreadable") });
  }
  return options;
}

interface DeviceLists {
  /** Null until the host answers once. */
  lists: AudioDevices | null;
  loading: boolean;
  /** Why the last read failed; null after a successful one. */
  error: unknown;
  refresh: () => void;
}

/** The host's microphones and speakers, read on mount and on demand. */
function useAudioDevices(): DeviceLists {
  const { bridge } = useStore();
  const [lists, setLists] = useState<AudioDevices | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<unknown>(null);
  const [generation, setGeneration] = useState(0);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    bridge.audioDevices().then(
      (value) => {
        if (cancelled) return;
        setLists(value);
        setError(null);
        setLoading(false);
      },
      (failure: unknown) => {
        if (cancelled) return;
        setError(failure);
        setLoading(false);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [bridge, generation]);

  const refresh = useCallback(() => setGeneration((value) => value + 1), []);
  return { lists, loading, error, refresh };
}

interface DeviceChoiceState {
  /** The choice on screen while it waits or is being saved; null shows the saved device. */
  shown: { id: string | null } | null;
  choose: (id: string | null) => void;
  /** Saves a waiting choice now (the field lost focus). */
  flush: () => void;
}

/**
 * Saves the device chosen in one picker. Arrow keys change a select at each press, so a choice
 * is saved once it settles (or the field loses focus), one save at a time, and only the newest
 * choice is sent: the host never switches devices at every key press.
 */
function useDeviceChoice(
  kind: AudioDeviceKind,
  saved: SavedDevice,
  onOutcome: (outcome: DeviceChoice) => void,
): DeviceChoiceState {
  const { commands } = useStore();
  const [shown, setShown] = useState<{ id: string | null } | null>(null);
  const waiting = useRef<{ id: string | null } | null>(null);
  const saving = useRef(false);
  const timer = useRef<number | undefined>(undefined);
  const alive = useRef(true);
  // The device the shell has, as far as this picker knows (newer than `saved` right after a save).
  const known = useRef<SavedDevice>(saved);
  const report = useRef(onOutcome);

  useLayoutEffect(() => {
    known.current = saved;
  }, [saved]);
  useLayoutEffect(() => {
    report.current = onOutcome;
  });

  const send = useCallback(async (): Promise<void> => {
    window.clearTimeout(timer.current);
    timer.current = undefined;
    // A save in flight sends the newest choice when it ends.
    if (saving.current) return;
    const next = waiting.current;
    waiting.current = null;
    if (!next) return;
    if (next.id === known.current) {
      if (alive.current) setShown(null);
      return;
    }
    saving.current = true;
    const outcome = await commands.chooseAudioDevice(kind, next.id);
    saving.current = false;
    if (outcome.status === "saved") known.current = next.id;
    // A newer choice came meanwhile: only that one counts. If it is still settling, its own
    // timer sends it.
    if (waiting.current) {
      if (timer.current === undefined) void send();
      return;
    }
    if (!alive.current) return;
    setShown(null);
    report.current(outcome);
  }, [commands, kind]);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      // Leaving the page does not lose a choice that was still settling.
      if (timer.current !== undefined) void send();
    };
  }, [send]);

  const choose = useCallback(
    (id: string | null) => {
      waiting.current = { id };
      setShown({ id });
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => void send(), SAVE_DELAY_MS);
    },
    [send],
  );

  const flush = useCallback(() => {
    if (timer.current !== undefined) void send();
  }, [send]);

  return { shown, choose, flush };
}

type Problem = { type: "gone" } | { type: "failed"; error: unknown };

interface PickerProps {
  kind: AudioDeviceKind;
  /** Null: no list known (loading, failed or not available). */
  devices: readonly AudioDevice[] | null;
  saved: SavedDevice;
  hint: string | undefined;
  /** The chosen device disappeared since the list was read. */
  onGone: () => void;
}

function DevicePicker({ kind, devices, saved, hint, onGone }: PickerProps) {
  const { t } = useI18n();
  const { commands } = useStore();
  const [problem, setProblem] = useState<Problem | null>(null);
  const { shown, choose, flush } = useDeviceChoice(kind, saved, (outcome) => {
    if (outcome.status === "saved") {
      commands.notify("success", "settings.saved");
      return;
    }
    setProblem(outcome.status === "gone" ? { type: "gone" } : { type: "failed", error: outcome.error });
    // The device disappeared since the list was read: show the host's current list.
    if (outcome.status === "gone") onGone();
  });

  let error: string | null = null;
  // The shell also refuses a device while Aeris is stopped: once the list read again is not
  // available, its hint says why instead.
  if (problem?.type === "gone" && devices !== null) error = t("audio.gone");
  if (problem?.type === "failed") error = t("audio.saveError", { message: describeError(t, problem.error) });
  return (
    <SelectField<string>
      label={t(kind === "microphone" ? "audio.microphone" : "audio.speaker")}
      value={shown ? (shown.id ?? SYSTEM_DEFAULT) : selectValue(saved)}
      options={deviceOptions(t, devices, saved)}
      hint={shown ? t("common.saving") : hint}
      error={error}
      disabled={devices === null}
      onChange={(value) => {
        // The unreadable saved device is shown, not chosen.
        if (value === UNREADABLE) return;
        setProblem(null);
        choose(value === SYSTEM_DEFAULT ? null : value);
      }}
      onBlur={flush}
    />
  );
}

const KINDS: readonly AudioDeviceKind[] = ["microphone", "speaker"];

/**
 * Microphone and speaker pickers (Settings, Voice). The choice lives in the desktop
 * configuration and the shell applies it to the host; it does not need the engine.
 */
export function AudioDeviceSettings() {
  const { t } = useI18n();
  const { state } = useStore();
  const config = state.desktop.config;
  const { lists, loading, error, refresh } = useAudioDevices();

  function pickerHint(
    devices: readonly AudioDevice[] | null,
    reason: AudioListReason | null,
    saved: SavedDevice,
  ): string | undefined {
    if (lists === null) return loading ? t("common.loading") : undefined;
    if (devices === null) return t(REASON_HINTS[reason ?? "unsupported"]);
    if (isUnreadable(saved)) return t("audio.unreadable.hint");
    if (typeof saved === "string" && !devices.some((device) => device.id === saved)) return t("audio.missing.hint");
    return undefined;
  }

  return (
    <Group title={t("audio.group")}>
      {KINDS.map((kind) => {
        const mic = kind === "microphone";
        const list = lists ? (mic ? lists.microphones : lists.speakers) : null;
        const reason = lists ? (mic ? lists.microphones_reason : lists.speakers_reason) : null;
        const saved = config ? (mic ? config.microphone : config.speaker) : null;
        return (
          <DevicePicker
            key={kind}
            kind={kind}
            devices={config ? list : null}
            saved={saved}
            hint={pickerHint(list, reason, saved)}
            onGone={refresh}
          />
        );
      })}
      {error ? (
        <p className="ae-field__error" role="alert">
          {t("audio.loadError", { message: describeError(t, error) })}
        </p>
      ) : null}
      <div className="ae-audio__actions">
        <Button size="sm" icon="refresh" busy={loading} onClick={refresh}>
          {t("audio.refresh")}
        </Button>
      </div>
    </Group>
  );
}
