import type { ChartDataWorkerClient, IngestBuffer as IngestBufferType } from "@sksat/uneri";
import {
  type ChartBuffer,
  type ChartDataMap,
  IngestBuffer,
  sliceArrays,
  type TimeRange,
  useTimeSeriesStoreWorker,
} from "@sksat/uneri";
import type {
  MultiChartDataResult,
  MultiChartDataWorkerClient,
} from "@sksat/uneri/multiWorkerClient";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { METRIC_NAMES, TORQUE_CHART_METRICS } from "../chartMetrics.js";
import { createOrbitSchema } from "../db/orbitSchema.js";
import { duckdbBundles } from "../duckdbBundles.js";
import type { OrbitPoint } from "../orbit.js";
import type { SourceKind } from "../sources/types.js";
import { bufferSpansMore } from "../utils/bufferSpansMore.js";
import { chartCursorTime } from "../utils/chartCursorTime.js";
import { type ChartFetchPlayback, chartFetchWindow } from "../utils/chartFetchWindow.js";
import type { TrailBuffer } from "../utils/TrailBuffer.js";
import {
  commonEnd,
  countInRange,
  dataForZoom,
  hasWholeRange,
  samplesAround,
  type TimeInterval,
  type ZoomAnswer,
} from "../utils/zoomData.js";
import type { MultiChartDataMap } from "./buildMultiChartData.js";
import type { SatelliteConfig } from "./useMultiSatelliteStore.js";
import { useMultiSatelliteStoreWorker } from "./useMultiSatelliteStoreWorker.js";
import type { SatelliteInfo, SimInfo } from "./useWebSocket.js";

/** Chart color palette matching the 3D scene SATELLITE_COLORS. */
const SATELLITE_CHART_COLORS = ["#00ff88", "#ff4488", "#44aaff", "#ffaa44", "#aa44ff"];

export interface UseSimulationDataOptions {
  simInfo: SimInfo | null;
  ingestBuffers: Map<string, IngestBufferType<OrbitPoint>>;
  trailBuffers: Map<string, TrailBuffer>;
  chartBuffer: ChartBuffer;
  chartBufferVersion: number;
  playback: ChartFetchPlayback;
  timeRange: TimeRange;
  /** The active source's kind: a file's DuckDB tables are never compacted. */
  sourceKind: SourceKind | null;
  /** Fallback for DuckDB query failure — sends query_range to server */
  queryRange: (satId: string, tMin: number, tMax: number, maxPoints: number) => void;
}

export interface SimulationDataResult {
  dbReady: boolean;
  visibleChartData: ChartDataMap | null;
  multiChartData: MultiChartDataMap | null;
  chartsLoading: boolean;
  isMultiSatellite: boolean;
  satelliteConfigs: SatelliteConfig[];
  /** The interval the charts are zoomed to, or null to show all of their data. */
  zoomRange: TimeInterval | null;
  handleChartZoom: (tMin: number, tMax: number) => void;
  /** Show the selected time range again instead of the range zoomed to. */
  clearZoom: () => void;
  /** Clear zoom/query state (call on source switch to avoid stale data). */
  resetZoomState: () => void;
  /** Expose the latestRequestedRangeRef for WS staleness check */
  latestRequestedRangeRef: React.RefObject<{ tMin: number; tMax: number } | null>;
}

/** The chart columns served from DuckDB, in the order `chartArrays` holds them. */
const DUCKDB_CHART_COLUMNS = [
  "altitude",
  "energy",
  "angular_momentum",
  "velocity",
  "a",
  "e",
  "inc_deg",
  "raan_deg",
  ...TORQUE_CHART_METRICS,
];

/** Quiet time after a zoom before DuckDB is asked for its detail. */
const ZOOM_QUERY_DELAY_MS = 200;

const chartTimes = (chart: ChartDataMap) => chart.t;
const chartEnd = (chart: ChartDataMap) => chart.t.at(-1) ?? -Infinity;

/** The times of the longest of several satellites' charts. */
function multiChartTimes(charts: MultiChartDataMap): Float64Array {
  return Object.values(charts).reduce<Float64Array>(
    (longest, chart) => (chart && chart.t.length > longest.length ? chart.t : longest),
    new Float64Array(),
  );
}

export function useSimulationData(options: UseSimulationDataOptions): SimulationDataResult {
  const {
    simInfo,
    ingestBuffers,
    trailBuffers,
    chartBuffer,
    chartBufferVersion,
    playback,
    timeRange,
    sourceKind,
    queryRange,
  } = options;
  // A file keeps every row it loads (viewer/DESIGN.md, the file source policy).
  const compaction = sourceKind !== "file";

  // Orbit schema (shared by single & multi-satellite Workers). A `SimInfo` has
  // been resolved against a body already, so its `mu` and radius are taken as
  // they are. A run that ended leaves its samples on screen without its `simInfo`,
  // so the last one's are kept. The schema's own Earth defaults stand in only until
  // the first source reports one, where there is no body yet to be wrong about.
  const lastSimInfoRef = useRef(simInfo);
  if (simInfo) lastSimInfoRef.current = simInfo;
  const mu = lastSimInfoRef.current?.mu;
  const bodyRadius = lastSimInfoRef.current?.central_body_radius;
  const orbitSchema = useMemo(
    () =>
      mu == null || bodyRadius == null ? createOrbitSchema() : createOrbitSchema(mu, bodyRadius),
    [mu, bodyRadius],
  );

  // DuckDB is fully managed inside Workers (no main-thread instance).
  const dbReady = true;

  // Expose debug state for E2E testing (dev mode only)
  const isMultiSatellite = simInfo != null && simInfo.satellites.length > 1;
  useEffect(() => {
    if (import.meta.env.DEV) {
      (window as unknown as Record<string, unknown>).__debug_ingest_buffers = ingestBuffers;
      (window as unknown as Record<string, unknown>).__debug_is_multi_satellite = isMultiSatellite;
    }
  }, [isMultiSatellite, ingestBuffers]);

  // Single-satellite IngestBuffer ref and Worker client ref
  const singleIngestBufferRef = useRef(new IngestBuffer<OrbitPoint>());
  const workerClientRef = useRef<ChartDataWorkerClient | null>(null);
  // Multi-sat worker client ref. Populated by `useMultiSatelliteStoreWorker`
  // once the dynamic import finishes. Declared here (before
  // `handleChartZoom`) so the zoom handler's closure can read it.
  const multiWorkerClientRef = useRef<MultiChartDataWorkerClient | null>(null);

  // Keep singleIngestBufferRef pointing to the first satellite's buffer for single-sat mode.
  // The buffer appears with the satellite's first sample, which can come after the
  // render that has its `simInfo`; `chartBufferVersion` is what says it is there.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `ingestBuffers` is a stable Map mutated in place; chartBufferVersion is the observational trigger.
  useEffect(() => {
    if (simInfo?.satellites.length === 1) {
      const buf = ingestBuffers.get(simInfo.satellites[0].id);
      if (buf) singleIngestBufferRef.current = buf as IngestBuffer<OrbitPoint>;
    }
  }, [simInfo, ingestBuffers, chartBufferVersion]);

  // A satellite added to a run of one moves the charts to the multi-satellite
  // worker, which starts with empty tables. The first satellite's samples are in
  // the single-satellite worker's table by then, so its buffer is filled again
  // from the trail. By this effect the worker being replaced has stopped, so it
  // cannot take them.
  const singleRunBuffersRef = useRef<typeof ingestBuffers | null>(null);
  useEffect(() => {
    if (!isMultiSatellite) {
      singleRunBuffersRef.current = simInfo ? ingestBuffers : null;
      return;
    }
    if (singleRunBuffersRef.current === ingestBuffers) {
      for (const [id, buf] of ingestBuffers) {
        const trail = trailBuffers.get(id);
        if (trail) buf.markRebuild([...trail.getAll()]);
      }
    }
    singleRunBuffersRef.current = null;
  }, [isMultiSatellite, simInfo, ingestBuffers, trailBuffers]);

  // Zoom state
  const [zoomAnswer, setZoomAnswer] = useState<ZoomAnswer<ChartDataMap> | null>(null);
  const [multiZoomAnswer, setMultiZoomAnswer] = useState<ZoomAnswer<MultiChartDataMap> | null>(
    null,
  );
  const [localChartBump, setLocalChartBump] = useState(0);
  const effectiveChartVersion = chartBufferVersion + localChartBump;

  /** The range the user dragged over, kept until the zoom is cleared. */
  const [zoomRange, setZoomRange] = useState<TimeInterval | null>(null);
  const zoomRangeRef = useRef(zoomRange);
  zoomRangeRef.current = zoomRange;
  const latestRequestedRangeRef = useRef<TimeInterval | null>(null);

  // Multi-satellite configs
  const satelliteConfigs = useMemo((): SatelliteConfig[] => {
    if (!simInfo) return [];
    return simInfo.satellites.map((sat: SatelliteInfo, i: number) => ({
      id: sat.id,
      label: sat.name ?? sat.id,
      color: SATELLITE_CHART_COLORS[i % SATELLITE_CHART_COLORS.length],
    }));
  }, [simInfo]);

  const isLive = playback.isLive;

  const handleChartZoom = useCallback((tMin: number, tMax: number) => {
    latestRequestedRangeRef.current = { tMin, tMax };
    setZoomRange((last) => (last?.tMin === tMin && last.tMax === tMax ? last : { tMin, tMax }));
  }, []);

  const clearZoom = useCallback(() => {
    // A server's detail of the zoom that is still on its way would replace the
    // buffers by that range. NaN matches no reply.
    if (zoomRangeRef.current) {
      latestRequestedRangeRef.current = { tMin: Number.NaN, tMax: Number.NaN };
    }
    setZoomRange(null);
    setZoomAnswer(null);
    setMultiZoomAnswer(null);
  }, []);

  // The live buffer holds the whole zoomed range at full resolution.
  const zoomInBuffer =
    !isMultiSatellite &&
    zoomRange !== null &&
    chartBuffer.length > 0 &&
    zoomRange.tMin >= chartBuffer.earliestT &&
    zoomRange.tMax <= chartBuffer.latestT;

  // Where the chart's data ends: the playback time, or the newest sample.
  const chartCurrentTime = chartCursorTime(playback);

  // Charts: single-satellite mode (Worker-based)
  // DuckDB tick loop runs entirely in a Web Worker, keeping the main thread free.
  // Disabled in multi-satellite mode (uses useMultiSatelliteStoreWorker instead).
  const { data: singleChartData, isLoading: singleChartsLoading } = useTimeSeriesStoreWorker({
    schema: orbitSchema,
    ingestBufferRef: singleIngestBufferRef,
    timeRange,
    fetchWindow: chartFetchWindow(playback, timeRange),
    enabled: !isMultiSatellite,
    clientRef: workerClientRef,
    duckDB: { bundles: duckdbBundles },
    compaction,
  });

  // Charts: multi-satellite mode (Worker-based)
  const { data: multiChartDataRaw, isLoading: multiChartsLoading } = useMultiSatelliteStoreWorker({
    baseSchema: orbitSchema,
    satelliteConfigs,
    ingestBuffers,
    metricNames: METRIC_NAMES,
    timeRange,
    enabled: isMultiSatellite,
    clientRef: multiWorkerClientRef,
    duckDB: { bundles: duckdbBundles },
    compaction,
  });

  // DuckDB's answer for the zoomed range, which can lack its newest rows, and the
  // newest one DuckDB is known to hold.
  const answered = isMultiSatellite ? multiZoomAnswer : zoomAnswer;
  const isAnswered = answered !== null && answered.range === zoomRange;
  // Kept over the frames of a replay, as it goes through every sample.
  const isWholeAnswer = useMemo(() => {
    if (!isAnswered) return false;
    if (!isMultiSatellite) return hasWholeRange(zoomAnswer, chartEnd);
    return hasWholeRange(multiZoomAnswer, ({ altitude }) =>
      // Every sample has an altitude.
      altitude && zoomRange ? commonEnd(altitude, satelliteConfigs.length, zoomRange) : -Infinity,
    );
  }, [isAnswered, isMultiSatellite, zoomAnswer, multiZoomAnswer, satelliteConfigs, zoomRange]);
  // The Worker of several satellites sends its data only once it got more.
  const newestHeld = isMultiSatellite ? multiChartDataRaw : singleChartData?.t.at(-1);

  const queryZoom = (range: TimeInterval) => {
    // Every satellite's buffers get the window's detail from the server.
    const serverFallback = () => {
      if (isAnswered) return;
      for (const sat of simInfo?.satellites ?? []) {
        queryRange(sat.id, range.tMin, range.tMax, 2000);
      }
    };
    const isCurrent = () => zoomRangeRef.current === range;

    if (isMultiSatellite) {
      // One window aligned across every satellite's DuckDB table.
      const client = multiWorkerClientRef.current;
      if (!client) {
        serverFallback();
        return;
      }
      client
        .zoomQuery(range.tMin, range.tMax, 2000)
        .then((data: MultiChartDataResult) => {
          if (!isCurrent()) return;
          setMultiZoomAnswer({ range, data });
          // The samples next to the range come even if it holds none.
          if (countInRange(multiChartTimes(data), range) === 0) serverFallback();
        })
        .catch((e: unknown) => {
          console.warn("Multi-sat zoom query failed, falling back to server:", e);
          serverFallback();
        });
      return;
    }

    const client = workerClientRef.current;
    if (!client) {
      if (!zoomInBuffer) serverFallback();
      return;
    }
    client
      .zoomQuery(range.tMin, range.tMax, 2000)
      .then((data) => {
        if (isCurrent()) setZoomAnswer({ range, data });
      })
      .catch((e) => {
        console.warn("Worker zoom query failed, falling back to server:", e);
        // The server's answer replaces the buffers by the range.
        if (!zoomInBuffer) serverFallback();
      });
  };
  // The latest one, so that only a change of the zoom starts a query.
  const queryZoomRef = useRef(queryZoom);
  queryZoomRef.current = queryZoom;

  // DuckDB is asked even while the live buffer holds the zoomed range, so that its
  // answer is there once the buffer drops part of it. An answer that may lack rows
  // is asked for again as DuckDB gets more, and when the buffer drops the range.
  // A whole one is kept: DuckDB thins old rows, so a later one can be coarser.
  // biome-ignore lint/correctness/useExhaustiveDependencies: newestHeld and zoomInBuffer ask again
  useEffect(() => {
    if (zoomRange === null || isWholeAnswer) return;
    const timer = setTimeout(() => queryZoomRef.current(zoomRange), ZOOM_QUERY_DELAY_MS);
    return () => clearTimeout(timer);
  }, [zoomRange, isWholeAnswer, newestHeld, zoomInBuffer]);

  // The charts show the zoomed part of the data by themselves (`zoomRange`), so
  // what the Worker broadcasts will do until the zoom's own query answers.
  const multiChartData = useMemo(
    (): MultiChartDataMap | null =>
      zoomRange
        ? dataForZoom(zoomRange, multiZoomAnswer, [multiChartDataRaw], multiChartTimes)
        : multiChartDataRaw,
    [multiZoomAnswer, multiChartDataRaw, zoomRange],
  );

  // Expose the latest deserialized multi-sat chart data for E2E tests
  // (dev mode only). This is the post-`alignTimeSeries` output that the
  // charts actually render, so tests can assert properties like
  // NaN counts, per-series length consistency, and timestamp span
  // without reaching into the Worker's DuckDB directly.
  useEffect(() => {
    if (import.meta.env.DEV) {
      (window as unknown as Record<string, unknown>).__debug_multi_chart_data = multiChartData;
    }
  }, [multiChartData]);

  const chartsLoading = isMultiSatellite ? multiChartsLoading : singleChartsLoading;

  // Live chart data: bypass DuckDB, read directly from ChartBuffer
  const liveChartData = useMemo((): ChartDataMap | null => {
    if (!isLive || isMultiSatellite) return null;
    // effectiveChartVersion triggers re-read from the buffer
    void effectiveChartVersion;
    if (chartBuffer.length === 0) return null;

    if (timeRange != null) {
      const tMax = chartBuffer.latestT;
      const tMin = tMax - timeRange;
      return chartBuffer.getWindow(tMin, tMax);
    }
    return chartBuffer.toChartData();
  }, [isLive, isMultiSatellite, effectiveChartVersion, timeRange, chartBuffer]);

  // DuckDB chart data: used for replay, zoom outside ChartBuffer, and non-live scrubbing.
  // `chartArrays` and `duckdbChartData` are a positional pair, so both read the
  // same column list. A column the query did not return is left out of both.
  // TODO: the acceleration columns are still absent here, so those charts have
  //   no data outside the live path either — a gap that predates the torques.
  const duckdbColumns = useMemo(
    () =>
      singleChartData ? DUCKDB_CHART_COLUMNS.filter((name) => singleChartData[name] != null) : [],
    [singleChartData],
  );

  const chartArrays = useMemo(() => {
    if (isMultiSatellite || !singleChartData) return null;
    return [singleChartData.t, ...duckdbColumns.map((name) => singleChartData[name])];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isMultiSatellite, singleChartData, duckdbColumns, isLive]);

  const visibleArrays = useMemo(
    () => sliceArrays(chartArrays, chartCurrentTime, timeRange),
    [chartArrays, chartCurrentTime, timeRange],
  );

  const duckdbChartData = useMemo((): ChartDataMap | null => {
    if (!visibleArrays) return null;
    const data: ChartDataMap = { t: visibleArrays[0] };
    duckdbColumns.forEach((name, i) => {
      const values = visibleArrays[i + 1];
      if (values) data[name] = values;
    });
    return data;
  }, [visibleArrays, duckdbColumns]);

  // What the live buffer holds of the interval shown, for while DuckDB has not
  // answered for it: right after a pause, a seek or the end of a file load. It
  // may be only the newest part, as the buffer drops its oldest points.
  const bufferedChartData = useMemo((): ChartDataMap | null => {
    void effectiveChartVersion;
    if (isLive || isMultiSatellite || chartBuffer.length === 0) return null;
    const tMax = chartCurrentTime ?? chartBuffer.latestT;
    const window = chartBuffer.getWindow(timeRange === null ? -Infinity : tMax - timeRange, tMax);
    return window.t.length > 0 ? window : null;
  }, [isLive, isMultiSatellite, effectiveChartVersion, chartBuffer, chartCurrentTime, timeRange]);

  // What a zoomed single-satellite chart is drawn from, live or not. The charts
  // show the zoomed part of it by themselves (`zoomRange`).
  const wholeBuffer = useMemo(() => {
    void effectiveChartVersion;
    return chartBuffer.toChartData();
  }, [effectiveChartVersion, chartBuffer]);
  const zoomedChartData = useMemo(() => {
    if (!zoomRange || isMultiSatellite) return null;
    if (zoomInBuffer) return samplesAround(wholeBuffer, zoomRange);
    return dataForZoom(zoomRange, zoomAnswer, [wholeBuffer, singleChartData], chartTimes);
  }, [zoomRange, isMultiSatellite, zoomInBuffer, singleChartData, wholeBuffer, zoomAnswer]);

  // Zoom reset: clear when returning to live or when time range changes
  const prevIsLiveRef = useRef(isLive);
  const prevTimeRangeRef = useRef(timeRange);
  useEffect(() => {
    if ((isLive && !prevIsLiveRef.current) || timeRange !== prevTimeRangeRef.current) {
      clearZoom();
    }
    prevIsLiveRef.current = isLive;
    prevTimeRangeRef.current = timeRange;
  }, [isLive, timeRange, clearZoom]);

  // Choose data source:
  // 1. Zoomed → ChartBuffer if it holds the whole range, or else DuckDB's answer for it
  // 2. Live → ChartBuffer (instant)
  // 3. DuckDB has less of the interval than the live buffer → what the buffer holds of it
  // 4. Otherwise → DuckDB useTimeSeriesStore
  const duckdbLags =
    bufferedChartData !== null && bufferSpansMore(bufferedChartData.t, duckdbChartData?.t ?? []);
  const visibleChartData =
    zoomedChartData ?? liveChartData ?? (duckdbLags ? bufferedChartData : duckdbChartData);
  const drawnFromDuckdb = zoomedChartData
    ? !zoomInBuffer && zoomedChartData !== wholeBuffer
    : visibleChartData === duckdbChartData;

  // The same for one satellite: what the charts render, after the live buffer
  // or DuckDB has answered. A test can read a column's values here, where the
  // chart component draws its title and legend whether or not any value
  // arrived.
  useEffect(() => {
    if (import.meta.env.DEV) {
      const debug = window as unknown as Record<string, unknown>;
      debug.__debug_chart_data = visibleChartData;
      // Null while the chart is drawn from the live buffer.
      debug.__debug_duckdb_chart_data = drawnFromDuckdb ? visibleChartData : null;
    }
  }, [visibleChartData, drawnFromDuckdb]);

  const resetZoomState = useCallback(() => {
    latestRequestedRangeRef.current = null;
    clearZoom();
    setLocalChartBump((v) => v + 1);
    // A new source replaces what the single-satellite table holds. The worker
    // and its table outlive the switch, and a source that brings no points (an
    // empty .rrd) never points this ref at a buffer of its own, so the empty
    // rebuild here is what clears the previous source's rows.
    const fresh = new IngestBuffer<OrbitPoint>();
    fresh.markRebuild([]);
    singleIngestBufferRef.current = fresh;
  }, [clearZoom]);

  return {
    dbReady,
    visibleChartData,
    multiChartData,
    chartsLoading,
    isMultiSatellite,
    satelliteConfigs,
    zoomRange,
    handleChartZoom,
    clearZoom,
    resetZoomState,
    latestRequestedRangeRef,
  };
}
