import { DEFAULT_HOTKEYS } from "../bridge/types";
import { platformOf } from "../lib/platform";
import { useStore } from "../state/AppStore";
import { ConfirmDialog } from "./ConfirmDialog";
import { ControlDialog } from "./ControlDialog";

/** Shows the oldest pending human gate (confirmation or Control authorization), one at a time. */
export function GateDialogs({ compact = false }: { compact?: boolean }) {
  const { state, commands } = useStore();
  const { confirms, controls } = state.dialogs;
  const confirm = confirms[0];
  const control = controls[0];
  if (!confirm && !control) return null;

  const platform = platformOf(state.desktop.info);
  const emergency = state.desktop.config?.hotkeys.emergency_stop ?? DEFAULT_HOTKEYS.emergency_stop;
  const controlFirst = control !== undefined && (confirm === undefined || control.receivedAt <= confirm.receivedAt);

  if (controlFirst) {
    return (
      <ControlDialog
        key={control.requestId}
        pending={control}
        emergencyCombo={emergency}
        platform={platform}
        compact={compact}
        onReply={commands.replyControl}
      />
    );
  }
  if (!confirm) return null;
  return (
    <ConfirmDialog
      key={confirm.params.confirm_id}
      pending={confirm}
      queued={confirms.length - 1 + controls.length}
      compact={compact}
      onReply={commands.replyConfirm}
      onDismiss={commands.dismissExpiredConfirm}
    />
  );
}
