/**
 * CSV file SourceAdapter.
 *
 * Reads a CSV file via FileReader, sends it to a Web Worker for chunked
 * parsing, and translates worker messages into SourceEvents.
 *
 * The CSV metadata is normalized into SimInfo via normalizeMetadata,
 * so downstream consumers only deal with SimInfo.
 */

import type { CSVMetadata } from "../orbit.js";
import { initArika } from "../wasm/arikaInit.js";
import type { BodyCatalog } from "./bodyCatalog.js";
import { type CentralBody, describeCentralBodyError, resolveCentralBody } from "./centralBody.js";
import type { CSVWorkerMessage } from "./csvParseLogic.js";
import { csvMetadataToSimInfo } from "./normalizeMetadata.js";
import { withChartScalars } from "./orbitDerived.js";
import type { SourceAdapter, SourceEventHandler, SourceId } from "./types.js";

export class CSVFileAdapter implements SourceAdapter {
  readonly sourceId: SourceId;

  private worker: Worker | null = null;
  private reader: FileReader | null = null;
  private onEvent: SourceEventHandler;
  private file: File;
  private stopped = false;
  /**
   * Which load is current. `stopped` cannot stand in for this: a restart clears
   * it, so a callback of the load before would read it as its own go-ahead.
   */
  private loadGeneration = 0;

  /**
   * `bodyCatalog` extends the bodies whose constants a recording may leave
   * out, for a consumer simulating around one this viewer does not ship.
   */
  constructor(
    sourceId: SourceId,
    file: File,
    onEvent: SourceEventHandler,
    bodyCatalog?: BodyCatalog,
  ) {
    this.sourceId = sourceId;
    this.onEvent = onEvent;
    this.file = file;
    this.bodyCatalog = bodyCatalog;
  }

  private bodyCatalog: BodyCatalog | undefined;
  /** The body this file's orbits are measured against, resolved from its
   * metadata as soon as that arrives. */
  private centralBody: CentralBody | null = null;

  start(): void {
    // Make restart safe: kill any in-flight read/worker first, then reset
    // per-load state (stop() sets `stopped`; the reset below re-arms it).
    this.stop();
    this.estimatedDt = null;
    this.lastTByEntity.clear();
    this.entityPaths.clear();
    this.pendingMetadata = null;
    this.centralBody = null;
    this.infoEmitted = false;
    this.stopped = false;

    const generation = ++this.loadGeneration;
    const isCurrent = () => !this.stopped && this.loadGeneration === generation;

    const reader = new FileReader();
    this.reader = reader;
    reader.onload = () => {
      if (!isCurrent()) return; // Cancelled while reading
      const text = reader.result as string;
      // The chart scalars need `arika-wasm`, and the file input is usable
      // before the app has finished loading it.
      initArika()
        .catch((e) => {
          console.warn("CSVFileAdapter: arika WASM failed to load:", e);
        })
        .then(() => {
          if (!isCurrent()) return; // Cancelled or restarted while loading
          this.startWorker(text);
        });
    };
    reader.onerror = () => {
      if (!isCurrent()) return;
      this.onEvent(this.sourceId, {
        kind: "error",
        message: `Failed to read file: ${this.file.name}`,
      });
    };
    reader.readAsText(this.file);
  }

  stop(): void {
    this.stopped = true;
    if (this.reader) {
      this.reader.abort();
      this.reader = null;
    }
    if (this.worker) {
      this.worker.terminate();
      this.worker = null;
    }
  }

  private startWorker(text: string): void {
    this.worker = new Worker(new URL("./csvParseWorker.ts", import.meta.url), { type: "module" });

    this.worker.onmessage = (e: MessageEvent<CSVWorkerMessage>) => {
      this.handleWorkerMessage(e.data);
    };

    this.worker.onerror = (err: ErrorEvent) => {
      this.onEvent(this.sourceId, {
        kind: "error",
        message: `CSV worker error: ${err.message ?? "unknown"}`,
      });
    };

    this.worker.postMessage({ type: "parse", text });
  }

  private pendingMetadata: CSVMetadata | null = null;
  private infoEmitted = false;
  /** Estimated time step [s]; null until two same-entity timestamps are seen. */
  private estimatedDt: number | null = null;
  /** Last seen timestamp per entity, persisted across chunks for dt estimation. */
  private lastTByEntity = new Map<string, number>();

  /** Every entity the rows named, which is where the satellites come from. */
  private entityPaths = new Set<string>();

  /** Fallback dt when a file has fewer than two same-entity points. */
  private static readonly DEFAULT_DT = 10;

  private handleWorkerMessage(msg: CSVWorkerMessage): void {
    const id = this.sourceId;

    switch (msg.type) {
      case "metadata": {
        // Resolved here, once, rather than when the file completes: the
        // history chunks below reach the charts first, so finding out then
        // that they cannot be measured would be after the fact.
        const resolved = resolveCentralBody(
          {
            bodyId: msg.metadata.centralBody,
            mu: msg.metadata.mu,
            bodyRadius: msg.metadata.centralBodyRadius,
          },
          this.bodyCatalog,
        );
        if (!resolved.ok) {
          this.onEvent(id, {
            kind: "error",
            message: `${this.file.name}: ${describeCentralBodyError(resolved.error)}`,
          });
          this.stop();
          return;
        }
        this.centralBody = resolved.body;
        // Held until "complete", where info is emitted with the final dt
        this.pendingMetadata = msg.metadata;
        break;
      }

      case "chunk": {
        const body = this.centralBody;
        if (body == null) {
          // The Worker posts metadata first, so there is no body to measure
          // these points against.
          this.onEvent(id, {
            kind: "error",
            message: `${this.file.name}: the rows arrived before the file said which body they are around`,
          });
          this.stop();
          return;
        }

        for (const p of msg.points) {
          if (p.entityPath) this.entityPaths.add(p.entityPath);
        }

        // Estimate dt from consecutive points of the SAME entity. Multi-sat
        // CSVs interleave entities row by row (sat1@t0, sat2@t0, sat1@t1, …),
        // so naive points[1].t - points[0].t would latch dt = 0. Last-seen
        // timestamps persist across chunks so chunk boundaries don't prevent
        // detection.
        if (this.estimatedDt === null) {
          for (const p of msg.points) {
            const key = p.entityPath ?? "default";
            const prevT = this.lastTByEntity.get(key);
            if (prevT !== undefined && p.t > prevT) {
              this.estimatedDt = p.t - prevT;
              break;
            }
            this.lastTByEntity.set(key, p.t);
          }
        }
        // Info emission is deferred to "complete": dt latches on the first
        // same-entity increasing timestamp pair, which may only appear in a
        // later chunk (many satellites interleaved, or a pair split across
        // the chunk boundary), so emitting info here could bake in the
        // fallback dt.
        this.onEvent(id, {
          kind: "history-chunk",
          points: withChartScalars(msg.points, body),
          done: false,
        });
        break;
      }

      case "complete":
        // Emit info with the final dt estimate before signalling completion
        if (!this.infoEmitted && this.pendingMetadata && this.centralBody) {
          const info = csvMetadataToSimInfo(
            this.pendingMetadata,
            this.file.name,
            this.estimatedDt ?? CSVFileAdapter.DEFAULT_DT,
            this.centralBody,
            msg.torqueModels,
            [...this.entityPaths],
          );
          this.onEvent(id, { kind: "info", info });
          this.infoEmitted = true;
        }
        this.onEvent(id, { kind: "history-chunk", points: [], done: true });
        this.onEvent(id, { kind: "complete" });
        // Clean up worker
        if (this.worker) {
          this.worker.terminate();
          this.worker = null;
        }
        break;

      case "error":
        this.onEvent(id, { kind: "error", message: msg.message });
        // Worker errors are fatal — no further messages will arrive.
        if (this.worker) {
          this.worker.terminate();
          this.worker = null;
        }
        break;
    }
  }
}
