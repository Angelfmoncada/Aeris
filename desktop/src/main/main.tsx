import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { getBridge, inTauri } from "../bridge";
import { OutsideTauri } from "../components/OutsideTauri";
import { AppStoreProvider } from "../state/AppStore";
import "../styles/tokens.css";
import "../styles/base.css";
import "../styles/components.css";
import "../styles/main.css";
import { MainApp } from "./MainApp";

const container = document.getElementById("root");
if (container) {
  createRoot(container).render(
    <StrictMode>
      {inTauri() ? (
        <AppStoreProvider bridge={getBridge()}>
          <MainApp />
        </AppStoreProvider>
      ) : (
        <OutsideTauri />
      )}
    </StrictMode>,
  );
}
