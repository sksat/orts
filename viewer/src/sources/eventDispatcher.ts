/**
 * Pure event dispatch logic for routing SourceEvents into buffers.
 *
 * No React dependency. No Worker dependency. Fully testable.
 *
 * The dispatcher mutates the RuntimeBuffers and RuntimeState objects
 * passed to it, which the React hook (useSourceRuntime) syncs back
 * to React state after each event.
 */

import { TORQUE_CHART_METRICS } from "../chartMetrics.js";
import { isSatellite } from "../entityKind.js";
import { type OrbitPoint, torqueComponent } from "../orbit.js";
import { forgetLargestForces, noteForces } from "../surfaceForces.js";
import type { TrailBuffer } from "../utils/TrailBuffer.js";
import type {
  SatelliteInfo,
  SimInfo,
  SourceConnectionState,
  SourceEvent,
  SourceId,
} from "./types.js";

// Chart row conversion

const RAD_TO_DEG = 180.0 / Math.PI;

export function orbitPointToChartRow(p: OrbitPoint): Record<string, number> {
  const accelDrag = p.accel_drag ?? 0;
  const accelSrp = p.accel_srp ?? 0;
  const accelSun = p.accel_third_body_sun ?? 0;
  const accelMoon = p.accel_third_body_moon ?? 0;
  return {
    t: p.t,
    // A value the source did not give stays `NaN` rather than 0: the charts
    // draw a gap where there is no value, where a zero would read as a
    // measurement. The torque columns below do the same.
    altitude: p.altitude ?? Number.NaN,
    energy: p.specific_energy ?? Number.NaN,
    angular_momentum: p.angular_momentum ?? Number.NaN,
    velocity: p.velocity_mag ?? Number.NaN,
    a: p.a,
    e: p.e,
    inc_deg: p.inc * RAD_TO_DEG,
    raan_deg: p.raan * RAD_TO_DEG,
    accel_gravity: p.accel_gravity ?? 0,
    accel_drag: accelDrag,
    accel_srp: accelSrp,
    accel_third_body_sun: accelSun,
    accel_third_body_moon: accelMoon,
    accel_perturbation_total: accelDrag + accelSrp + accelSun + accelMoon,
    ...Object.fromEntries(
      TORQUE_CHART_METRICS.map((metric) => [metric, torqueComponent(p, metric) ?? Number.NaN]),
    ),
  };
}

// Buffer / state interfaces

/** Minimal ChartBuffer interface used by the dispatcher. */
export interface ChartBufferLike {
  push(values: Record<string, number>): void;
  clear(): void;
}

/** Minimal IngestBuffer interface used by the dispatcher. */
export interface IngestBufferLike<T> {
  push(point: T): void;
  markRebuild(points: T[]): void;
  readonly latestT: number;
}

export interface RuntimeBuffers {
  trailBuffers: Map<string, TrailBuffer>;
  ingestBuffers: Map<string, IngestBufferLike<OrbitPoint>>;
  chartBuffer: ChartBufferLike;
  streamingCount: number;
  /** Tracks whether a chunked load has started (to clear stale data on first chunk). */
  chunkLoadStarted: boolean;
}

export type ServerState = "unknown" | "idle" | "running" | "paused";

export interface RuntimeState {
  simInfo: SimInfo | null;
  serverState: ServerState;
  terminatedSatellites: Set<string>;
  connectionState: SourceConnectionState;
  textureRevision: number;
}

// Buffer helpers

function getOrCreate<T>(map: Map<string, T>, id: string, factory: () => T): T {
  let item = map.get(id);
  if (!item) {
    item = factory();
    map.set(id, item);
  }
  return item;
}

/**
 * How much of a satellite's trail a buffer keeps.
 *
 * - `"bounded"`: a stream's trail, which has no end and keeps the recent part.
 * - `"whole"`: a file's trail, which is finite and keeps every point, so
 *   playback and the point count cover the whole file.
 */
export type TrailRetention = "bounded" | "whole";

/** Factory for TrailBuffer — imported dynamically to avoid circular deps. */
let trailBufferFactory: (id: string, retention: TrailRetention) => TrailBuffer;

export function setTrailBufferFactory(
  factory: (id: string, retention: TrailRetention) => TrailBuffer,
): void {
  trailBufferFactory = factory;
}

/** Factory for IngestBuffer — injected to avoid uneri Worker dependency in tests. */
let ingestBufferFactory: (id: string) => IngestBufferLike<OrbitPoint>;

export function setIngestBufferFactory(
  factory: (id: string) => IngestBufferLike<OrbitPoint>,
): void {
  ingestBufferFactory = factory;
}

function getOrCreateTrailBuffer(
  map: Map<string, TrailBuffer>,
  id: string,
  retention: TrailRetention = "bounded",
): TrailBuffer {
  return getOrCreate(map, id, () => trailBufferFactory(id, retention));
}

/**
 * The buffer feeding a satellite's charts, or null for any other entity: only
 * the satellites have charts, so nothing would drain a buffer kept for a body
 * or a bare trajectory.
 *
 * A new buffer starts with an empty rebuild: the DuckDB table behind it can
 * outlive the buffer (the single-satellite table lives as long as its worker),
 * and the rebuild replaces the rows an earlier run or file left there. The
 * points pushed after it join the rebuild, or arrive as appends once the worker
 * has taken it.
 */
function getOrCreateIngestBuffer(
  map: Map<string, IngestBufferLike<OrbitPoint>>,
  id: string,
): IngestBufferLike<OrbitPoint> | null {
  if (!isSatellite(id)) return null;
  return getOrCreate(map, id, () => {
    const buf = ingestBufferFactory(id);
    buf.markRebuild([]);
    return buf;
  });
}

/** Start a file load: forget what the previous source left in every buffer. */
function startFileLoad(buffers: RuntimeBuffers): void {
  // Dropped rather than cleared: a file's trails keep every point, which the
  // trails a stream created do not.
  buffers.trailBuffers.clear();
  buffers.chartBuffer.clear();
  for (const buf of buffers.ingestBuffers.values()) buf.markRebuild([]);
}

/** Add a point to the live chart, which plots a satellite.
 *
 * The buffer is one series with no entity of its own, so a body or a bare
 * trajectory recorded beside the satellite would be interleaved with it.
 */
function pushChartRow(buffers: RuntimeBuffers, point: OrbitPoint): void {
  if (isSatellite(point.entityPath ?? "default")) {
    buffers.chartBuffer.push(orbitPointToChartRow(point));
  }
}

/** Add a sample to an entity's trail, and its forces to the scale they are drawn to. */
function pushTrailPoint(
  buffers: RuntimeBuffers,
  id: string,
  point: OrbitPoint,
  retention?: TrailRetention,
): void {
  const trail = getOrCreateTrailBuffer(buffers.trailBuffers, id, retention);
  noteForces(trail, point);
  trail.push(point);
}

// Event classification

/**
 * Returns true for `SourceEvent` kinds that modify trail/ingest/chart
 * buffers and therefore require a chart re-render (via the runtime's
 * `chartBufferVersion` bump).
 *
 * Notably includes `range-response`: both the proactive initial
 * `query_range` and user chart-zoom requests deliver enriched historical
 * data through range-response events. Omitting this kind would leave the
 * chart stale until the next streaming state message arrived — visible as
 * "I zoomed in but the chart didn't update until new data arrived".
 */
export function isDataBumpEvent(event: SourceEvent): boolean {
  return (
    event.kind === "state" ||
    event.kind === "history" ||
    event.kind === "history-chunk" ||
    event.kind === "range-response"
  );
}

// Event dispatcher

/**
 * Create an event dispatcher that routes SourceEvents into buffers/state.
 * Ignores events from non-active sources (stale event discard).
 */
/** Put a satellite into an Info snapshot, replacing the entry with its id.
 *
 * Replacing in place rather than appending keeps the order stable, so a
 * repeated announcement does not reorder what the viewer lists. Without a
 * snapshot there is nothing to merge into: the server sends `info` on connect,
 * before any announcement.
 */
export function upsertSatellite(info: SimInfo | null, satellite: SatelliteInfo): SimInfo | null {
  if (!info) return info;
  const at = info.satellites.findIndex((s) => s.id === satellite.id);
  const satellites =
    at === -1
      ? [...info.satellites, satellite]
      : info.satellites.map((s, i) => (i === at ? satellite : s));
  return { ...info, satellites };
}

export function createEventDispatcher(
  buffers: RuntimeBuffers,
  state: RuntimeState,
  activeSourceId: SourceId | null,
): (sourceId: SourceId, event: SourceEvent) => void {
  return (sourceId: SourceId, event: SourceEvent) => {
    if (activeSourceId !== null && sourceId !== activeSourceId) {
      return;
    }

    switch (event.kind) {
      case "satellite-added":
        state.simInfo = upsertSatellite(state.simInfo, event.satellite);
        break;

      case "info":
        state.simInfo = event.info;
        state.serverState = "running";
        // Don't override "loading" state (file sources stay loading until complete)
        if (state.connectionState !== "loading") {
          state.connectionState = "connected";
        }
        break;

      case "state": {
        const id = event.point.entityPath ?? "default";
        getOrCreateIngestBuffer(buffers.ingestBuffers, id)?.push(event.point);
        pushTrailPoint(buffers, id, event.point);
        pushChartRow(buffers, event.point);
        buffers.streamingCount++;
        break;
      }

      case "history": {
        const byId = new Map<string, OrbitPoint[]>();
        // Clear existing trail data to avoid stale points from prior sessions
        for (const buf of buffers.trailBuffers.values()) {
          buf.clear();
          forgetLargestForces(buf);
        }
        buffers.chartBuffer.clear();
        for (const point of event.points) {
          const id = point.entityPath ?? "default";
          let arr = byId.get(id);
          if (!arr) {
            arr = [];
            byId.set(id, arr);
          }
          arr.push(point);
          pushTrailPoint(buffers, id, point);
          pushChartRow(buffers, point);
        }
        for (const [id, pts] of byId) {
          getOrCreateIngestBuffer(buffers.ingestBuffers, id)?.markRebuild(pts);
        }
        buffers.streamingCount = 0;
        break;
      }

      case "history-chunk": {
        // A file load: every point goes into a whole trail and into DuckDB.
        if (!buffers.chunkLoadStarted && event.points.length > 0) {
          startFileLoad(buffers);
          buffers.chunkLoadStarted = true;
        }
        for (const point of event.points) {
          const id = point.entityPath ?? "default";
          pushTrailPoint(buffers, id, point, "whole");
          getOrCreateIngestBuffer(buffers.ingestBuffers, id)?.push(point);
          pushChartRow(buffers, point);
        }
        if (event.done) {
          // A file with no points still replaces what was shown before it.
          if (!buffers.chunkLoadStarted) startFileLoad(buffers);
          buffers.chunkLoadStarted = false; // reset for next load
        }
        break;
      }

      case "terminated":
        console.log(
          `Satellite ${event.entityPath} terminated at t=${event.t.toFixed(2)}s: ${event.reason}`,
        );
        state.terminatedSatellites = new Set(state.terminatedSatellites);
        state.terminatedSatellites.add(event.entityPath);
        break;

      case "server-state":
        if (event.state === "idle") {
          state.serverState = "idle";
          state.simInfo = null;
        } else if (event.state === "paused") {
          state.serverState = "paused";
        } else if (event.state === "running") {
          state.serverState = "running";
        }
        break;

      case "textures-ready":
        state.textureRevision++;
        break;

      case "complete":
        state.connectionState = "complete";
        break;

      case "error":
        console.error("Source error:", event.message);
        state.connectionState = "error";
        break;

      case "range-response":
        // Merge response points into trail/ingest/chart buffers. The
        // caller (useWebSocketSource.handleQueryRangeResponse) has
        // already merged the raw server response with any streaming tail
        // points via `mergeQueryRangePoints`, so `event.points` is the
        // authoritative post-merge view — it is safe to clear-and-rebuild
        // each buffer from it.
        //
        // Updating chartBuffer here is load-bearing for the live-mode
        // chart path in useSimulationData: without it, the
        // `chartBufferVersion` bump on this event would re-run the chart
        // memo against unchanged chartBuffer data (a silent no-op),
        // leaving the live chart sparse until the next streaming state
        // message arrived.
        if (event.points.length > 0) {
          const rangeId = event.points[0].entityPath ?? "default";
          const trailBuf = getOrCreateTrailBuffer(buffers.trailBuffers, rangeId);
          trailBuf.clear();
          for (const point of event.points) noteForces(trailBuf, point);
          trailBuf.pushMany(event.points);
          getOrCreateIngestBuffer(buffers.ingestBuffers, rangeId)?.markRebuild(event.points);
          if (isSatellite(rangeId)) buffers.chartBuffer.clear();
          for (const point of event.points) {
            pushChartRow(buffers, point);
          }
        }
        break;
    }
  };
}
