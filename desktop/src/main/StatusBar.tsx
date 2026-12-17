import { TaskControls } from "../components/Controls";
import { EmergencyStop } from "../components/EmergencyStop";
import { ActivityIndicators, EngineLink } from "../components/StatusIndicators";
import { useI18n } from "../i18n";
import { useStore } from "../state/AppStore";
import { activeTask } from "../state/tasks";

/** Always visible: engine link, capture/microphone/Control indicators, task controls, emergency stop. */
export function StatusBar() {
  const { t } = useI18n();
  const { state } = useStore();
  const task = activeTask(state.tasks, state.agent);
  return (
    <footer className="ae-statusbar" aria-label={t("status.region")}>
      <EngineLink host={state.host} />
      <ActivityIndicators host={state.host} />
      <div className="ae-statusbar__spacer" />
      {task ? (
        <div className="ae-statusbar__task">
          <span className="ae-statusbar__tasktext" title={task.text}>
            {task.text}
          </span>
          <TaskControls task={task} />
        </div>
      ) : null}
      <EmergencyStop />
    </footer>
  );
}
