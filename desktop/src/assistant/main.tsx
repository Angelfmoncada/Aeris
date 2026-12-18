import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { getBridge, inTauri } from "../bridge";
import { OutsideTauri } from "../components/OutsideTauri";
import { AppStoreProvider } from "../state/AppStore";
import "../styles/tokens.css";
import "../styles/base.css";
import "../styles/components.css";
import "../styles/assistant.css";
import { AssistantApp } from "./AssistantApp";

const container = document.getElementById("root");
if (container) {
  if (!inTauri()) document.documentElement.classList.remove("ae-transparent");
  createRoot(container).render(
    <StrictMode>
      {inTauri() ? (
        <AppStoreProvider bridge={getBridge()}>
          <AssistantApp />
        </AppStoreProvider>
      ) : (
        <OutsideTauri />
      )}
    </StrictMode>,
  );
}
