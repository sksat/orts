/**
 * Main-thread typed wrapper for the multi-satellite chart data Web Worker.
 */

import type { DuckDBInitOptions } from "../db/duckdb.js";
import type { TimeRange } from "../hooks/useTimeSeriesStore.js";
import type {
  MultiMainToWorkerMessage,
  MultiWorkerToMainMessage,
  RowTuple,
  SerializedMultiSeriesData,
  WorkerSatelliteConfig,
  WorkerTableSchema,
} from "./protocol.js";

/** Deserialized multi-series data for a single metric. */
export interface MultiSeriesResult {
  t: Float64Array;
  values: Float64Array[];
  series: Array<{ label: string; color: string }>;
}

/** Map from metric name to multi-series data. */
export type MultiChartDataResult = {
  [metricName: string]: MultiSeriesResult | null;
};

export class MultiChartDataWorkerClient {
  private worker: Worker;
  private ready = false;
  private disposed = false;
  private pendingMessages: MultiMainToWorkerMessage[] = [];
  private onDataCallback: ((data: MultiChartDataResult) => void) | null = null;
  /** The last broadcast: the Worker sends the next one only when it differs. */
  private latestData: MultiChartDataResult | null = null;
  private onErrorCallback: ((message: string) => void) | null = null;

  // Ad-hoc zoom query: pending promise resolvers keyed by request id.
  private queryId = 0;
  private zoomResolvers = new Map<number, (value: MultiChartDataResult) => void>();

  constructor() {
    this.worker = new Worker(new URL("./multiChartDataWorker.ts", import.meta.url), {
      type: "module",
    });
    this.worker.onmessage = (e: MessageEvent<MultiWorkerToMainMessage>) => {
      this.handleMessage(e.data);
    };
    this.worker.onerror = (e) => {
      this.onErrorCallback?.(`Worker error: ${e.message}`);
      this.resolveAllPending();
    };
  }

  init(
    baseSchema: WorkerTableSchema,
    satelliteConfigs: WorkerSatelliteConfig[],
    metricNames: string[],
    opts: {
      tickInterval?: number;
      queryEveryN?: number;
      compactEveryN?: number;
      duckDB: DuckDBInitOptions;
    },
  ): void {
    this.send({
      type: "multi-init",
      baseSchema,
      satelliteConfigs,
      metricNames,
      ...opts,
    });
  }

  ingest(satelliteId: string, rows: RowTuple[], latestT: number): void {
    if (rows.length === 0) return;
    this.send({ type: "multi-ingest", satelliteId, rows, latestT });
  }

  rebuild(satelliteId: string, rows: RowTuple[], latestT: number): void {
    this.send({ type: "multi-rebuild", satelliteId, rows, latestT });
  }

  configure(timeRange: TimeRange, maxPoints: number): void {
    this.send({ type: "multi-configure", timeRange, maxPoints });
  }

  /** Turn compaction of every satellite's table on (the default) or off. */
  setCompaction(enabled: boolean): void {
    this.send({ type: "multi-set-compaction", enabled });
  }

  /**
   * Replace the base schema the Worker derives chart columns with.
   *
   * Must be sent before the first row produced by the new `toRow`, because
   * row tuples carry no column names.
   */
  updateSchema(baseSchema: WorkerTableSchema): void {
    this.send({ type: "multi-update-schema", baseSchema });
  }

  updateConfigs(satelliteConfigs: WorkerSatelliteConfig[], metricNames: string[]): void {
    this.send({ type: "multi-update-configs", satelliteConfigs, metricNames });
  }

  /**
   * Ad-hoc zoom query: request aligned multi-series data for the absolute
   * time window `[tMin, tMax]` and the next sample on each side of it,
   * bypassing the tick loop's configured `timeRange`. Returns a Promise that
   * resolves with the same `MultiChartDataResult` shape as `onData`.
   */
  zoomQuery(tMin: number, tMax: number, maxPoints: number): Promise<MultiChartDataResult> {
    if (this.disposed) return Promise.resolve({});
    return new Promise((resolve) => {
      const id = this.queryId++;
      this.zoomResolvers.set(id, resolve);
      this.send({ type: "multi-zoom-query", id, tMin, tMax, maxPoints });
    });
  }

  /**
   * Register the callback for chart data. It is called whenever the data
   * changes, and right away with the current data if there already is any.
   */
  onData(callback: (data: MultiChartDataResult) => void): void {
    this.onDataCallback = callback;
    if (this.latestData != null) callback(this.latestData);
  }

  onError(callback: (message: string) => void): void {
    this.onErrorCallback = callback;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.send({ type: "dispose" });
    this.resolveAllPending();
    this.pendingMessages = [];
    setTimeout(() => {
      this.worker.terminate();
    }, 100);
  }

  // Private

  /** Resolve all pending zoom promises so callers do not hang on disposal. */
  private resolveAllPending(): void {
    for (const resolver of this.zoomResolvers.values()) {
      resolver({});
    }
    this.zoomResolvers.clear();
  }

  private send(msg: MultiMainToWorkerMessage): void {
    if (this.disposed && msg.type !== "dispose") return;
    if (!this.ready && msg.type !== "multi-init" && msg.type !== "dispose") {
      this.pendingMessages.push(msg);
      return;
    }
    this.worker.postMessage(msg);
  }

  private handleMessage(msg: MultiWorkerToMainMessage): void {
    if (this.disposed) return;
    switch (msg.type) {
      case "ready": {
        this.ready = true;
        for (const pending of this.pendingMessages) {
          this.worker.postMessage(pending);
        }
        this.pendingMessages = [];
        break;
      }

      case "multi-chart-data": {
        this.latestData = deserializeMultiResult(msg.metrics);
        this.onDataCallback?.(this.latestData);
        break;
      }

      case "multi-zoom-result": {
        const resolver = this.zoomResolvers.get(msg.id);
        if (resolver) {
          this.zoomResolvers.delete(msg.id);
          resolver(deserializeMultiResult(msg.metrics));
        }
        break;
      }

      case "error": {
        this.onErrorCallback?.(msg.message);
        break;
      }
    }
  }
}

/**
 * Deserialize the wire format (transferred `ArrayBuffer` arrays) into a
 * `MultiChartDataResult`. Shared between the tick-broadcast
 * `multi-chart-data` path and the one-shot `multi-zoom-result` path.
 */
function deserializeMultiResult(metrics: SerializedMultiSeriesData[]): MultiChartDataResult {
  const result: MultiChartDataResult = {};
  for (const metric of metrics) {
    const t = new Float64Array(metric.buffers[0]);
    const values: Float64Array[] = [];
    for (let i = 1; i < metric.buffers.length; i++) {
      values.push(new Float64Array(metric.buffers[i]));
    }
    const series = metric.seriesLabels.map((label, i) => ({
      label,
      color: metric.seriesColors[i],
    }));
    result[metric.metricName] = { t, values, series };
  }
  return result;
}
