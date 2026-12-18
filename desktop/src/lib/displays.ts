/**
 * Display ids as the host names them. The protocol orders displays by x, then by y, and numbers
 * them "d0", "d1", … in the host's own space: physical pixels on Windows, global points on macOS
 * (see native/aeris-platform-windows display.rs and aeris-platform-macos coords.rs).
 */
import type { Platform } from "../bridge/types";

/** The parts of a Tauri `Monitor` the ordering needs. */
export interface MonitorLike {
  name: string | null;
  /** Top-left corner, physical pixels. */
  position: { x: number; y: number };
  scaleFactor: number;
}

export interface HostDisplay<T extends MonitorLike> {
  id: string;
  monitor: T;
}

function originInHostSpace(monitor: MonitorLike, platform: Platform): { x: number; y: number } {
  if (platform !== "macos") return monitor.position;
  // Tauri reports macOS positions as global points times the display's scale factor.
  const scale = Number.isFinite(monitor.scaleFactor) && monitor.scaleFactor > 0 ? monitor.scaleFactor : 1;
  return { x: monitor.position.x / scale, y: monitor.position.y / scale };
}

/** Pairs each monitor with the id the host gives it. */
export function hostDisplays<T extends MonitorLike>(monitors: readonly T[], platform: Platform): HostDisplay<T>[] {
  return monitors
    .map((monitor) => ({ monitor, origin: originInHostSpace(monitor, platform) }))
    .sort((a, b) => a.origin.x - b.origin.x || a.origin.y - b.origin.y)
    .map(({ monitor }, index) => ({ id: `d${index}`, monitor }));
}

/** True when two reports describe the same monitor (Tauri returns fresh objects each time). */
export function sameMonitor(a: MonitorLike, b: MonitorLike): boolean {
  return a.name === b.name && a.position.x === b.position.x && a.position.y === b.position.y;
}
