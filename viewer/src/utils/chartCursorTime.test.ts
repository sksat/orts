import { describe, expect, it, vi } from "vitest";
import { chartCursorTime } from "./chartCursorTime.js";

// uneri's bundle constructs its Workers from `Worker`, which happy-dom lacks.
vi.hoisted(() => vi.stubGlobal("Worker", class {}));

describe("chartCursorTime", () => {
  it("follows the newest sample while live", () => {
    expect(chartCursorTime({ isLive: true, isPlaying: false, currentTime: 20.2 })).toBeUndefined();
  });

  it("is the exact time at rest", () => {
    expect(chartCursorTime({ isLive: false, isPlaying: false, currentTime: 20.2 })).toBe(20.2);
  });

  it("moves in 0.5 s steps while playing", () => {
    expect(chartCursorTime({ isLive: false, isPlaying: true, currentTime: 20.2 })).toBe(20);
    expect(chartCursorTime({ isLive: false, isPlaying: true, currentTime: 20.3 })).toBe(20.5);
  });
});
