import { describe, expect, it } from "vitest";
import type { UiPoint } from "../bridge/types";
import { anchorOf, clampToViewport, spaceForPlatform, toCssPoint, toCssRect, type OverlayFrame } from "./geometry";
import { initialMarks, MAX_MARKS, marksReducer, nextExpiry, type MarksState } from "./marks";

describe("overlay coordinates", () => {
  it("picks the coordinate space of each platform", () => {
    expect(spaceForPlatform("windows")).toBe("physical");
    expect(spaceForPlatform("linux")).toBe("physical");
    expect(spaceForPlatform("macos")).toBe("logical");
  });

  it("converts physical pixels on a 150% monitor to the right of the primary one (Windows)", () => {
    const frame: OverlayFrame = { originX: 2560, originY: 0, scale: 1.5, space: "physical" };
    expect(toCssPoint({ x: 2710, y: 150 }, frame)).toEqual({ x: 100, y: 100 });
    expect(toCssRect({ x: 2710, y: 150, w: 300, h: 150 }, frame)).toEqual({ x: 100, y: 100, w: 200, h: 100 });
  });

  it("converts global points on a Retina monitor (macOS)", () => {
    // The window reports its origin in physical pixels: 1440 points at scale 2.
    const frame: OverlayFrame = { originX: 2880, originY: 0, scale: 2, space: "logical" };
    expect(toCssPoint({ x: 1540, y: 100 }, frame)).toEqual({ x: 100, y: 100 });
    expect(toCssRect({ x: 1540, y: 100, w: 80, h: 30 }, frame)).toEqual({ x: 100, y: 100, w: 80, h: 30 });
  });

  it("handles monitors at negative coordinates", () => {
    const left: OverlayFrame = { originX: -1920, originY: -200, scale: 1, space: "physical" };
    expect(toCssPoint({ x: -1820, y: -150 }, left)).toEqual({ x: 100, y: 50 });
  });

  it("treats an invalid scale factor as 1", () => {
    for (const scale of [0, -2, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(toCssPoint({ x: 150, y: 60 }, { originX: 100, originY: 10, scale, space: "physical" })).toEqual({
        x: 50,
        y: 50,
      });
    }
  });

  it("anchors on the explicit point, else on the center of the rectangle", () => {
    expect(anchorOf({ point: { x: 1, y: 2 }, rect: { x: 0, y: 0, w: 10, h: 10 } })).toEqual({ x: 1, y: 2 });
    expect(anchorOf({ rect: { x: 10, y: 20, w: 30, h: 40 } })).toEqual({ x: 25, y: 40 });
    expect(anchorOf({})).toBeNull();
  });

  it("keeps labels inside the window", () => {
    const viewport = { w: 1000, h: 600 };
    const size = { w: 200, h: 30 };
    expect(clampToViewport({ x: 950, y: -20 }, size, viewport)).toEqual({ x: 792, y: 8 });
    expect(clampToViewport({ x: 300, y: 200 }, size, viewport)).toEqual({ x: 300, y: 200 });
    expect(clampToViewport({ x: 50, y: 50 }, { w: 2000, h: 900 }, viewport)).toEqual({ x: 8, y: 8 });
  });
});

describe("overlay marks", () => {
  const point = (overrides: Partial<UiPoint> = {}): UiPoint => ({
    style: "pulse",
    ttl_ms: 1000,
    point: { x: 10, y: 10 },
    ...overrides,
  });

  const show = (state: MarksState, params: UiPoint, now: number) =>
    marksReducer(state, { type: "command", command: { method: "ui.point", params }, now });

  it("adds indications and drops them when they expire", () => {
    let state = show(initialMarks, point({ ttl_ms: 1000 }), 0);
    state = show(state, point({ ttl_ms: 3000, style: "highlight" }), 500);
    expect(state.marks.map((m) => [m.id, m.expiresAt])).toEqual([
      [1, 1000],
      [2, 3500],
    ]);
    expect(nextExpiry(state, 600)).toBe(400);
    const later = marksReducer(state, { type: "expire", now: 1000 });
    expect(later.marks.map((m) => m.id)).toEqual([2]);
    expect(marksReducer(later, { type: "expire", now: 1001 })).toBe(later);
  });

  it("clears everything on ui.clear", () => {
    const state = show(initialMarks, point(), 0);
    const cleared = marksReducer(state, { type: "command", command: { method: "ui.clear" }, now: 1 });
    expect(cleared.marks).toEqual([]);
    expect(nextExpiry(cleared, 1)).toBeNull();
    expect(marksReducer(cleared, { type: "command", command: { method: "ui.clear" }, now: 2 })).toBe(cleared);
  });

  it("keeps at most the newest marks", () => {
    let state = initialMarks;
    for (let i = 0; i < MAX_MARKS + 6; i += 1) state = show(state, point({ ttl_ms: 60_000 }), i);
    expect(state.marks).toHaveLength(MAX_MARKS);
    expect(state.marks[0]?.id).toBe(7);
  });
});
