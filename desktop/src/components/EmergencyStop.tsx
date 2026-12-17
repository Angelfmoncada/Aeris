import { DEFAULT_HOTKEYS } from "../bridge/types";
import { useI18n } from "../i18n";
import { formatCombo } from "../lib/keycaps";
import { platformOf } from "../lib/platform";
import { useStore } from "../state/AppStore";
import { Icon } from "./Icon";

/** Always available: cancels the task, releases keys and buttons, revokes Control. */
export function EmergencyStop({ compact = false }: { compact?: boolean }) {
  const { t } = useI18n();
  const { state, commands } = useStore();
  const combo = state.desktop.config?.hotkeys.emergency_stop ?? DEFAULT_HOTKEYS.emergency_stop;
  const hint = t("emergency.hint", { combo: formatCombo(combo, platformOf(state.desktop.info), t) });
  return (
    <button
      type="button"
      className={compact ? "ae-emergency ae-emergency--compact" : "ae-emergency"}
      title={hint}
      aria-label={compact ? t("emergency.label") : undefined}
      onClick={() => void commands.emergencyStop()}
    >
      <Icon name="stop" size={compact ? 16 : 18} />
      {compact ? null : <span>{t("emergency.label")}</span>}
    </button>
  );
}
