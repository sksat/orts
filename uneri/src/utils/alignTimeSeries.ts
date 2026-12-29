/** A single named time series with independent time array. */
export interface NamedTimeSeries {
  label: string;
  t: Float64Array;
  values: Float64Array;
}

/** Result of alignment: shared time array + per-series values (NaN for gaps). */
export interface AlignedMultiSeries {
  /** Merged, sorted, deduplicated time array. */
  t: Float64Array;
  /** One array per input series, same length as t. Missing values are NaN. */
  values: Float64Array[];
  /** Labels in the same order as values[]. */
  labels: string[];
}

/** Check whether `arr` is non-decreasing and contains no NaN. */
function isSortedWithoutNaN(arr: Float64Array): boolean {
  if (arr.length === 0) return true;
  if (Number.isNaN(arr[0])) return false;
  for (let i = 1; i < arr.length; i++) {
    const v = arr[i];
    if (Number.isNaN(v) || v < arr[i - 1]) return false;
  }
  return true;
}

/** Check whether `arr` is strictly increasing (sorted, no duplicates, no NaN). */
function isStrictlyIncreasing(arr: Float64Array): boolean {
  if (arr.length === 0) return true;
  if (Number.isNaN(arr[0])) return false;
  for (let i = 1; i < arr.length; i++) {
    const v = arr[i];
    if (Number.isNaN(v) || v <= arr[i - 1]) return false;
  }
  return true;
}

/** Check whether two Float64Arrays have identical elements. */
function sameFloat64Array(a: Float64Array, b: Float64Array): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

/**
 * Reusable time-axis alignment plan for a group of time arrays.
 *
 * When multiple metrics share the same per-series time arrays (e.g.
 * `MultiChartDataCore` aligning altitude, speed, inclination, ... for the same
 * satellites), building the plan once avoids repeating the time-axis merge for
 * every metric.
 */
export interface TimeAxisPlan {
  /** Merged, sorted, deduplicated time array. */
  t: Float64Array;
  /**
   * For each input series `k`, `indexMaps[k][i]` is the index in `t` for
   * input sample `i`, or `null` when series `k` already matches `t` 1:1.
   */
  indexMaps: (Int32Array | null)[];
}

/**
 * Compute a shared sorted, deduplicated time axis and per-series index mapping.
 * Uses a zero-hash K-way merge when all inputs are sorted without NaN, falling
 * back to Set + sort + Map otherwise.
 */
export function buildTimeAxisPlan(timeArrays: Float64Array[]): TimeAxisPlan {
  const k = timeArrays.length;
  if (k === 0) {
    return { t: new Float64Array(0), indexMaps: [] };
  }

  // Fast path: all series are strictly increasing and share identical timestamps.
  const first = timeArrays[0];
  if (isStrictlyIncreasing(first)) {
    let allIdentical = true;
    for (let s = 1; s < k; s++) {
      if (!sameFloat64Array(first, timeArrays[s])) {
        allIdentical = false;
        break;
      }
    }
    if (allIdentical) {
      const tCopy = new Float64Array(first.length);
      tCopy.set(first);
      return { t: tCopy, indexMaps: new Array<Int32Array | null>(k).fill(null) };
    }
  }

  // Check if all inputs are sorted without NaN for the K-way merge fast path.
  let allSorted = true;
  let totalLen = 0;
  for (let s = 0; s < k; s++) {
    totalLen += timeArrays[s].length;
    if (!isSortedWithoutNaN(timeArrays[s])) {
      allSorted = false;
      break;
    }
  }

  if (allSorted) {
    const tBuf = new Float64Array(totalLen);
    const indexMaps: Int32Array[] = new Array(k);
    const pos = new Int32Array(k);
    for (let s = 0; s < k; s++) {
      indexMaps[s] = new Int32Array(timeArrays[s].length);
    }

    let outLen = 0;
    while (true) {
      let minT = Infinity;
      let hasAny = false;
      for (let s = 0; s < k; s++) {
        const p = pos[s];
        const ts = timeArrays[s];
        if (p < ts.length) {
          const v = ts[p];
          if (!hasAny || v < minT) {
            minT = v;
            hasAny = true;
          }
        }
      }
      if (!hasAny) break;

      const outIdx = outLen++;
      tBuf[outIdx] = minT;

      // Advance every series currently at minT (including in-series duplicates).
      for (let s = 0; s < k; s++) {
        const ts = timeArrays[s];
        const map = indexMaps[s];
        let p = pos[s];
        while (p < ts.length && ts[p] === minT) {
          map[p] = outIdx;
          p++;
        }
        pos[s] = p;
      }
    }

    const t = outLen === totalLen ? tBuf : tBuf.slice(0, outLen);
    return { t, indexMaps };
  }

  // Fallback for unsorted or NaN-containing time arrays.
  const timeSet = new Set<number>();
  for (let s = 0; s < k; s++) {
    const ts = timeArrays[s];
    for (let i = 0; i < ts.length; i++) {
      timeSet.add(ts[i]);
    }
  }
  const sortedTimes = Float64Array.from(timeSet).sort();
  const timeIndex = new Map<number, number>();
  for (let i = 0; i < sortedTimes.length; i++) {
    timeIndex.set(sortedTimes[i], i);
  }
  const indexMaps: Int32Array[] = new Array(k);
  for (let s = 0; s < k; s++) {
    const ts = timeArrays[s];
    const map = new Int32Array(ts.length);
    for (let i = 0; i < ts.length; i++) {
      const idx = timeIndex.get(ts[i]);
      map[i] = idx === undefined ? -1 : idx;
    }
    indexMaps[s] = map;
  }
  return { t: sortedTimes, indexMaps };
}

/** Apply a precomputed `TimeAxisPlan` to one series's value array. */
export function applyTimeAxisPlan(
  plan: TimeAxisPlan,
  seriesIdx: number,
  values: Float64Array,
): Float64Array {
  const map = plan.indexMaps[seriesIdx];
  const out = new Float64Array(plan.t.length);
  if (map === null) {
    if (values.length === out.length) {
      out.set(values);
    } else if (values.length < out.length) {
      out.fill(NaN);
      out.set(values);
    } else {
      out.set(values.subarray(0, out.length));
    }
    return out;
  }
  out.fill(NaN);
  const len = Math.min(map.length, values.length);
  for (let i = 0; i < len; i++) {
    const idx = map[i];
    if (idx >= 0) {
      out[idx] = values[i];
    }
  }
  return out;
}

/**
 * Merge independent time series into a shared time axis.
 *
 * Each input series may have a different time array. The output has a single
 * merged time array with all unique time values (sorted), and each series
 * is filled with NaN where it has no data at a given time point.
 */
export function alignTimeSeries(inputs: NamedTimeSeries[]): AlignedMultiSeries {
  if (inputs.length === 0) {
    return { t: new Float64Array(0), values: [], labels: [] };
  }

  const timeArrays = new Array<Float64Array>(inputs.length);
  const labels = new Array<string>(inputs.length);
  for (let i = 0; i < inputs.length; i++) {
    timeArrays[i] = inputs[i].t;
    labels[i] = inputs[i].label;
  }

  const plan = buildTimeAxisPlan(timeArrays);
  const values = new Array<Float64Array>(inputs.length);
  for (let i = 0; i < inputs.length; i++) {
    values[i] = applyTimeAxisPlan(plan, i, inputs[i].values);
  }

  return { t: plan.t, values, labels };
}
