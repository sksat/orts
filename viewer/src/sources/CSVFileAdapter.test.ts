import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CSVWorkerMessage } from "./csvParseLogic.js";
import { ORBIT_DERIVED_STRIDE } from "./orbitDerived.js";
import type { SourceEvent, SourceId } from "./types.js";

/// Records what the derived batch was asked to compute against.
const derivedCalls: { mu: number; bodyRadius: number }[] = [];

/// Lets a test hold `initArika()` pending, or fail it.
const pendingInits: (() => void)[] = [];
let holdInit = false;
let failBatch = false;

vi.mock("../wasm/arikaInit.js", () => ({
  initArika: () =>
    holdInit ? new Promise<void>((resolve) => pendingInits.push(resolve)) : Promise.resolve(),
  // The value at each position of the batch's output is its index in it, so a
  // field reading the wrong one shows.
  orbit_derived_batch: (states: Float64Array, mu: number, bodyRadius: number) => {
    if (failBatch) throw new Error("wasm not initialised");
    derivedCalls.push({ mu, bodyRadius });
    return Float64Array.from({ length: (states.length / 6) * ORBIT_DERIVED_STRIDE }, (_, i) => i);
  },
}));

const { CSVFileAdapter } = await import("./CSVFileAdapter.js");

// Mock Worker
class MockWorker {
  static instances: MockWorker[] = [];
  onmessage: ((e: { data: CSVWorkerMessage }) => void) | null = null;
  terminated = false;
  postedMessages: unknown[] = [];

  constructor() {
    MockWorker.instances.push(this);
  }

  postMessage(data: unknown) {
    this.postedMessages.push(data);
  }

  terminate() {
    this.terminated = true;
  }

  // Test helper: simulate worker responses
  simulateMessage(msg: CSVWorkerMessage) {
    this.onmessage?.({ data: msg });
  }
}

// Mock FileReader
class MockFileReader {
  static instances: MockFileReader[] = [];
  result: string | null = null;
  onload: (() => void) | null = null;

  constructor() {
    MockFileReader.instances.push(this);
  }

  readAsText(_file: File) {
    // Simulate synchronous read completion for test determinism
    this.result = "mock csv content";
    this.onload?.();
  }

  abort() {
    // No-op for testing
  }
}

beforeEach(() => {
  derivedCalls.length = 0;
  pendingInits.length = 0;
  holdInit = false;
  failBatch = false;
  MockWorker.instances = [];
  MockFileReader.instances = [];
  vi.stubGlobal("Worker", function MockWorkerConstructor() {
    return new MockWorker();
  });
  vi.stubGlobal("FileReader", MockFileReader);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

/// The worker is started from a promise chain, so it exists a microtask later.
async function latestWorker(): Promise<MockWorker> {
  await Promise.resolve();
  await Promise.resolve();
  const worker = MockWorker.instances.at(-1);
  expect(worker).toBeDefined();
  return worker as MockWorker;
}

function collectEvents(sourceId: SourceId) {
  const events: SourceEvent[] = [];
  const handler = (id: SourceId, e: SourceEvent) => {
    expect(id).toBe(sourceId);
    events.push(e);
  };
  return { events, handler };
}

describe("CSVFileAdapter", () => {
  it("defers info event until complete (dt needs the full file)", async () => {
    const { events, handler } = collectEvents("csv-0");
    const file = new File(["0,7000,0,0,0,7.5,0"], "test.csv");
    const adapter = new CSVFileAdapter("csv-0", file, handler);
    adapter.start();

    const worker = await latestWorker();

    // Metadata alone should NOT emit info yet
    worker.simulateMessage({
      type: "metadata",
      metadata: {
        epochJd: 2451545.0,
        mu: 398600.4418,
        centralBody: "earth",
        centralBodyRadius: 6378.137,
        satelliteName: null,
        satellites: null,
      },
    });
    expect(events).toHaveLength(0);

    // First chunk triggers info + history-chunk
    const point1 = {
      t: 0,
      x: 7000,
      y: 0,
      z: 0,
      vx: 0,
      vy: 7.5,
      vz: 0,
      a: 7000,
      e: 0,
      inc: 0,
      raan: 0,
      omega: 0,
      nu: 0,
      accel_gravity: 0,
      accel_drag: 0,
      accel_srp: 0,
      accel_third_body_sun: 0,
      accel_third_body_moon: 0,
    };
    const point2 = { ...point1, t: 5 };
    worker.simulateMessage({ type: "chunk", points: [point1, point2] });

    // Chunks stream through immediately; info waits for the final dt
    expect(events).toHaveLength(1);
    expect(events[0].kind).toBe("history-chunk");

    worker.simulateMessage({ type: "complete", totalPoints: 2 });
    const info = events.find((e) => e.kind === "info");
    expect(info).toBeDefined();
    if (info?.kind === "info") {
      expect(info.info.epoch_jd).toBe(2451545.0);
      expect(info.info.dt).toBe(5); // estimated from points
    }
  });

  it("emits history-chunk events from chunk worker messages", async () => {
    const { events, handler } = collectEvents("csv-0");
    const file = new File(["data"], "test.csv");
    const adapter = new CSVFileAdapter("csv-0", file, handler);
    adapter.start();

    const worker = await latestWorker();

    const point = {
      t: 0,
      x: 7000,
      y: 0,
      z: 0,
      vx: 0,
      vy: 7.5,
      vz: 0,
      a: 7000,
      e: 0,
      inc: 0,
      raan: 0,
      omega: 0,
      nu: 0,
      accel_gravity: 0,
      accel_drag: 0,
      accel_srp: 0,
      accel_third_body_sun: 0,
      accel_third_body_moon: 0,
    };

    worker.simulateMessage({
      type: "metadata",
      metadata: {
        epochJd: null,
        mu: null,
        centralBody: null,
        centralBodyRadius: null,
        satelliteName: null,
        satellites: null,
      },
    });
    worker.simulateMessage({ type: "chunk", points: [point] });
    expect(events).toHaveLength(1);
    expect(events[0].kind).toBe("history-chunk");
    if (events[0].kind === "history-chunk") {
      expect(events[0].done).toBe(false);
      expect(events[0].points).toHaveLength(1);
    }
  });

  it("emits complete on worker complete message", async () => {
    const { events, handler } = collectEvents("csv-0");
    const file = new File(["data"], "test.csv");
    const adapter = new CSVFileAdapter("csv-0", file, handler);
    adapter.start();

    const worker = await latestWorker();

    worker.simulateMessage({ type: "complete", totalPoints: 100 });
    expect(events.some((e) => e.kind === "history-chunk" && e.done === true)).toBe(true);
    expect(events.some((e) => e.kind === "complete")).toBe(true);
  });

  it("stop terminates worker", async () => {
    const { handler } = collectEvents("csv-0");
    const file = new File(["data"], "test.csv");
    const adapter = new CSVFileAdapter("csv-0", file, handler);
    adapter.start();

    const worker = await latestWorker();
    adapter.stop();
    expect(worker.terminated).toBe(true);
  });

  describe("chart scalars", () => {
    const row = {
      t: 0,
      x: 7000,
      y: 0,
      z: 0,
      vx: 0,
      vy: 7.5,
      vz: 0,
      a: 6920,
      e: 0.01,
      inc: 0.1,
      raan: 0.2,
      omega: 0.3,
      nu: 0.4,
    };
    const metadata = {
      epochJd: null,
      mu: 42_000,
      centralBody: null,
      centralBodyRadius: 1234,
      satelliteName: null,
      satellites: null,
    };

    async function pointsOf(rows: (typeof row)[]) {
      const { events, handler } = collectEvents("csv-0");
      new CSVFileAdapter("csv-0", new File(["data"], "test.csv"), handler).start();
      const worker = await latestWorker();
      worker.simulateMessage({ type: "metadata", metadata });
      worker.simulateMessage({ type: "chunk", points: rows });
      const chunk = events.find((e) => e.kind === "history-chunk");
      return chunk?.kind === "history-chunk" ? chunk.points : [];
    }

    it("derives them against the file's central body, and keeps its elements", async () => {
      const points = await pointsOf([row, { ...row, t: 10 }]);

      expect(derivedCalls).toEqual([{ mu: 42_000, bodyRadius: 1234 }]);
      expect(points[0]).toMatchObject({
        ...row,
        altitude: 6,
        specific_energy: 7,
        angular_momentum: 8,
        velocity_mag: 9,
      });
      expect(points[1]).toMatchObject({ t: 10, a: 6920, altitude: 16, velocity_mag: 19 });
    });

    it("leaves a gap, and keeps the states, where the batch cannot run", async () => {
      vi.spyOn(console, "warn").mockImplementation(() => {});
      failBatch = true;
      const [p] = await pointsOf([row]);

      expect(p).toMatchObject(row);
      expect(p.altitude).toBeNaN();
      expect(p.velocity_mag).toBeNaN();
    });
  });

  it("starts one worker when restarted while the wasm is loading", async () => {
    holdInit = true;
    const { handler } = collectEvents("csv-0");
    const adapter = new CSVFileAdapter("csv-0", new File(["data"], "test.csv"), handler);
    adapter.start();
    adapter.start();
    for (const resolve of pendingInits) resolve();
    await latestWorker();

    expect(MockWorker.instances).toHaveLength(1);
  });

  // dt estimation must compare timestamps of the SAME entity. Multi-sat CSVs
  // interleave entities row by row, so naive consecutive-row deltas would
  // produce dt = 0 (and previously latched it permanently).
  describe("entity-aware dt estimation", () => {
    const metadata = {
      epochJd: null,
      mu: null,
      centralBody: null,
      centralBodyRadius: null,
      satelliteName: null,
      satellites: ["sat1", "sat2"],
    };

    function makePoint(entityPath: string, t: number) {
      return {
        t,
        x: 7000,
        y: 0,
        z: 0,
        vx: 0,
        vy: 7.5,
        vz: 0,
        a: 7000,
        e: 0,
        inc: 0,
        raan: 0,
        omega: 0,
        nu: 0,
        entityPath,
        accel_gravity: 0,
        accel_drag: 0,
        accel_srp: 0,
        accel_third_body_sun: 0,
        accel_third_body_moon: 0,
      };
    }

    async function startAdapter() {
      const { events, handler } = collectEvents("csv-0");
      const file = new File(["data"], "multi.csv");
      const adapter = new CSVFileAdapter("csv-0", file, handler);
      adapter.start();
      const worker = await latestWorker();
      worker.simulateMessage({ type: "metadata", metadata });
      return { events, worker };
    }

    function completeAndGetDt(worker: MockWorker, events: SourceEvent[]): number | undefined {
      worker.simulateMessage({ type: "complete", totalPoints: 0 });
      const info = events.find((e) => e.kind === "info");
      return info?.kind === "info" ? info.info.dt : undefined;
    }

    it("does not latch dt=0 on equal-timestamp interleaved rows", async () => {
      const { events, worker } = await startAdapter();
      // sat1@0, sat2@0 (same t, different entities), then sat1@5
      worker.simulateMessage({
        type: "chunk",
        points: [makePoint("sat1", 0), makePoint("sat2", 0), makePoint("sat1", 5)],
      });
      expect(completeAndGetDt(worker, events)).toBe(5);
    });

    it("persists last-seen timestamps across chunk boundaries", async () => {
      const { events, worker } = await startAdapter();
      // First chunk has one point per entity — no same-entity pair yet.
      worker.simulateMessage({
        type: "chunk",
        points: [makePoint("sat1", 0), makePoint("sat2", 0)],
      });
      // The second chunk's sat1@7 pairs with chunk 1's sat1@0, and info
      // is deferred to complete, so the estimate is exact.
      worker.simulateMessage({
        type: "chunk",
        points: [makePoint("sat1", 7), makePoint("sat2", 7)],
      });
      expect(completeAndGetDt(worker, events)).toBe(7);
    });

    it("estimates dt from consecutive same-entity points in one chunk", async () => {
      const { events, worker } = await startAdapter();
      worker.simulateMessage({
        type: "chunk",
        points: [
          makePoint("sat1", 0),
          makePoint("sat2", 0),
          makePoint("sat1", 2.5),
          makePoint("sat2", 2.5),
        ],
      });
      expect(completeAndGetDt(worker, events)).toBe(2.5);
    });
  });
});
