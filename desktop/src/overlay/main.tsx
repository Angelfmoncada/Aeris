import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { getBridge, inTauri } from "../bridge";
import { OutsideTauri } from "../components/OutsideTauri";
import "../styles/tokens.css";
import "../styles/base.css";
import "../styles/overlay.css";
import { OverlayApp } from "./OverlayApp";

const container = document.getElementById("root");
if (container) {
  if (!inTauri()) document.documentElement.classList.remove("ae-transparent");
  createRoot(container).render(
    <StrictMode>{inTauri() ? <OverlayApp bridge={getBridge()} /> : <OutsideTauri />}</StrictMode>,
  );
}
