/**
 * Coordinate conversion for the pointing overlay. `UiPoint` coordinates are physical screen pixels
 * on Windows and global points (logical) on macOS. Each overlay window covers one monitor; its
 * outer position is reported in physical pixels and its scale factor maps physical to CSS pixels.
 */
import type { Platform, Point, Rect, UiPoint } from "../bridge/types";

export type CoordinateSpace = "physical" | "logical";

export interface OverlayFrame {
  /** Outer position of the overlay window, physical pixels. */
  originX: number;
  originY: number;
  /** Window scale factor (physical pixels per CSS pixel). */
  scale: number;
  /** Space of the incoming coordinates. */
  space: CoordinateSpace;
}

export function spaceForPlatform(platform: Platform): CoordinateSpace {
  return platform === "macos" ? "logical" : "physical";
}

function safeScale(scale: number): number {
  return Number.isFinite(scale) && scale > 0 ? scale : 1;
}

/** Converts a screen point into CSS pixels relative to the overlay window. */
export function toCssPoint(point: Point, frame: OverlayFrame): Point {
  const scale = safeScale(frame.scale);
  if (frame.space === "physical") {
    return { x: (point.x - frame.originX) / scale, y: (point.y - frame.originY) / scale };
  }
  return { x: point.x - frame.originX / scale, y: point.y - frame.originY / scale };
}

/** Converts a screen rectangle into CSS pixels relative to the overlay window. */
export function toCssRect(rect: Rect, frame: OverlayFrame): Rect {
  const scale = safeScale(frame.scale);
  const origin = toCssPoint({ x: rect.x, y: rect.y }, frame);
  const factor = frame.space === "physical" ? 1 / scale : 1;
  return { x: origin.x, y: origin.y, w: rect.w * factor, h: rect.h * factor };
}

/** The point an indication refers to: its explicit point, else the center of its rectangle. */
export function anchorOf(mark: Pick<UiPoint, "point" | "rect">): Point | null {
  if (mark.point) return mark.point;
  if (mark.rect) return { x: mark.rect.x + mark.rect.w / 2, y: mark.rect.y + mark.rect.h / 2 };
  return null;
}

/** Keeps a label box inside the viewport (CSS pixels). */
export function clampToViewport(
  point: Point,
  size: { w: number; h: number },
  viewport: { w: number; h: number },
  margin = 8,
): Point {
  const maxX = Math.max(margin, viewport.w - size.w - margin);
  const maxY = Math.max(margin, viewport.h - size.h - margin);
  return {
    x: Math.min(Math.max(point.x, margin), maxX),
    y: Math.min(Math.max(point.y, margin), maxY),
  };
}
