import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DuckDBInitOptions } from "../db/duckdb.js";
import { IngestBuffer } from "../db/IngestBuffer.js";
import type { ChartDataMap, TableSchema, TimePoint } from "../types.js";
import type { UseTimeSeriesStoreReturn } from "./useTimeSeriesStore.js";
import { useTimeSeriesStoreWorker } from "./useTimeSeriesStoreWorker.js";

/** Each client the hook created, with the callback its Worker would call. */
const clients = vi.hoisted(() => [] as { emit: (data: ChartDataMap) => void }[]);

vi.mock("../worker/chartDataWorkerClient.js", () => ({
  ChartDataWorkerClient: class {
    emit: (data: ChartDataMap) => void = () => {};
    constructor() {
      clients.push(this);
    }
    onData(callback: (data: ChartDataMap) => void) {
      this.emit = callback;
    }
    onError() {}
    init() {}
    configure() {}
    updateSchema() {}
    ingest() {}
    rebuild() {}
    setCompaction() {}
    dispose() {}
  },
}));

const SCHEMA: TableSchema<TimePoint> = {
  tableName: "orbit",
  columns: [{ name: "t", type: "DOUBLE" }],
  derived: [],
  toRow: (p) => [p.t],
};
/** Never loaded: the client is a fake. */
const duckDB = {} as DuckDBInitOptions;
const ingestBufferRef = { current: new IngestBuffer<TimePoint>() };

let root: Root;
let latest: UseTimeSeriesStoreReturn;

function Host({ enabled }: { enabled: boolean }) {
  latest = useTimeSeriesStoreWorker({ schema: SCHEMA, ingestBufferRef, enabled, duckDB });
  return null;
}

const render = (enabled: boolean) => act(() => root.render(createElement(Host, { enabled })));

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  clients.length = 0;
  root = createRoot(document.createElement("div"));
});

afterEach(() => {
  act(() => root.unmount());
  vi.unstubAllGlobals();
});

describe("useTimeSeriesStoreWorker", () => {
  // A new Worker that has sent no rows does not send an empty result either, so
  // the hook cannot wait for it to replace what the previous one answered.
  it("drops the previous Worker's data when a new Worker starts", () => {
    render(true);
    act(() => clients[0].emit({ t: Float64Array.of(0, 490) }));
    expect(latest.data?.t).toEqual(Float64Array.of(0, 490));

    render(false);
    render(true);

    expect(clients).toHaveLength(2);
    expect(latest).toEqual({ data: null, isLoading: true });
  });
});
