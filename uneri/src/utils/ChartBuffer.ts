import type { ChartDataMap } from "../types.js";

/**
 * Column-oriented ring buffer for real-time chart display.
 *
 * Stores time-series data as Float64Arrays keyed by column name,
 * matching the ChartDataMap shape expected by uPlot. Supports
 * efficient append and left-trim operations.
 *
 * Used as a DuckDB bypass: during live streaming, data flows
 * directly from WebSocket → ChartBuffer → uPlot.setData().
 */
export class ChartBuffer {
  private _columns: string[];
  private _arrays: Float64Array[];
  private _tArray: Float64Array;
  private _length = 0;
  private _capacity: number;

  /**
   * @param columns Column names (must include "t" as the time axis).
   * @param capacity Maximum number of points before oldest are dropped.
   */
  constructor(columns: string[], capacity: number) {
    const tIndex = columns.indexOf("t");
    if (tIndex === -1) {
      throw new Error('ChartBuffer: columns must include "t"');
    }
    this._columns = columns;
    this._capacity = capacity;
    this._arrays = new Array(columns.length);
    for (let i = 0; i < columns.length; i++) {
      this._arrays[i] = new Float64Array(capacity);
    }
    this._tArray = this._arrays[tIndex];
  }

  get length(): number {
    return this._length;
  }

  get capacity(): number {
    return this._capacity;
  }

  get columns(): readonly string[] {
    return this._columns;
  }

  /**
   * Append a single row of values.
   * @param values Object with a value for each column name.
   */
  push(values: Record<string, number>): void {
    if (this._length >= this._capacity) {
      this._trimOldest();
    }
    const idx = this._length;
    const cols = this._columns;
    const arrays = this._arrays;
    for (let i = 0; i < cols.length; i++) {
      arrays[i][idx] = values[cols[i]] ?? 0;
    }
    this._length = idx + 1;
  }

  /**
   * Append multiple rows at once.
   * @param rows Array of value objects, one per row.
   */
  pushMany(rows: Record<string, number>[]): void {
    const cols = this._columns;
    const arrays = this._arrays;
    const numCols = cols.length;
    const capacity = this._capacity;
    for (let r = 0; r < rows.length; r++) {
      if (this._length >= capacity) {
        this._trimOldest();
      }
      const row = rows[r];
      const idx = this._length;
      for (let c = 0; c < numCols; c++) {
        arrays[c][idx] = row[cols[c]] ?? 0;
      }
      this._length = idx + 1;
    }
  }

  /**
   * Get a snapshot of the current data as ChartDataMap.
   * Returns subarray views (zero-copy) into the internal buffers.
   */
  toChartData(): ChartDataMap {
    const result: Record<string, Float64Array> = {};
    const cols = this._columns;
    const arrays = this._arrays;
    const len = this._length;
    for (let i = 0; i < cols.length; i++) {
      result[cols[i]] = arrays[i].subarray(0, len);
    }
    return result as ChartDataMap;
  }

  /**
   * Get a windowed view of data for a specific time range.
   * Returns subarray views (zero-copy) for points where tMin <= t <= tMax.
   */
  getWindow(tMin: number, tMax: number): ChartDataMap {
    const start = this._lowerBound(this._tArray, tMin);
    const end = this._upperBound(this._tArray, tMax);
    const result: Record<string, Float64Array> = {};
    const cols = this._columns;
    const arrays = this._arrays;
    for (let i = 0; i < cols.length; i++) {
      result[cols[i]] = arrays[i].subarray(start, end);
    }
    return result as ChartDataMap;
  }

  /** Clear all data. */
  clear(): void {
    this._length = 0;
  }

  /** The latest time value, or -Infinity if empty. */
  get latestT(): number {
    if (this._length === 0) return -Infinity;
    return this._tArray[this._length - 1];
  }

  /** The earliest time value, or Infinity if empty. */
  get earliestT(): number {
    if (this._length === 0) return Infinity;
    return this._tArray[0];
  }

  /** Drop the oldest half of the data when capacity is reached. */
  private _trimOldest(): void {
    const keep = Math.floor(this._length / 2);
    const drop = this._length - keep;
    const arrays = this._arrays;
    for (let i = 0; i < arrays.length; i++) {
      arrays[i].copyWithin(0, drop, this._length);
    }
    this._length = keep;
  }

  /** Binary search: first index where arr[i] >= value. */
  private _lowerBound(arr: Float64Array, value: number): number {
    let lo = 0;
    let hi = this._length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (arr[mid] < value) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  /** Binary search: first index where arr[i] > value. */
  private _upperBound(arr: Float64Array, value: number): number {
    let lo = 0;
    let hi = this._length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (arr[mid] <= value) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }
}
