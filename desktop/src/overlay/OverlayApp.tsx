import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useReducer, useState } from "react";
import { collectUnlisteners, type Bridge } from "../bridge/client";
import type { Platform } from "../bridge/types";
import { usePrefersReducedMotion } from "../lib/hooks";
import { platformOf } from "../lib/platform";
import { anchorOf, clampToViewport, spaceForPlatform, toCssPoint, toCssRect, type OverlayFrame } from "./geometry";
import { initialMarks, marksReducer, nextExpiry, type Mark } from "./marks";

const LABEL_MAX_W = 280;
const LABEL_H = 30;

/** Outer position and scale factor of this overlay window, kept current while it moves. */
function useFrame(platform: Platform): OverlayFrame | null {
  const [frame, setFrame] = useState<OverlayFrame | null>(null);
  useEffect(() => {
    const appWindow = getCurrentWindow();
    const space = spaceForPlatform(platform);
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    const refresh = () => {
      Promise.all([appWindow.outerPosition(), appWindow.scaleFactor()]).then(
        ([position, scale]) => {
          if (!disposed) setFrame({ originX: position.x, originY: position.y, scale, space });
        },
        () => undefined,
      );
    };
    refresh();
    for (const subscribe of [appWindow.onMoved, appWindow.onScaleChanged, appWindow.onResized]) {
      subscribe.call(appWindow, refresh).then(
        (unlisten) => {
          if (disposed) unlisten();
          else unlisteners.push(unlisten);
        },
        () => undefined,
      );
    }
    return () => {
      disposed = true;
      for (const unlisten of unlisteners.splice(0)) unlisten();
    };
  }, [platform]);
  return frame;
}

function labelPosition(x: number, y: number, label: string) {
  const width = Math.min(LABEL_MAX_W, 24 + label.length * 7.5);
  const viewport = { w: window.innerWidth, h: window.innerHeight };
  return clampToViewport({ x: x + 14, y: y - LABEL_H - 10 }, { w: width, h: LABEL_H }, viewport);
}

function MarkView({ mark, frame, still }: { mark: Mark; frame: OverlayFrame; still: boolean }) {
  const anchor = anchorOf(mark);
  if (!anchor) return null;
  const point = toCssPoint(anchor, frame);
  const rect = mark.rect ? toCssRect(mark.rect, frame) : null;
  const label = mark.label ? labelPosition(rect ? rect.x : point.x, rect ? rect.y : point.y, mark.label) : null;
  const motion = still ? " ae-mark--still" : "";

  return (
    <div className={`ae-mark ae-mark--${mark.style}${motion}`}>
      {rect && (mark.style === "highlight" || mark.style === "intent") ? (
        <div className="ae-mark__rect" style={{ left: rect.x, top: rect.y, width: rect.w, height: rect.h }} />
      ) : null}
      {mark.style === "pointer" ? (
        <svg className="ae-mark__pointer" style={{ left: point.x, top: point.y }} width="28" height="28" viewBox="0 0 28 28">
          <path d="M3 2 L24 13 L14.5 15.5 L10.5 25 Z" />
        </svg>
      ) : null}
      {mark.style === "pulse" || (mark.style === "intent" && !rect) || (mark.style === "highlight" && !rect) ? (
        <div className="ae-mark__ring" style={{ left: point.x, top: point.y }} />
      ) : null}
      {label && mark.label ? (
        <div className="ae-mark__label" style={{ left: label.x, top: label.y, maxWidth: LABEL_MAX_W }}>
          {mark.label}
        </div>
      ) : null}
    </div>
  );
}

/**
 * Pointing layer over one monitor: draws `ui.point` indications until they expire and clears
 * them on `ui.clear`. It never takes input (the window ignores the cursor).
 */
export function OverlayApp({ bridge }: { bridge: Bridge }) {
  const [state, dispatch] = useReducer(marksReducer, initialMarks);
  // Overlay windows may call no shell command (not even app_info): the platform comes from the
  // webview itself, which is enough to tell Windows coordinates from macOS ones.
  const [platform] = useState<Platform>(() => platformOf(null));
  const frame = useFrame(platform);
  const still = usePrefersReducedMotion();

  useEffect(
    () =>
      collectUnlisteners(
        [bridge.onOverlay((command) => dispatch({ type: "command", command, now: Date.now() }))],
        () => undefined,
      ),
    [bridge],
  );

  useEffect(() => {
    const wait = nextExpiry(state, Date.now());
    if (wait === null) return undefined;
    const timer = window.setTimeout(() => dispatch({ type: "expire", now: Date.now() }), wait + 16);
    return () => window.clearTimeout(timer);
  }, [state]);

  if (!frame) return null;
  return (
    <div className="ae-overlay" aria-hidden="true">
      {state.marks.map((mark) => (
        <MarkView key={mark.id} mark={mark} frame={frame} still={still} />
      ))}
    </div>
  );
}
