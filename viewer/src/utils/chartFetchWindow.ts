import type { FetchWindow, TimeRange } from "@sksat/uneri";
import { type ChartPlayback, chartCursorTime } from "./chartCursorTime.js";

/** The playback state that decides which interval of the data a chart needs. */
export interface ChartFetchPlayback extends ChartPlayback {
  /** Seconds of data played back per second. */
  speed: number;
}

/**
 * Seconds of playback one interval lasts at least, so that an answer from the
 * worker arrives before the cursor has left the interval it is for.
 */
const MIN_STEP_WALL_SECONDS = 1;

/**
 * The interval of a chart's data to fetch so that the last `timeRange` seconds
 * before the playback time can be cut from it, or null to follow the newest
 * sample.
 *
 * At rest it is exactly that range, so all the points the worker returns are
 * shown. While playing it moves in steps, so playback refetches once per step
 * rather than every frame, and reaches at least one step past the playback
 * time: while the next interval is being fetched, playback is still inside this
 * one.
 */
export function chartFetchWindow(
  playback: ChartFetchPlayback,
  timeRange: TimeRange,
): FetchWindow | null {
  const cursor = chartCursorTime(playback);
  if (cursor === undefined || timeRange === null) return null;
  if (!playback.isPlaying) return { tMin: cursor - timeRange, tMax: cursor };
  const step = Math.max(timeRange / 4, playback.speed * MIN_STEP_WALL_SECONDS);
  const start = Math.floor(cursor / step) * step;
  // The product can round to just above the cursor.
  return { tMin: Math.min(start, cursor) - timeRange, tMax: start + 2 * step };
}
