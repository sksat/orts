import type { FetchWindow, TimeRange } from "@sksat/uneri";

/**
 * The interval of a chart's data to fetch so that `[cursor - timeRange, cursor]`
 * can be cut from it, or null to follow the newest sample.
 *
 * The interval moves in steps of a quarter of the range, so playback refetches
 * once per step rather than every frame. It reaches at least one step past the
 * cursor: while the next interval is being fetched, the cursor is still inside
 * this one.
 */
export function chartFetchWindow(
  cursor: number | undefined,
  timeRange: TimeRange,
): FetchWindow | null {
  if (cursor === undefined || timeRange === null) return null;
  const step = timeRange / 4;
  const start = Math.floor(cursor / step) * step;
  return { tMin: start - timeRange, tMax: start + 2 * step };
}
