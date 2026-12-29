import { useEffect, useRef } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";

/**
 * Custom y-axis range function that prevents uPlot's axis split function
 * from crashing with near-constant data.
 *
 * When all y-values are nearly identical, the default range calculation
 * produces such a tiny axis range that the tick generation loop tries to
 * create an impossibly large array (RangeError: Invalid array length).
 *
 * Enforces a minimum visible range proportional to the data's magnitude.
 */
export function safeYRange(
  _u: uPlot,
  dataMin: number,
  dataMax: number,
  _scaleKey: string,
): uPlot.Range.MinMax {
  let min = dataMin;
  let max = dataMax;
  const delta = max - min;
  const magnitude = Math.max(Math.abs(min), Math.abs(max));
  // Guard: expand near-zero deltas to prevent uPlot's axis tick generator
  // from creating impossibly large arrays (RangeError).
  const minDelta = Math.max(magnitude * 1e-4, 1e-9);

  if (delta < minDelta) {
    const center = (min + max) / 2;
    const pad = minDelta / 2;
    min = center - pad;
    max = center + pad;
  }

  // Delegate to uPlot's built-in range calculation for nice-number rounding.
  // false = no soft limits at 0; axis tightly wraps the data.
  return uPlot.rangeNum(min, max, 0.1, false);
}

/**
 * Convert Float64Array to a regular array, replacing NaN with null.
 *
 * uPlot cannot recognise NaN inside Float64Array as gaps — it only handles
 * null/undefined in plain arrays.  alignTimeSeries() returns Float64Array
 * with NaN for missing points, so this bridge is needed before handing
 * the data to uPlot.
 */
export function float64NanToNull(arr: Float64Array): (number | null)[] {
  const out: (number | null)[] = new Array(arr.length);
  for (let i = 0; i < arr.length; i++) {
    out[i] = Number.isNaN(arr[i]) ? null : arr[i];
  }
  return out;
}

/**
 * Pass a Float64Array straight through to uPlot when it contains no NaN gaps
 * (zero-copy), falling back to `float64NanToNull` only when NaN is present.
 */
function toUPlotSeriesData(arr: Float64Array): Float64Array | (number | null)[] {
  for (let i = 0; i < arr.length; i++) {
    if (Number.isNaN(arr[i])) {
      return float64NanToNull(arr);
    }
  }
  return arr;
}

function isMultiSeriesMode(
  multiData: MultiSeriesData | null | undefined,
): multiData is MultiSeriesData {
  return Boolean(multiData && multiData.series.length > 0);
}

function resolvePlotData(
  data: [Float64Array, Float64Array] | null | undefined,
  multiData: MultiSeriesData | null | undefined,
): uPlot.AlignedData | null {
  if (isMultiSeriesMode(multiData)) {
    if (multiData.t.length >= 2) {
      return [multiData.t, ...multiData.values.map(toUPlotSeriesData)] as uPlot.AlignedData;
    }
    return null;
  }
  if (data && data[0].length >= 2) {
    // uPlot takes a leading NaN as both ends of the y range and draws nothing.
    const y = toUPlotSeriesData(data[1]);
    return y === data[1] ? data : ([data[0], y] as uPlot.AlignedData);
  }
  return null;
}

function resolveSeriesConfig(
  multiData: MultiSeriesData | null | undefined,
  yLabel: string,
  color: string,
  spanGaps: boolean,
): uPlot.Series[] {
  if (isMultiSeriesMode(multiData)) {
    return buildMultiSeriesConfig(multiData.series, spanGaps);
  }
  return [{}, { label: yLabel, stroke: color, width: 1.5 }];
}

function emptyAlignedData(seriesCount: number): uPlot.AlignedData {
  return Array.from({ length: seriesCount }, () => new Float64Array(0)) as uPlot.AlignedData;
}

function computeSeriesStructureKey(multiData: MultiSeriesData | null | undefined): string {
  if (!multiData || multiData.series.length === 0) return "";
  let key = "";
  for (let i = 0; i < multiData.series.length; i++) {
    const s = multiData.series[i];
    if (i > 0) key += "\x1f";
    key += `${s.label}\0${s.color}`;
  }
  return key;
}

/** Configuration for a single series in a multi-series chart. */
export interface SeriesConfig {
  label: string;
  color: string;
}

/** Multi-series data: shared x-axis + multiple y arrays. */
export interface MultiSeriesData {
  /** Shared time axis. */
  t: Float64Array;
  /** One Float64Array per series (NaN for gaps). */
  values: Float64Array[];
  /** Config for each series (same order as values[]). */
  series: SeriesConfig[];
}

/**
 * Compute Grafana-style legend isolation visibility.
 *
 * Click a series → isolate (show only that series).
 * Click the already-isolated series → show all.
 *
 * @param clickedIndex 1-based uPlot series index (0 = x-axis, ignored)
 * @param currentShow  Current visibility, indexed 0..N where 0 is x-axis
 * @returns New visibility array (same length as currentShow)
 */
export function computeLegendIsolation(clickedIndex: number, currentShow: boolean[]): boolean[] {
  if (clickedIndex < 1 || clickedIndex >= currentShow.length) return currentShow;

  const isAlreadyIsolated = currentShow.every(
    (show, i) => i === 0 || (i === clickedIndex ? show : !show),
  );

  if (isAlreadyIsolated) {
    return currentShow.map(() => true);
  }

  return currentShow.map((_, i) => i === 0 || i === clickedIndex);
}

/**
 * Build uPlot series config array from SeriesConfig[].
 *
 * spanGaps is enabled by default because aligned multi-series data contains
 * null gaps (from float64NanToNull) at time points where a series has no
 * value, and each satellite's line should stay continuous across the instants
 * where another one happened to be sampled.
 *
 * A caller whose gaps mean "no value exists here" rather than "no sample
 * lands here" passes `spanGaps: false`, so the line breaks instead of
 * stating a value that was never computed.
 */
export function buildMultiSeriesConfig(configs: SeriesConfig[], spanGaps = true): uPlot.Series[] {
  const result: uPlot.Series[] = [{}]; // x-axis placeholder
  for (const cfg of configs) {
    result.push({
      label: cfg.label,
      stroke: cfg.color,
      width: 1.5,
      spanGaps,
    });
  }
  return result;
}

/**
 * Attach Grafana-style legend click behavior to a uPlot chart.
 * Intercepts clicks on legend entries in the capture phase to prevent
 * uPlot's default toggle, then applies isolation logic.
 */
function attachLegendIsolation(chart: uPlot): void {
  const legend = chart.root.querySelector(".u-legend");
  if (!legend) return;

  legend.addEventListener(
    "click",
    (e) => {
      const target = (e.target as HTMLElement).closest(".u-series");
      if (!target) return;

      const entries = Array.from(legend.querySelectorAll(".u-series"));
      const clickedIdx = entries.indexOf(target as Element);
      if (clickedIdx < 1) return;

      // Prevent uPlot's default series toggle
      e.stopPropagation();

      const currentShow = chart.series.map((s) => s.show !== false);
      const newShow = computeLegendIsolation(clickedIdx, currentShow);

      for (let i = 1; i < chart.series.length; i++) {
        if (currentShow[i] !== newShow[i]) {
          chart.setSeries(i, { show: newShow[i] });
        }
      }
    },
    { capture: true },
  );
}

/** A range of the x axis. */
interface XRange {
  min: number;
  max: number;
}

/** The value the line of a series has at `x`, null where none is drawn. */
function lineAt(
  xs: ArrayLike<number>,
  ys: ArrayLike<number | null | undefined>,
  x: number,
  spanGaps: boolean,
): number | null {
  let b = 0;
  for (let end = xs.length; b < end; ) {
    const mid = (b + end) >>> 1;
    if (xs[mid] < x) b = mid + 1;
    else end = mid;
  }
  let a = b - 1;
  if (spanGaps) {
    while (a >= 0 && ys[a] == null) a--;
    while (b < xs.length && ys[b] == null) b++;
  }
  const [ya, yb] = [ys[a], ys[b]];
  if (ya == null || yb == null) return null;
  return ya + ((x - xs[a]) / (xs[b] - xs[a])) * (yb - ya);
}

/**
 * `min` and `max` of the samples uPlot scales the y axis to, widened to where
 * the lines cross the ends of the x range shown. Between two samples there is
 * only the line, which would be left out of the plot.
 */
export function withLinesAtEdges(
  u: Pick<uPlot, "data" | "series">,
  shown: XRange | null,
  min: number,
  max: number,
): [number, number] {
  if (!shown) return [min, max];
  const values: (number | null)[] = [min, max];
  for (let i = 1; i < u.series.length; i++) {
    const { show, spanGaps } = u.series[i];
    if (show === false) continue;
    for (const x of [shown.min, shown.max]) {
      values.push(lineAt(u.data[0], u.data[i], x, spanGaps === true));
    }
  }
  const known = values.filter((value): value is number => value != null);
  return known.length > 0 ? [Math.min(...known), Math.max(...known)] : [min, max];
}

/**
 * The range of the x axis under a selection. Null for none, for one that takes
 * in all of the axis, and without data, when uPlot keeps the axis it had.
 */
function selectedRange(u: uPlot): XRange | null {
  const { left, width } = u.select;
  const [min, max] = [u.posToVal(left, "x"), u.posToVal(left + width, "x")];
  const shown = u.scales.x;
  if (u.data[0].length === 0 || !(min < max)) return null;
  if (shown.min == null || shown.max == null) return null;
  // Positions are converted with rounding, so the ends of the axis come out near it.
  const rounding = 1e-9 * (shown.max - shown.min);
  const isPart = min > shown.min + rounding || max < shown.max - rounding;
  return isPart ? { min, max } : null;
}

interface TimeSeriesChartProps {
  title: string;
  yLabel: string;
  /** Single-series data: [xValues, yValues]. */
  data?: [Float64Array, Float64Array] | null;
  /** Multi-series data (takes precedence over `data`). */
  multiData?: MultiSeriesData | null;
  height?: number;
  /** Color for single-series mode. Ignored when multiData is used. */
  color?: string;
  /**
   * Show this interval of the x axis instead of all the data. Compared by value.
   * Pass back what `onZoom` reports to keep a zoom as new data arrives.
   */
  xRange?: { min: number; max: number } | null;
  /** Called when the user zooms into a time range via drag. */
  onZoom?: (tMin: number, tMax: number) => void;
  /** Called on a double click, which shows all the data again. */
  onZoomReset?: () => void;
  /**
   * Whether to draw across gaps in multi-series data (default `true`).
   *
   * Pass `false` where a gap means no value exists at that time, rather than
   * no sample landing there: the line then breaks at the gap.
   */
  spanGaps?: boolean;
}

export function TimeSeriesChart({
  title,
  yLabel,
  data,
  multiData,
  height = 200,
  color = "#0f0",
  xRange,
  onZoom,
  onZoomReset,
  spanGaps = true,
}: TimeSeriesChartProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const chartRef = useRef<uPlot | null>(null);
  const onZoomRef = useRef(onZoom);
  onZoomRef.current = onZoom;
  const onZoomResetRef = useRef(onZoomReset);
  onZoomResetRef.current = onZoomReset;
  // Latest props ref so structural/resize effects read current values without
  // re-running on every streaming data update.
  const latestPropsRef = useRef({
    title,
    yLabel,
    color,
    height,
    spanGaps,
    data,
    multiData,
    xRange,
  });
  latestPropsRef.current = { title, yLabel, color, height, spanGaps, data, multiData, xRange };
  // Track the last (data, multiData, xRange) already applied to the live uPlot
  // instance so the data effect skips the redundant setData() right after
  // construction without dropping a subsequent update after structural-only changes.
  const lastAppliedRef = useRef<{
    data: [Float64Array, Float64Array] | null | undefined;
    multiData: MultiSeriesData | null | undefined;
    xRange: XRange | null | undefined;
  } | null>(null);

  const seriesStructureKey = computeSeriesStructureKey(multiData);

  // The x axis rests while the button is down on the plot: under a selection it
  // would come to stand for other times than those pressed on.
  const isPressedRef = useRef(false);
  /** Whether the axis has rested through an update of the data or `xRange`. */
  const isAxisBehindRef = useRef(false);

  /** The part of the x axis the chart is to show, null for all the data. */
  const shownRangeRef = useRef<XRange | null>(null);

  /** Give the chart the latest data, and `xRange` unless its x axis rests. */
  const drawRef = useRef((chart: uPlot) => {
    const p = latestPropsRef.current;
    const seriesConfig = resolveSeriesConfig(p.multiData, p.yLabel, p.color, p.spanGaps);
    const plotData = resolvePlotData(p.data, p.multiData) ?? emptyAlignedData(seriesConfig.length);
    const { min, max } = chart.scales.x;
    const isResting = isPressedRef.current && min != null && max != null;
    const range = isResting ? { min, max } : (p.xRange ?? null);
    isAxisBehindRef.current = isResting;
    shownRangeRef.current = range;
    chart.batch(() => {
      chart.setData(plotData);
      // A copy, as uPlot writes to it when there is no data.
      if (range) chart.setScale("x", { ...range });
    });
  });

  const createChartRef = useRef(
    (
      container: HTMLDivElement,
      plotData: uPlot.AlignedData,
      seriesConfig: uPlot.Series[],
    ): uPlot => {
      const p = latestPropsRef.current;
      isPressedRef.current = false;
      shownRangeRef.current = p.xRange ?? null;
      const chart = new uPlot(
        {
          title: p.title,
          width: container.clientWidth,
          height: p.height,
          scales: {
            x: { time: false },
            y: {
              range: (u, min, max, key) =>
                safeYRange(u, ...withLinesAtEdges(u, shownRangeRef.current, min, max), key),
            },
          },
          axes: [
            {
              label: "Time (s)",
              stroke: "#888",
              grid: { stroke: "rgba(255,255,255,0.05)" },
            },
            {
              label: p.yLabel,
              stroke: "#888",
              grid: { stroke: "rgba(255,255,255,0.05)" },
            },
          ],
          series: seriesConfig,
          cursor: {
            show: true,
            drag: { x: true, y: false },
            bind: {
              mousedown: (_u, target, startDrag) => (e) => {
                if (e.button !== 0 || e.target !== target) return null;
                isPressedRef.current = true;
                return startDrag(e);
              },
              mouseup: (u, _target, endDrag) => (e) => {
                // uPlot leaves this listener behind when destroyed during a drag.
                if (e.button !== 0 || u !== chartRef.current) return null;
                const zoomedTo = selectedRange(u);
                const isAxisBehind = isAxisBehindRef.current;
                if (zoomedTo) shownRangeRef.current = zoomedTo;
                endDrag(e);
                isPressedRef.current = false;
                isAxisBehindRef.current = false;
                if (zoomedTo) onZoomRef.current?.(zoomedTo.min, zoomedTo.max);
                else if (isAxisBehind) drawRef.current(u);
                return null;
              },
              dblclick: (_u, _target, showAll) => (e) => {
                shownRangeRef.current = null;
                showAll(e);
                onZoomResetRef.current?.();
                return null;
              },
            },
          },
          legend: { show: true, live: true },
        },
        plotData,
        container,
      );
      if (p.xRange) chart.setScale("x", { ...p.xRange });

      // Attach Grafana-style legend isolation for multi-series charts (2+ y-series)
      if (seriesConfig.length > 2) {
        attachLegendIsolation(chart);
      }

      return chart;
    },
  );

  // Structural lifecycle: create/destroy uPlot only when chart configuration or
  // series structure changes — never on streaming data updates.
  // biome-ignore lint/correctness/useExhaustiveDependencies: seriesStructureKey intentionally tracks multiData.series identity/order without re-creating uPlot on data ticks
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const p = latestPropsRef.current;
    const seriesConfig = resolveSeriesConfig(p.multiData, p.yLabel, p.color, p.spanGaps);
    const plotData = resolvePlotData(p.data, p.multiData) ?? emptyAlignedData(seriesConfig.length);

    chartRef.current = createChartRef.current(container, plotData, seriesConfig);
    lastAppliedRef.current = { data: p.data, multiData: p.multiData, xRange: p.xRange };

    return () => {
      chartRef.current?.destroy();
      chartRef.current = null;
      lastAppliedRef.current = null;
    };
  }, [title, yLabel, color, spanGaps, seriesStructureKey]);

  // Data update: push new arrays via uPlot.setData() without tearing down DOM/Canvas.
  useEffect(() => {
    const applied = lastAppliedRef.current;
    if (
      applied &&
      applied.data === data &&
      applied.multiData === multiData &&
      applied.xRange?.min === xRange?.min &&
      applied.xRange?.max === xRange?.max
    ) {
      return;
    }
    const chart = chartRef.current;
    const container = containerRef.current;
    if (!chart || !container) return;

    try {
      drawRef.current(chart);
    } catch {
      const p = latestPropsRef.current;
      const seriesConfig = resolveSeriesConfig(p.multiData, p.yLabel, p.color, p.spanGaps);
      const plotData = resolvePlotData(data, multiData) ?? emptyAlignedData(seriesConfig.length);
      chart.destroy();
      chartRef.current = createChartRef.current(container, plotData, seriesConfig);
    }
    lastAppliedRef.current = { data, multiData, xRange: latestPropsRef.current.xRange };
  }, [data, multiData, xRange?.min, xRange?.max]);

  // The release may go to the window switched to, which would leave the drag open
  // for good, and the axis at rest. Give it up: end it with nothing selected.
  useEffect(() => {
    const cancelDrag = () => {
      if (!isPressedRef.current) return;
      chartRef.current?.setSelect({ left: 0, top: 0, width: 0, height: 0 }, false);
      document.dispatchEvent(new MouseEvent("mouseup", { button: 0 }));
    };
    window.addEventListener("blur", cancelDrag);
    return () => window.removeEventListener("blur", cancelDrag);
  }, []);

  // Resize lifecycle: observe container width once and update size on height changes.
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    if (chartRef.current && container.clientWidth > 0) {
      try {
        chartRef.current.setSize({ width: container.clientWidth, height });
      } catch {
        // Ignore transient resize errors; ResizeObserver handles recovery.
      }
    }

    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const width = entry.contentRect.width;
        if (chartRef.current && width > 0) {
          try {
            chartRef.current.setSize({ width, height });
          } catch {
            const c = containerRef.current;
            const currentData = chartRef.current!.data;
            const p = latestPropsRef.current;
            const seriesConfig = resolveSeriesConfig(p.multiData, p.yLabel, p.color, p.spanGaps);
            if (c) {
              chartRef.current!.destroy();
              chartRef.current = createChartRef.current(c, currentData, seriesConfig);
            }
          }
        }
      }
    });

    observer.observe(container);
    return () => observer.disconnect();
  }, [height]);

  return <div ref={containerRef} data-testid="time-series-chart" style={{ width: "100%" }} />;
}
