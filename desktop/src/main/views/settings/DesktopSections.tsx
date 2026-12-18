import { availableMonitors, primaryMonitor, type Monitor } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";
import type { CaptureTarget, HotkeyMap, LanguagePreference, ThemePreference } from "../../../bridge/types";
import { ChoiceList } from "../../../components/Form";
import { HotkeyEditor } from "../../../components/HotkeyEditor";
import { useI18n } from "../../../i18n";
import { hostDisplays, sameMonitor } from "../../../lib/displays";
import { describeError } from "../../../lib/errors";
import { formatNumber } from "../../../lib/format";
import { platformOf } from "../../../lib/platform";
import { useStore } from "../../../state/AppStore";
import { Group } from "./fields";

/** Saves a new hotkey map through the shell (which registers it with the host). */
export function useHotkeySaver(): (hotkeys: HotkeyMap) => Promise<boolean> {
  const { commands } = useStore();
  return async (hotkeys) => {
    const result = await commands.updateDesktopConfig({ hotkeys });
    if (!result) return false;
    if (result.hotkey_failures.length === 0) commands.notify("success", "hotkeys.saved");
    return true;
  };
}

export function HotkeysSection() {
  const { t } = useI18n();
  const { state } = useStore();
  const save = useHotkeySaver();
  const config = state.desktop.config;
  if (!config) return <p className="ae-placeholder">{t("common.loading")}</p>;
  return (
    <>
      <p className="ae-section__intro">{t("hotkeys.intro")}</p>
      <HotkeyEditor
        hotkeys={config.hotkeys}
        failures={state.desktop.hotkeyFailures}
        platform={platformOf(state.desktop.info)}
        onSave={save}
      />
    </>
  );
}

type TargetKind = CaptureTarget["kind"];

export function DisplaySection() {
  const { t, language } = useI18n();
  const { state, commands } = useStore();
  const config = state.desktop.config;
  const [monitors, setMonitors] = useState<Monitor[] | null>(null);
  const [primary, setPrimary] = useState<Monitor | null>(null);
  const [error, setError] = useState<unknown>(null);

  useEffect(() => {
    let cancelled = false;
    Promise.all([availableMonitors(), primaryMonitor()]).then(
      ([list, main]) => {
        if (cancelled) return;
        setMonitors(list);
        setPrimary(main);
      },
      (failure: unknown) => {
        if (!cancelled) setError(failure);
      },
    );
    return () => {
      cancelled = true;
    };
  }, []);

  if (!config) return <p className="ae-placeholder">{t("common.loading")}</p>;
  const target = config.capture_target;
  const selectedDisplay = target.kind === "display" ? target.id : null;
  // The ids the host uses ("d0", "d1", …), so the saved choice means the same monitor to it.
  const displays = monitors ? hostDisplays(monitors, platformOf(state.desktop.info)) : null;
  const primaryId = primary ? (displays?.find((d) => sameMonitor(d.monitor, primary))?.id ?? null) : null;
  const missing = selectedDisplay !== null && displays !== null && !displays.some((d) => d.id === selectedDisplay);

  const save = (next: CaptureTarget) => void commands.updateDesktopConfig({ capture_target: next });

  function chooseKind(kind: TargetKind) {
    if (kind === "auto") save({ kind: "auto" });
    if (kind === "display") {
      const fallback = primaryId ?? displays?.[0]?.id;
      const id = selectedDisplay ?? fallback;
      if (id) save({ kind: "display", id });
    }
  }

  return (
    <>
      <p className="ae-section__intro">{t("display.intro")}</p>
      <ChoiceList<TargetKind>
        legend={t("display.intro")}
        name="capture-kind"
        value={target.kind}
        onChange={chooseKind}
        options={[
          { value: "auto", label: t("display.auto"), description: t("display.auto.hint") },
          { value: "display", label: t("display.monitor"), disabled: !displays || displays.length === 0 },
          { value: "window", label: t("display.window"), description: t("display.window.note"), disabled: true },
        ]}
      />
      {error ? (
        <p className="ae-field__error" role="alert">
          {t("display.loadError", { message: describeError(t, error) })}
        </p>
      ) : null}
      {target.kind === "display" ? (
        <Group title={t("display.monitor")}>
          {missing ? <p className="ae-field__error">{t("display.missing")}</p> : null}
          {displays && displays.length > 0 ? (
            <ChoiceList<string>
              legend={t("display.monitor")}
              name="capture-display"
              value={selectedDisplay ?? ""}
              onChange={(id) => save({ kind: "display", id })}
              options={displays.map(({ id, monitor }, index) => {
                const name = t("display.monitorName", { index: index + 1 });
                const isPrimary = id === primaryId ? ` (${t("display.primary")})` : "";
                return {
                  value: id,
                  label: `${name}${isPrimary}`,
                  description: `${monitor.name ?? ""} ${t("display.details", {
                    width: monitor.size.width,
                    height: monitor.size.height,
                    scale: formatNumber(monitor.scaleFactor * 100, language, 0),
                  })}`.trim(),
                };
              })}
            />
          ) : (
            <p className="ae-muted">{t("display.noMonitors")}</p>
          )}
        </Group>
      ) : null}
    </>
  );
}

export function AppearanceSection() {
  const { t } = useI18n();
  const { state, commands } = useStore();
  const config = state.desktop.config;
  if (!config) return <p className="ae-placeholder">{t("common.loading")}</p>;
  return (
    <>
      <ChoiceList<ThemePreference>
        legend={t("appearance.theme")}
        name="theme"
        value={config.theme}
        onChange={(theme) => void commands.updateDesktopConfig({ theme })}
        options={[
          { value: "system", label: t("appearance.theme.system") },
          { value: "light", label: t("appearance.theme.light") },
          { value: "dark", label: t("appearance.theme.dark") },
        ]}
      />
      <ChoiceList<LanguagePreference>
        legend={t("appearance.language")}
        name="language"
        value={config.language}
        onChange={(language) => void commands.updateDesktopConfig({ language })}
        options={[
          { value: "auto", label: t("appearance.language.auto") },
          { value: "es", label: t("lang.es") },
          { value: "en", label: t("lang.en") },
        ]}
      />
    </>
  );
}
