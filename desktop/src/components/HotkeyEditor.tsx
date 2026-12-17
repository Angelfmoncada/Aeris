import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import {
  DEFAULT_HOTKEYS,
  HOTKEY_ACTIONS,
  type HotkeyAction,
  type HotkeyFailure,
  type HotkeyMap,
  type Platform,
} from "../bridge/types";
import { useI18n, type MessageKey } from "../i18n";
import { comboFromKeyboard, hotkeyProblem, type Modifier } from "../lib/hotkeys";
import { keycapsOf } from "../lib/keycaps";
import { Button } from "./Button";
import { Keycaps } from "./Chips";

interface HotkeyEditorProps {
  hotkeys: HotkeyMap;
  failures: readonly HotkeyFailure[];
  platform: Platform;
  /** Saves the whole map; resolves to false when nothing was saved. */
  onSave: (hotkeys: HotkeyMap) => Promise<boolean>;
}

interface Capture {
  action: HotkeyAction;
  held: Modifier[];
  error: MessageKey | null;
}

/** Records new global shortcuts from real key presses, in the protocol's canonical format. */
export function HotkeyEditor({ hotkeys, failures, platform, onSave }: HotkeyEditorProps) {
  const { t } = useI18n();
  const [capture, setCapture] = useState<Capture | null>(null);
  const [saving, setSaving] = useState(false);
  const captureRef = useRef<HTMLButtonElement>(null);

  const capturingAction = capture?.action ?? null;
  useEffect(() => {
    if (capturingAction !== null) captureRef.current?.focus();
  }, [capturingAction]);

  async function save(next: HotkeyMap) {
    setSaving(true);
    try {
      if (await onSave(next)) setCapture(null);
    } finally {
      setSaving(false);
    }
  }

  function onCaptureKey(event: KeyboardEvent<HTMLButtonElement>, action: HotkeyAction) {
    event.preventDefault();
    event.stopPropagation();
    if (event.repeat || saving) return;
    const plain = !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey;
    if (event.key === "Escape" && plain) {
      setCapture(null);
      return;
    }
    const result = comboFromKeyboard(event);
    if (result.kind === "modifiers") {
      setCapture({ action, held: result.modifiers, error: null });
      return;
    }
    if (result.kind === "unsupported") {
      setCapture({ action, held: [], error: "hotkeys.unsupported" });
      return;
    }
    const problem = hotkeyProblem(result.combo, action, hotkeys);
    if (problem) {
      setCapture({ action, held: [], error: `hotkeys.problem.${problem}` });
      return;
    }
    void save({ ...hotkeys, [action]: result.combo });
  }

  return (
    <div className="ae-hotkeys">
      <ul className="ae-hotkeys__list">
        {HOTKEY_ACTIONS.map((action) => {
          const capturing = capture?.action === action;
          const failure = failures.find((item) => item.action === action);
          return (
            <li key={action} className="ae-hotkeys__row" data-capturing={capturing || undefined}>
              <span className="ae-hotkeys__label" id={`hk-${action}`}>
                {t(`hotkey.${action}`)}
              </span>
              {capturing ? (
                <button
                  ref={captureRef}
                  type="button"
                  className="ae-hotkeys__capture"
                  aria-labelledby={`hk-${action}`}
                  aria-describedby={`hk-${action}-status`}
                  onKeyDown={(event) => onCaptureKey(event, action)}
                  onBlur={() => setCapture(null)}
                >
                  {capture.held.length > 0 ? (
                    <Keycaps combo={capture.held.join("+")} platform={platform} />
                  ) : (
                    <span>{t("hotkeys.capturing")}</span>
                  )}
                </button>
              ) : (
                <>
                  <Keycaps combo={hotkeys[action]} platform={platform} />
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-label={`${t("hotkeys.change")}: ${t(`hotkey.${action}`)}`}
                    disabled={saving}
                    onClick={() => setCapture({ action, held: [], error: null })}
                  >
                    {t("hotkeys.change")}
                  </Button>
                </>
              )}
              <p className="ae-hotkeys__status" id={`hk-${action}-status`} aria-live="polite">
                {capturing && capture.error ? t(capture.error) : null}
                {!capturing && failure
                  ? t("hotkeys.failure", {
                      combo: keycapsOf(failure.combo, platform, t).join("+"),
                      message: failure.message,
                    })
                  : null}
              </p>
            </li>
          );
        })}
      </ul>
      <Button size="sm" variant="ghost" icon="refresh" disabled={saving} onClick={() => void save({ ...DEFAULT_HOTKEYS })}>
        {t("hotkeys.reset")}
      </Button>
    </div>
  );
}
