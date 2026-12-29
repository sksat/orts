/**
 * Worker-based replacement for useMultiSatelliteStore.
 *
 * Moves per-satellite DuckDB management, queries, alignment, and
 * buildMultiChartData entirely to a Web Worker.
 */

import type {
  DuckDBInitOptions,
  IngestBuffer,
  TableSchema,
  TimePoint,
  TimeRange,
} from "@sksat/uneri";
import type {
  MultiChartDataResult,
  MultiChartDataWorkerClient,
} from "@sksat/uneri/multiWorkerClient";
import {
  sameColumns,
  sameDerived,
  type WorkerSatelliteConfig,
  type WorkerTableSchema,
} from "@sksat/uneri/workerProtocol";
import { useEffect, useRef, useState } from "react";
import type { MultiChartDataMap, SatelliteConfig } from "./buildMultiChartData.js";

export interface UseMultiSatelliteStoreWorkerOptions<T extends TimePoint> {
  baseSchema: TableSchema<T>;
  satelliteConfigs: SatelliteConfig[];
  ingestBuffers: Map<string, IngestBuffer<T>>;
  metricNames: string[];
  timeRange?: TimeRange;
  maxPoints?: number;
  drainInterval?: number;
  enabled?: boolean;
  /**
   * Optional caller-supplied ref that the hook populates with the live
   * worker client once the dynamic import finishes. Mirrors the
   * single-sat `useTimeSeriesStoreWorker`'s `clientRef` pattern so the
   * consumer can read `.current` from an earlier-declared handler
   * (e.g. `handleChartZoom`) and fire ad-hoc `zoomQuery` requests.
   */
  clientRef?: React.RefObject<MultiChartDataWorkerClient | null>;
  /**
   * Where the Worker loads DuckDB-wasm from. Required: uneri has no default
   * source (see `DuckDBInitOptions`).
   */
  duckDB: DuckDBInitOptions;
  /**
   * Whether the Worker compacts the satellites' tables (default true): off for
   * a loaded file, which keeps every row. May change while mounted.
   */
  compaction?: boolean;
}

export interface UseMultiSatelliteStoreWorkerReturn {
  data: MultiChartDataMap | null;
  isLoading: boolean;
}

function toWorkerSchema(schema: TableSchema): WorkerTableSchema {
  return {
    tableName: schema.tableName,
    columns: schema.columns,
    derived: schema.derived,
  };
}

function toWorkerConfigs(configs: SatelliteConfig[]): WorkerSatelliteConfig[] {
  return configs.map((c) => ({ id: c.id, label: c.label, color: c.color }));
}

/** The subset of `MultiChartDataWorkerClient` the schema step needs. */
export interface BaseSchemaSyncTarget {
  updateSchema(baseSchema: WorkerTableSchema): void;
}

/**
 * Tell the Worker about a changed base schema, and return the schema it now
 * holds.
 *
 * Called before any rows are built from `current`: a row tuple carries no
 * column names, so rows produced under a new schema would be read under the
 * old one — the derived SQL keeps the previous body radius and `mu`.
 *
 * Compares by content rather than identity so a caller that rebuilds an equal
 * schema object every render does not send a message every drain. The table
 * name is not compared: the Worker names a table per satellite, so the base
 * schema's own name is not what it uses.
 */
export function forwardBaseSchema<T extends TimePoint>(
  client: BaseSchemaSyncTarget,
  current: TableSchema<T>,
  sent: TableSchema<T>,
): TableSchema<T> {
  if (current === sent) return sent;
  const next = toWorkerSchema(current);
  const prev = toWorkerSchema(sent);
  if (!sameColumns(prev, next) || !sameDerived(prev, next)) {
    client.updateSchema(next);
  }
  return current;
}

/** Convert Worker result to viewer MultiChartDataMap. */
function toMultiChartDataMap(result: MultiChartDataResult): MultiChartDataMap {
  const map: MultiChartDataMap = {};
  for (const [metricName, data] of Object.entries(result)) {
    if (!data) {
      map[metricName] = null;
      continue;
    }
    map[metricName] = {
      t: data.t,
      values: data.values,
      series: data.series,
    };
  }
  return map;
}

export function useMultiSatelliteStoreWorker<T extends TimePoint>(
  options: UseMultiSatelliteStoreWorkerOptions<T>,
): UseMultiSatelliteStoreWorkerReturn {
  const {
    baseSchema,
    satelliteConfigs,
    ingestBuffers,
    metricNames,
    timeRange = null,
    maxPoints = 2000,
    drainInterval = 500,
    enabled = true,
    clientRef: externalClientRef,
    duckDB,
    compaction = true,
  } = options;
  const duckDBRef = useRef(duckDB);
  duckDBRef.current = duckDB;

  const [data, setData] = useState<MultiChartDataMap | null>(null);
  const [isLoading, setIsLoading] = useState(true);

  const baseSchemaRef = useRef(baseSchema);
  baseSchemaRef.current = baseSchema;
  // What the Worker was last told, so a change can be detected and forwarded.
  const sentSchemaRef = useRef(baseSchema);
  const configsRef = useRef(satelliteConfigs);
  configsRef.current = satelliteConfigs;
  const buffersRef = useRef(ingestBuffers);
  buffersRef.current = ingestBuffers;
  const metricNamesRef = useRef(metricNames);
  metricNamesRef.current = metricNames;
  const timeRangeRef = useRef(timeRange);
  timeRangeRef.current = timeRange;
  const maxPointsRef = useRef(maxPoints);
  maxPointsRef.current = maxPoints;
  const compactionRef = useRef(compaction);
  compactionRef.current = compaction;
  // `enabled` gates the Worker's lifecycle through the effect below. The drain
  // reads it too: a render that disables the hook may already have given it the
  // next source's buffers, and the timer runs until the effect is cleaned up.
  const enabledRef = useRef(enabled);
  enabledRef.current = enabled;

  const prevTimeRange = useRef(timeRange);
  const prevMaxPoints = useRef(maxPoints);
  const prevConfigIds = useRef(satelliteConfigs.map((c) => c.id).join(","));

  const clientRef = useRef<MultiChartDataWorkerClient | null>(null);

  // Note: this effect depends on `enabled` so the worker is (re)started
  // when the viewer transitions from single-sat / idle into multi-sat
  // mode (e.g. connecting to a sim with 2+ satellites AFTER the hook
  // has mounted). A previous version had `[]` deps and read
  // `enabledRef.current` at mount time, which meant the worker never
  // started unless `enabled` was already true at mount — breaking
  // every `noAutoConnect` entry flow.
  useEffect(() => {
    if (!enabled) return;

    // What the previous Worker answered describes the source it served.
    setData(null);
    setIsLoading(true);

    // Dynamic import to avoid bundling the Worker when not used
    let cancelled = false;
    let drainTimer = 0;

    (async () => {
      let ClientClass: typeof MultiChartDataWorkerClient;
      try {
        ({ MultiChartDataWorkerClient: ClientClass } = await import(
          "@sksat/uneri/multiWorkerClient"
        ));
      } catch (e) {
        console.error("useMultiSatelliteStoreWorker: failed to load Worker module:", e);
        return;
      }
      if (cancelled) return;

      const client = new ClientClass();
      clientRef.current = client;
      if (externalClientRef) {
        externalClientRef.current = client;
      }

      client.onData((result) => {
        setData(toMultiChartDataMap(result));
        setIsLoading(false);
      });

      client.onError((message) => {
        console.warn("useMultiSatelliteStoreWorker: Worker error:", message);
      });

      client.init(
        toWorkerSchema(baseSchemaRef.current),
        toWorkerConfigs(configsRef.current),
        metricNamesRef.current,
        { duckDB: duckDBRef.current },
      );
      sentSchemaRef.current = baseSchemaRef.current;

      client.configure(timeRangeRef.current, maxPointsRef.current);
      // What a new Worker starts with; the first drain sends a change.
      let sentCompaction = true;

      const drain = () => {
        if (cancelled || !enabledRef.current) return;

        sentSchemaRef.current = forwardBaseSchema(
          client,
          baseSchemaRef.current,
          sentSchemaRef.current,
        );

        // Before the rows, so the rows of a file are never compacted.
        if (compactionRef.current !== sentCompaction) {
          client.setCompaction(compactionRef.current);
          sentCompaction = compactionRef.current;
        }

        // Drain each satellite's IngestBuffer
        for (const [satId, buf] of buffersRef.current.entries()) {
          const rebuildData = buf.consumeRebuild();
          if (rebuildData !== null) {
            const rows = rebuildData.map((p) => baseSchemaRef.current.toRow(p));
            client.rebuild(satId, rows, buf.latestT);
          } else {
            const points = buf.drain();
            if (points.length > 0) {
              const rows = points.map((p) => baseSchemaRef.current.toRow(p));
              client.ingest(satId, rows, buf.latestT);
            }
          }
        }

        // Config changes
        if (
          timeRangeRef.current !== prevTimeRange.current ||
          maxPointsRef.current !== prevMaxPoints.current
        ) {
          client.configure(timeRangeRef.current, maxPointsRef.current);
          prevTimeRange.current = timeRangeRef.current;
          prevMaxPoints.current = maxPointsRef.current;
        }

        // Satellite config changes (added/removed/replaced)
        const currentConfigIds = configsRef.current.map((c) => c.id).join(",");
        if (currentConfigIds !== prevConfigIds.current) {
          client.updateConfigs(toWorkerConfigs(configsRef.current), metricNamesRef.current);
          prevConfigIds.current = currentConfigIds;
        }

        drainTimer = window.setTimeout(drain, drainInterval) as unknown as number;
      };

      drainTimer = window.setTimeout(drain, drainInterval) as unknown as number;
    })();

    return () => {
      cancelled = true;
      clearTimeout(drainTimer);
      clientRef.current?.dispose();
      clientRef.current = null;
      if (externalClientRef) {
        externalClientRef.current = null;
      }
    };
    // Everything else inside the effect is accessed via refs so their
    // identity changes don't re-run this effect; only `enabled` gates
    // (re)start of the worker lifecycle.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled]);

  return { data, isLoading };
}
