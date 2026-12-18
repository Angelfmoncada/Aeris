import { useState } from "react";
import { EngineBanner } from "../components/Banners";
import { GateDialogs } from "../components/GateDialogs";
import { NoticeStack } from "../components/NoticeStack";
import { useI18n } from "../i18n";
import { useStore } from "../state/AppStore";
import { Onboarding } from "./onboarding/Onboarding";
import { Sidebar, type View } from "./Sidebar";
import { StatusBar } from "./StatusBar";
import { TitleBar } from "./TitleBar";
import { ConversationView } from "./views/conversation/ConversationView";
import { HistoryView } from "./views/HistoryView";
import { SettingsView } from "./views/settings/SettingsView";
import { TasksView } from "./views/TasksView";

function CurrentView({ view }: { view: View }) {
  switch (view) {
    case "conversation":
      return <ConversationView />;
    case "tasks":
      return <TasksView />;
    case "history":
      return <HistoryView />;
    case "settings":
      return <SettingsView />;
  }
}

/** Main window: onboarding on first run, then navigation, views, status bar and human gates. */
export function MainApp() {
  const { t } = useI18n();
  const { state } = useStore();
  const [view, setView] = useState<View>("conversation");
  const config = state.desktop.config;

  let body;
  if (config === null) {
    body = <p className="ae-placeholder ae-placeholder--center">{t("common.loading")}</p>;
  } else if (!config.onboarding_done) {
    body = <Onboarding />;
  } else {
    body = (
      <div className="ae-shell">
        <Sidebar view={view} onNavigate={setView} />
        <div className="ae-main">
          <EngineBanner />
          <CurrentView view={view} />
        </div>
      </div>
    );
  }

  return (
    <div className="ae-app">
      <TitleBar />
      <div className="ae-app__body">{body}</div>
      <StatusBar />
      <NoticeStack />
      <GateDialogs />
    </div>
  );
}
