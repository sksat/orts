import { describe, expect, it } from "vitest";
import { chartFetchWindow } from "./chartFetchWindow.js";

describe("chartFetchWindow", () => {
  it("follows the newest sample while live, and over the whole history", () => {
    expect(chartFetchWindow(undefined, 300)).toBeNull();
    expect(chartFetchWindow(200, null)).toBeNull();
  });

  it("covers the range up to the cursor, and at least a quarter of it ahead", () => {
    for (let cursor = -500; cursor <= 1000; cursor += 12.5) {
      const window = chartFetchWindow(cursor, 300);
      expect(window?.tMin).toBeLessThanOrEqual(cursor - 300);
      expect(window?.tMax).toBeGreaterThanOrEqual(cursor + 75);
    }
  });

  it("moves once per quarter of the range", () => {
    const windows = new Set<string>();
    for (let cursor = 0; cursor < 300; cursor += 0.5) {
      windows.add(JSON.stringify(chartFetchWindow(cursor, 300)));
    }
    expect(windows.size).toBe(4);
  });
});
