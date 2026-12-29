import { type ChartDataMap, lowerBound, upperBound } from "@sksat/uneri";
import type { MultiSeriesData } from "../hooks/buildMultiChartData.js";

/** An interval of simulation time [s], both ends included. */
export interface TimeInterval {
  tMin: number;
  tMax: number;
}

/** How many of the times `t`, in ascending order, are within `range`. */
export function countInRange(t: Float64Array, { tMin, tMax }: TimeInterval): number {
  return upperBound(t, tMax, 0, t.length) - lowerBound(t, tMin, 0, t.length);
}

/** Time a line through samples at `t` spans within `range` [s]. */
function drawnWithin(t: Float64Array, { tMin, tMax }: TimeInterval): number {
  if (t.length < 2) return 0;
  return Math.max(Math.min(t[t.length - 1], tMax) - Math.max(t[0], tMin), 0);
}

/** Share of the time drawn that a difference has to exceed to count. */
const TOLERANCE = 0.01;

/**
 * The candidate whose line shows the most of `range`: the longest stretch of it,
 * then the most samples. The earliest wins a tie, also where none has a line
 * there. `times` gives a candidate's times, in ascending order.
 */
export function fullestInRange<T>(
  candidates: (T | null)[],
  times: (candidate: T) => Float64Array,
  range: TimeInterval,
): T | null {
  let fullest: { candidate: T; drawn: number; samples: number } | null = null;
  for (const candidate of candidates) {
    if (candidate === null) continue;
    const t = times(candidate);
    const drawn = drawnWithin(t, range);
    const samples = drawn > 0 ? countInRange(t, range) : 0;
    const isFuller =
      fullest === null ||
      drawn * (1 - TOLERANCE) > fullest.drawn ||
      (fullest.drawn * (1 - TOLERANCE) <= drawn && samples > fullest.samples);
    if (isFuller) fullest = { candidate, drawn, samples };
  }
  return fullest?.candidate ?? null;
}

/** What DuckDB answered for a zoom: the samples of `range`, and the next on each side. */
export interface ZoomAnswer<T> {
  range: TimeInterval;
  data: T;
}

/**
 * Whether `answer` has every row of its range. DuckDB gets the rows of a satellite
 * in the order of time, so one with a sample past the range was given after all of
 * those came. `endOf` gives the time up to which every satellite has samples.
 */
export function hasWholeRange<T>(
  answer: ZoomAnswer<T> | null,
  endOf: (data: T) => number,
): boolean {
  return answer !== null && endOf(answer.data) > answer.range.tMax;
}

/**
 * The time up to which `chart` has the samples of all `satellites`: the last one of
 * the satellite that ends first, as the rows of one can come before another's. It
 * is -Infinity while one has none in `range`: the server may still send them.
 */
export function commonEnd(
  { t, values }: MultiSeriesData,
  satellites: number,
  range: TimeInterval,
): number {
  // A chart leaves out a satellite without any sample.
  if (values.length < satellites) return -Infinity;
  const ends = values.map((series) => {
    const times = t.filter((_, i) => !Number.isNaN(series[i]));
    return countInRange(times, range) > 0 ? (times.at(-1) ?? -Infinity) : -Infinity;
  });
  return Math.min(...ends);
}

/**
 * What to draw a chart zoomed to `range` from: the answer for that range, or, while
 * there is none or it is empty, the fullest of what is held.
 */
export function dataForZoom<T>(
  range: TimeInterval,
  answer: ZoomAnswer<T> | null,
  held: (T | null)[],
  times: (data: T) => Float64Array,
): T | null {
  if (answer?.range === range && countInRange(times(answer.data), range) > 0) return answer.data;
  return fullestInRange([answer?.data ?? null, ...held], times, range);
}

/** The samples of `data` in `range` and the next on each side, without a copy. */
export function samplesAround(data: ChartDataMap, { tMin, tMax }: TimeInterval): ChartDataMap {
  const { t } = data;
  const start = Math.max(lowerBound(t, tMin, 0, t.length) - 1, 0);
  const end = Math.min(upperBound(t, tMax, 0, t.length) + 1, t.length);
  const around: ChartDataMap = { t: t.subarray(start, end) };
  for (const [name, values] of Object.entries(data)) around[name] = values.subarray(start, end);
  return around;
}
