import { describe, expect, it, vi } from "vitest";
import { chartFetchWindow } from "./chartFetchWindow.js";

// uneri's bundle constructs its Workers from `Worker`, which happy-dom lacks.
vi.hoisted(() => vi.stubGlobal("Worker", class {}));

const paused = (currentTime: number) => ({
  isLive: false,
  isPlaying: false,
  currentTime,
  speed: 100,
});
const playing = (currentTime: number, speed: number) => ({
  isLive: false,
  isPlaying: true,
  currentTime,
  speed,
});

describe("chartFetchWindow", () => {
  it("follows the newest sample while live, and over the whole history", () => {
    expect(chartFetchWindow({ ...paused(200), isLive: true }, 300)).toBeNull();
    expect(chartFetchWindow(paused(200), null)).toBeNull();
  });

  it("covers the range up to the cursor, and at least a quarter of it ahead", () => {
    for (let cursor = -500; cursor <= 1000; cursor += 12.5) {
      const window = chartFetchWindow(paused(cursor), 300);
      expect(window?.tMin).toBeLessThanOrEqual(cursor - 300);
      expect(window?.tMax).toBeGreaterThanOrEqual(cursor + 75);
    }
  });

  it("covers the range when a step boundary rounds above the cursor", () => {
    // 34 * (0.1 / 4) is 0.8500000000000001.
    expect(chartFetchWindow(paused(0.85), 0.1)?.tMin).toBeLessThanOrEqual(0.85 - 0.1);
  });

  it("moves once per quarter of the range", () => {
    const windows = new Set<string>();
    for (let cursor = 0; cursor < 300; cursor += 0.5) {
      windows.add(JSON.stringify(chartFetchWindow(playing(cursor, 1), 300)));
    }
    expect(windows.size).toBe(4);
  });

  it("reaches a second of playback ahead of a fast replay of a short range", () => {
    for (let cursor = 0; cursor <= 1000; cursor += 5) {
      const window = chartFetchWindow(playing(cursor, 100), 10);
      expect(window?.tMin).toBeLessThanOrEqual(cursor - 10);
      expect(window?.tMax).toBeGreaterThanOrEqual(cursor + 100);
    }
  });
});
