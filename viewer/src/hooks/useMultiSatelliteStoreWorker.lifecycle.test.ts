import type { DuckDBInitOptions, IngestBuffer, TableSchema, TimePoint } from "@sksat/uneri";
import type { MultiChartDataResult } from "@sksat/uneri/multiWorkerClient";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type UseMultiSatelliteStoreWorkerReturn,
  useMultiSatelliteStoreWorker,
} from "./useMultiSatelliteStoreWorker.js";

interface FakeClient {
  emit: (data: MultiChartDataResult) => void;
  rows: Map<string, number[]>;
}

/** Each client the hook created, with the rows it was handed per satellite. */
const clients = vi.hoisted(() => [] as FakeClient[]);

vi.mock("@sksat/uneri/multiWorkerClient", () => ({
  MultiChartDataWorkerClient: class implements FakeClient {
    emit: (data: MultiChartDataResult) => void = () => {};
    rows = new Map<string, number[]>();
    constructor() {
      clients.push(this);
    }
    onData(callback: (data: MultiChartDataResult) => void) {
      this.emit = callback;
    }
    onError() {}
    init() {}
    configure() {}
    updateConfigs() {}
    updateSchema() {}
    setCompaction() {}
    ingest(id: string, rows: number[][]) {
      this.rows.set(id, [...(this.rows.get(id) ?? []), ...rows.map((r) => r[0])]);
    }
    rebuild(id: string, rows: number[][]) {
      this.rows.set(
        id,
        rows.map((r) => r[0]),
      );
    }
    dispose() {}
  },
}));

const SCHEMA: TableSchema<TimePoint> = {
  tableName: "orbit",
  columns: [{ name: "t", type: "DOUBLE" }],
  derived: [],
  toRow: (p) => [p.t],
};

/** What the drain loop reads of an IngestBuffer. */
class FakeBuffer {
  private pending: TimePoint[];
  latestT: number;
  constructor(ts: number[]) {
    this.pending = ts.map((t) => ({ t }));
    this.latestT = ts.at(-1) ?? Number.NEGATIVE_INFINITY;
  }
  consumeRebuild(): TimePoint[] | null {
    return null;
  }
  drain(): TimePoint[] {
    const points = this.pending;
    this.pending = [];
    return points;
  }
}

type Buffers = Map<string, IngestBuffer<TimePoint>>;
const buffersOf = (id: string, ts: number[]): Buffers =>
  new Map([[id, new FakeBuffer(ts) as unknown as IngestBuffer<TimePoint>]]);

interface HostProps {
  enabled: boolean;
  ingestBuffers: Buffers;
  /** Runs while the render is in progress, before its effects. */
  duringRender?: () => void;
}

let root: Root;
let latest: UseMultiSatelliteStoreWorkerReturn;

function Host({ enabled, ingestBuffers, duringRender }: HostProps) {
  latest = useMultiSatelliteStoreWorker({
    baseSchema: SCHEMA,
    satelliteConfigs: [],
    ingestBuffers,
    metricNames: [],
    enabled,
    // Never loaded: the client is a fake.
    duckDB: {} as DuckDBInitOptions,
  });
  duringRender?.();
  return null;
}

/** Render, and let the hook's dynamic import of the client finish. */
const render = (props: HostProps) =>
  act(async () => {
    root.render(createElement(Host, props));
    await vi.dynamicImportSettled();
  });

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  clients.length = 0;
  root = createRoot(document.createElement("div"));
});

afterEach(() => {
  act(() => root.unmount());
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("useMultiSatelliteStoreWorker", () => {
  it("drains the buffers it is given", async () => {
    await render({ enabled: true, ingestBuffers: buffersOf("a", [0, 10]) });
    vi.advanceTimersByTime(500);
    expect(clients[0].rows.get("a")).toEqual([0, 10]);
  });

  // The drain timer is only cleared by the effect's cleanup, which runs after
  // the render that disables the hook. A drain in between must not take the
  // rows of the source that replaced this one: its own Worker needs them.
  it("leaves the next source's buffers alone once it is disabled", async () => {
    await render({ enabled: true, ingestBuffers: buffersOf("a", [0, 10]) });

    const next = buffersOf("default", [0, 10, 20]);
    await render({
      enabled: false,
      ingestBuffers: next,
      duringRender: () => vi.advanceTimersByTime(500),
    });

    expect(clients[0].rows.has("default")).toBe(false);
    expect(next.get("default")?.drain()).toHaveLength(3);
  });

  it("drops the previous Worker's data when a new Worker starts", async () => {
    const ingestBuffers = buffersOf("a", []);
    await render({ enabled: true, ingestBuffers });
    act(() => clients[0].emit({ altitude: { t: Float64Array.of(0), values: [], series: [] } }));
    expect(latest.data?.altitude?.t).toEqual(Float64Array.of(0));

    await render({ enabled: false, ingestBuffers });
    await render({ enabled: true, ingestBuffers });

    expect(clients).toHaveLength(2);
    expect(latest).toEqual({ data: null, isLoading: true });
  });
});
