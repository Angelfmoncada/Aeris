import { describe, expect, it } from "vitest";
import { hostDisplays, sameMonitor, type MonitorLike } from "./displays";

const monitor = (name: string, x: number, y: number, scaleFactor = 1): MonitorLike => ({
  name,
  position: { x, y },
  scaleFactor,
});

const ids = (list: ReturnType<typeof hostDisplays<MonitorLike>>) => list.map((d) => `${d.id}=${d.monitor.name}`);

describe("hostDisplays", () => {
  it("numbers displays by x, then y, like the host (Windows physical pixels)", () => {
    const list = [
      monitor("\\\\.\\DISPLAY1", 0, 0, 1.5),
      monitor("\\\\.\\DISPLAY2", -1920, 0),
      monitor("\\\\.\\DISPLAY3", 0, 1440),
    ];
    expect(ids(hostDisplays(list, "windows"))).toEqual([
      "d0=\\\\.\\DISPLAY2",
      "d1=\\\\.\\DISPLAY1",
      "d2=\\\\.\\DISPLAY3",
    ]);
  });

  it("orders macOS displays by their global points, not by scaled pixels", () => {
    // Points: Retina at x=1000, external at x=1440. Scaled pixels would invert them (2000 vs 1440).
    const list = [monitor("External", 1440, 0, 1), monitor("Retina", 2000, -1800, 2)];
    expect(ids(hostDisplays(list, "macos"))).toEqual(["d0=Retina", "d1=External"]);
    expect(ids(hostDisplays(list, "windows"))).toEqual(["d0=External", "d1=Retina"]);
  });

  it("recognizes the same monitor across reports", () => {
    expect(sameMonitor(monitor("A", 0, 0), monitor("A", 0, 0, 2))).toBe(true);
    expect(sameMonitor(monitor("A", 0, 0), monitor("A", 10, 0))).toBe(false);
    expect(hostDisplays([], "windows")).toEqual([]);
  });
});
