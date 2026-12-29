import type { AsyncDuckDBConnection } from "@duckdb/duckdb-wasm";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { COMPACT_DEFAULTS } from "../db/store.js";
import { FakeDuckDBConn, TEST_DUCKDB } from "../testing/fakeDuckDB.js";
import { MultiChartDataCore, makeSatelliteTableName } from "./multiChartDataCore.js";
import type { MultiWorkerToMainMessage, RowTuple, WorkerTableSchema } from "./protocol.js";

const SAT_ID = "sat-a";
const TABLE = makeSatelliteTableName(SAT_ID);

const EARTH_SCHEMA: WorkerTableSchema = {
  tableName: "orbit",
  columns: [
    { name: "t", type: "DOUBLE" },
    { name: "r", type: "DOUBLE" },
  ],
  derived: [{ name: "altitude", sql: "r - 6378.137" }],
};

const MOON_SCHEMA: WorkerTableSchema = {
  ...EARTH_SCHEMA,
  derived: [{ name: "altitude", sql: "r - 1737.4" }],
};

function rows(...ts: number[]): RowTuple[] {
  return ts.map((t) => [t, 7000 + t]);
}

/** Let already-queued promise callbacks run (no timers involved). */
async function flush(times = 50) {
  for (let i = 0; i < times; i++) await Promise.resolve();
}

function setup() {
  const conn = new FakeDuckDBConn();
  const posted: MultiWorkerToMainMessage[] = [];
  const core = new MultiChartDataCore({
    post: (msg) => {
      posted.push(msg);
    },
    initDb: async () => ({
      connect: async () => conn as unknown as AsyncDuckDBConnection,
    }),
  });
  return { conn, posted, core };
}

async function init(core: MultiChartDataCore, baseSchema = EARTH_SCHEMA) {
  core.handle({
    type: "multi-init",
    baseSchema,
    satelliteConfigs: [{ id: SAT_ID, label: "A", color: "#fff" }],
    metricNames: ["altitude"],
    tickInterval: 1_000_000,
    queryEveryN: 1,
    duckDB: TEST_DUCKDB,
  });
  core.handle({ type: "multi-configure", timeRange: null, maxPoints: 2000 });
  await core.whenIdle();
}

const SAT_B = "sat-b";
const TABLE_B = makeSatelliteTableName(SAT_B);

/** Initialize with two satellites, so per-satellite interleaving is visible. */
async function initTwo(core: MultiChartDataCore) {
  core.handle({
    type: "multi-init",
    baseSchema: EARTH_SCHEMA,
    satelliteConfigs: [
      { id: SAT_ID, label: "A", color: "#fff" },
      { id: SAT_B, label: "B", color: "#000" },
    ],
    metricNames: ["altitude"],
    tickInterval: 1_000_000,
    queryEveryN: 1,
    duckDB: TEST_DUCKDB,
  });
  core.handle({ type: "multi-configure", timeRange: null, maxPoints: 2000 });
  await core.whenIdle();
}

/** Series counts of every broadcast, in order. */
function broadcastMetricCounts(posted: MultiWorkerToMainMessage[]): number[] {
  return posted
    .filter(
      (m): m is Extract<MultiWorkerToMainMessage, { type: "multi-chart-data" }> =>
        m.type === "multi-chart-data",
    )
    .map((m) => m.metrics.length);
}

describe("MultiChartDataCore", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    return () => {
      vi.useRealTimers();
    };
  });

  it("queries with the derived expressions of the latest base schema", async () => {
    const { core, conn } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();
    expect(conn.queries.some((q) => q.includes("r - 6378.137"))).toBe(true);

    core.handle({ type: "multi-update-schema", baseSchema: MOON_SCHEMA });
    await core.whenIdle();
    const before = conn.queries.length;
    await core.tickOnce();

    const afterUpdate = conn.queries.slice(before);
    expect(afterUpdate.some((q) => q.includes("r - 1737.4"))).toBe(true);
    expect(afterUpdate.some((q) => q.includes("r - 6378.137"))).toBe(false);
    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);
  });

  it("repairs a table whose creation was in flight when the columns changed", async () => {
    const conn = new FakeDuckDBConn();
    const posted: MultiWorkerToMainMessage[] = [];
    const core = new MultiChartDataCore({
      post: (msg) => {
        posted.push(msg);
      },
      initDb: async () => ({
        connect: async () => conn as unknown as AsyncDuckDBConnection,
      }),
    });

    // The table creation of `multi-init` is still running when the columns change.
    conn.stallOn((sql) => sql.startsWith("CREATE OR REPLACE TABLE"));
    core.handle({
      type: "multi-init",
      baseSchema: EARTH_SCHEMA,
      satelliteConfigs: [{ id: SAT_ID, label: "A", color: "#fff" }],
      metricNames: ["altitude"],
      tickInterval: 1_000_000,
      queryEveryN: 1,
      duckDB: TEST_DUCKDB,
    });
    await flush();
    expect(conn.stalledCount).toBe(1);

    core.handle({
      type: "multi-update-schema",
      baseSchema: {
        tableName: "orbit",
        columns: [
          { name: "t", type: "DOUBLE" },
          { name: "r", type: "DOUBLE" },
          { name: "extra", type: "DOUBLE" },
        ],
        derived: [{ name: "altitude", sql: "r - 1737.4" }],
      },
    });
    conn.stallOn(null);
    conn.releaseStalled();
    await core.whenIdle();

    // The table created with the old columns has to be recreated, not skipped
    // because it was not registered yet when the change arrived.
    expect(
      conn.queries.filter((q) => q.startsWith(`CREATE OR REPLACE TABLE ${TABLE}`)),
    ).toHaveLength(2);
  });

  it("keeps the data when only the base schema's table name changes", async () => {
    const { core, conn } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();
    const from = conn.queries.length;

    // Each satellite gets its own table name, so the base schema's own name is
    // never used for storage: changing it must not recreate anything.
    core.handle({
      type: "multi-update-schema",
      baseSchema: { ...EARTH_SCHEMA, tableName: "renamed" },
    });
    await core.whenIdle();

    expect(conn.queries.slice(from).some((q) => q.startsWith("CREATE OR REPLACE TABLE"))).toBe(
      false,
    );
    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);
  });

  it("keeps rows that arrive while a rebuild is in flight", async () => {
    const { core, conn } = setup();
    await init(core);

    conn.stallOn((sql) => sql.startsWith("INSERT"));
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    const idle = core.whenIdle();
    await flush();
    expect(conn.stalledCount).toBe(1);

    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(2), latestT: 2 });

    conn.stallOn(null);
    conn.releaseStalled();
    await idle;
    await core.tickOnce();

    expect(conn.tValuesOf(TABLE)).toEqual([0, 1, 2]);
  });

  it("drops rows queued before a rebuild and keeps those queued after", async () => {
    const { core, conn } = setup();
    await init(core);

    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(10, 11), latestT: 11 });
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(12), latestT: 12 });
    await core.whenIdle();
    await core.tickOnce();

    expect(conn.tValuesOf(TABLE)).toEqual([10, 11, 12]);
  });

  it("keeps rows that arrive after a rebuild queued behind a running tick", async () => {
    const { core, conn } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();

    conn.stallOn((sql) => sql.startsWith("INSERT"));
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(10, 11), latestT: 11 });
    await flush();
    expect(conn.stalledCount).toBe(1);
    const tick = core.tickOnce();

    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(20, 21), latestT: 21 });
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(22), latestT: 22 });

    conn.stallOn(null);
    conn.releaseStalled();
    await tick;
    await core.whenIdle();
    await core.tickOnce();

    expect(conn.tValuesOf(TABLE)).toEqual([20, 21, 22]);
  });

  it("keeps the window at rows that arrive while a rebuild runs", async () => {
    const { core, conn } = setup();
    await init(core);
    core.handle({ type: "multi-configure", timeRange: 50, maxPoints: 2000 });

    conn.stallOn((sql) => sql.startsWith("INSERT"));
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await flush();
    expect(conn.stalledCount).toBe(1);

    // Streaming has already moved past the rebuild's own latest t.
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(100), latestT: 100 });

    conn.stallOn(null);
    conn.releaseStalled();
    await core.whenIdle();
    const from = conn.queries.length;
    await core.tickOnce();

    const queried = conn.queries.slice(from).filter((q) => q.includes("t >= "));
    expect(queried.length).toBeGreaterThan(0);
    expect(queried.every((q) => q.includes("t >= 50"))).toBe(true);
  });

  it("does not broadcast the old dataset while a replacement is queued", async () => {
    const { core, conn, posted } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toEqual([1]);

    // A replacement arrives while this tick's flush is in flight.
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(2), latestT: 2 });
    conn.stallOn((sql) => sql.startsWith("INSERT"));
    const tick = core.tickOnce();
    await flush();
    expect(conn.stalledCount).toBe(1);

    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(30, 31), latestT: 31 });
    conn.stallOn(null);
    conn.releaseStalled();
    await tick;

    // The tables still hold the dataset the replacement will delete.
    expect(broadcastMetricCounts(posted)).toEqual([1]);

    await core.whenIdle();
    await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toEqual([1, 1]);
    expect(conn.tValuesOf(TABLE)).toEqual([30, 31]);
  });

  it("keeps rows for one satellite that arrive while another's insert is in flight", async () => {
    const { core, conn } = setup();
    await initTwo(core);

    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    core.handle({ type: "multi-ingest", satelliteId: SAT_B, rows: rows(0, 1), latestT: 1 });

    conn.stallOn((sql) => sql.startsWith(`INSERT INTO ${TABLE}`));
    const tick = core.tickOnce();
    await flush();
    expect(conn.stalledCount).toBe(1);

    // B keeps streaming while A's insert holds the tick.
    core.handle({ type: "multi-ingest", satelliteId: SAT_B, rows: rows(2), latestT: 2 });

    conn.stallOn(null);
    conn.releaseStalled();
    await tick;

    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);
    expect(conn.tValuesOf(TABLE_B)).toEqual([0, 1, 2]);
  });

  it("anchors the window on the satellites that have data", async () => {
    const { core, conn } = setup();
    await initTwo(core);
    core.handle({ type: "multi-configure", timeRange: 50, maxPoints: 2000 });
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 10), latestT: 10 });
    await core.tickOnce();

    // B announces a dataset at t=1000 whose replacement never commits, so it
    // ends up abandoned and holds no data at all.
    conn.failOn((sql) => sql.includes("(1000,8000)"));
    core.handle({
      type: "multi-rebuild",
      satelliteId: SAT_B,
      rows: rows(1000, 1001),
      latestT: 1001,
    });
    await core.whenIdle();
    const from = conn.queries.length;
    for (let i = 0; i < 4; i++) await core.tickOnce();
    conn.failOn(null);
    await core.tickOnce();
    const windowed = conn.queries.slice(from).filter((q) => q.includes("t >= "));
    expect(windowed.length).toBeGreaterThan(0);
    // The 50 s window follows A (latest t=10), not the dataset B never got.
    expect(windowed.every((q) => q.includes("t >= -40"))).toBe(true);
  });

  it("does not broadcast a payload for a window that changed mid-query", async () => {
    const { core, conn, posted } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toEqual([1]);

    // The window changes while the per-satellite SELECT is in flight.
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(2), latestT: 2 });
    conn.stallOn((sql) => sql.includes("r - 6378.137"));
    const tick = core.tickOnce();
    await flush();
    expect(conn.stalledCount).toBe(1);

    core.handle({ type: "multi-configure", timeRange: 50, maxPoints: 2000 });
    conn.stallOn(null);
    conn.releaseStalled();
    await tick;

    // The stale payload is dropped; the next tick queries the new window.
    expect(broadcastMetricCounts(posted)).toEqual([1]);
    await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toEqual([1, 1]);
  });

  it("leaves the table untouched when the rebuild fails, and retries it", async () => {
    const { core, conn } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);

    conn.failOnNthInsert(1);
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(10, 11), latestT: 11 });
    await core.whenIdle();

    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);
    expect(conn.queries.some((q) => q.startsWith("ROLLBACK"))).toBe(true);

    conn.failOn(null);
    await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([10, 11]);
  });

  it("does not append to a table whose abandoned dataset could not be emptied", async () => {
    const { core, conn } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);

    let deletes = 0;
    conn.failOn((sql) => {
      if (sql.includes("(10,7010)")) return true;
      if (sql.startsWith("DELETE")) {
        deletes++;
        return deletes >= 5; // 4 rebuild attempts, then the abandoning ones
      }
      return false;
    });
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(10, 11), latestT: 11 });
    await core.whenIdle();
    for (let i = 0; i < 3; i++) await core.tickOnce();

    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);

    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(50), latestT: 50 });
    await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);

    conn.failOn(null);
    await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([50]);
  });

  it("neither queries nor re-empties a table around a failed abandoning delete", async () => {
    const { core, conn, posted } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();
    const sent = broadcastMetricCounts(posted).length;

    // Give up on a replacement, and fail the delete that empties the table.
    let deletes = 0;
    conn.failOn((sql) => {
      if (sql.includes("(10,7010)")) return true;
      if (sql.startsWith("DELETE")) {
        deletes++;
        return deletes >= 5;
      }
      return false;
    });
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(10, 11), latestT: 11 });
    await core.whenIdle();
    for (let i = 0; i < 3; i++) await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);

    // The table holds a dataset that is on its way out: it must not be
    // queried and broadcast in the meantime.
    await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toHaveLength(sent);

    // A new replacement then succeeds: it already removed everything the
    // failed emptying was after, so it must not be deleted afterwards.
    conn.failOn(null);
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(70, 71), latestT: 71 });
    await core.whenIdle();
    expect(conn.tValuesOf(TABLE)).toEqual([70, 71]);
    for (let i = 0; i < 3; i++) await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([70, 71]);
  });

  it("still recreates the table when the column change lands during another repair", async () => {
    const { core, conn } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();

    // Drive the engine into abandoning the dataset, and stall the delete that
    // empties the table (the 5th: one per rebuild attempt, then this one).
    let deletes = 0;
    conn.failOn((sql) => sql.includes("(10,7010)"));
    conn.stallOn((sql) => sql.startsWith("DELETE") && ++deletes === 5);
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(10, 11), latestT: 11 });
    await core.whenIdle();
    for (let i = 0; i < 2; i++) await core.tickOnce();
    const third = core.tickOnce();
    await flush();
    expect(conn.stalledCount).toBe(1);

    // A column change arrives while that delete is in flight.
    const from = conn.queries.length;
    core.handle({
      type: "multi-update-schema",
      baseSchema: {
        tableName: "orbit",
        columns: [
          { name: "t", type: "DOUBLE" },
          { name: "r", type: "DOUBLE" },
          { name: "extra", type: "DOUBLE" },
        ],
        derived: [{ name: "altitude", sql: "r - 1737.4" }],
      },
    });
    conn.failOn(null);
    conn.stallOn(null);
    conn.releaseStalled();
    await third;
    await core.whenIdle();

    expect(
      conn.queries.slice(from).some((q) => q.startsWith(`CREATE OR REPLACE TABLE ${TABLE}`)),
    ).toBe(true);

    // And rows built with the new columns land in the recreated table.
    core.handle({
      type: "multi-ingest",
      satelliteId: SAT_ID,
      rows: [[200, 7200, 0]],
      latestT: 200,
    });
    await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([200]);
  });

  it("broadcasts an empty payload once every satellite is empty", async () => {
    const { core, conn, posted } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toEqual([1]);

    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: [], latestT: -Infinity });
    await core.whenIdle();

    expect(conn.tValuesOf(TABLE)).toEqual([]);
    expect(broadcastMetricCounts(posted)).toEqual([1, 0]);

    // Only once: a second empty rebuild does not re-broadcast the same
    // "nothing to show" state.
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: [], latestT: -Infinity });
    await core.whenIdle();
    await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toEqual([1, 0]);
  });

  it("does not resurrect rows of the replaced dataset from a failed flush", async () => {
    const { core, conn } = setup();
    await init(core);

    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    conn.stallOn((sql) => sql.startsWith("INSERT"));
    conn.failOn((sql) => sql.includes("(0,7000)"));
    const tick = core.tickOnce();
    await flush();
    expect(conn.stalledCount).toBe(1);

    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(10, 11), latestT: 11 });

    conn.stallOn(null);
    conn.releaseStalled();
    await tick; // the flush fails here, after the replacement was accepted
    conn.failOn(null);
    await core.whenIdle();
    await core.tickOnce();

    expect(conn.tValuesOf(TABLE)).toEqual([10, 11]);
  });

  it("drops a rebuild that keeps failing, and empties the table", async () => {
    const { core, conn, posted } = setup();
    await init(core);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();

    conn.failOn((sql) => sql.includes("(10,7010)"));
    core.handle({ type: "multi-rebuild", satelliteId: SAT_ID, rows: rows(10, 11), latestT: 11 });
    await core.whenIdle();
    for (let i = 0; i < 5; i++) await core.tickOnce();

    // 1 initial attempt + 3 retries, then no more.
    expect(conn.queries.filter((q) => q.includes("(10,7010)")).length).toBe(4);
    // Keeping the old dataset would splice it with the rows that keep
    // arriving, so it is dropped and reported.
    expect(conn.tValuesOf(TABLE)).toEqual([]);
    expect(posted.some((m) => m.type === "error")).toBe(true);
  });

  it("re-inserts a failed flush without duplicating rows", async () => {
    const { core, conn } = setup();
    await init(core);
    conn.failOnNthInsert(1);
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([]);

    conn.failOn(null);
    await core.tickOnce();
    expect(conn.tValuesOf(TABLE)).toEqual([0, 1]);
  });

  it("stops retrying an insert that keeps failing", async () => {
    const { core, conn } = setup();
    await init(core);
    conn.failOn((sql) => sql.startsWith("INSERT"));
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });

    for (let i = 0; i < 8; i++) await core.tickOnce();
    // 1 initial attempt + 3 retries, then the batch is dropped instead of
    // being retried forever (the single-satellite engine's bound).
    expect(conn.queries.filter((q) => q.startsWith("INSERT")).length).toBe(4);
  });
});

describe("MultiChartDataCore with unchanged data", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    return () => {
      vi.useRealTimers();
    };
  });

  async function setupQueried() {
    const s = setup();
    await initTwo(s.core);
    for (const satelliteId of [SAT_ID, SAT_B]) {
      s.core.handle({ type: "multi-ingest", satelliteId, rows: rows(0, 1), latestT: 1 });
    }
    await s.core.tickOnce();
    expect(broadcastMetricCounts(s.posted)).toEqual([1]);
    return s;
  }

  it("neither queries nor broadcasts until something changes", async () => {
    const { core, conn, posted } = await setupQueried();
    const before = conn.queries.length;
    for (let i = 0; i < 5; i++) await core.tickOnce();
    expect(conn.queries.length).toBe(before);
    expect(broadcastMetricCounts(posted)).toHaveLength(1);
  });

  it.each<[string, Parameters<MultiChartDataCore["handle"]>[0]]>([
    ["rows", { type: "multi-ingest", satelliteId: SAT_B, rows: rows(2), latestT: 2 }],
    ["a rebuild", { type: "multi-rebuild", satelliteId: SAT_B, rows: rows(5, 6), latestT: 6 }],
    ["the window", { type: "multi-configure", timeRange: 50, maxPoints: 2000 }],
    ["the schema", { type: "multi-update-schema", baseSchema: MOON_SCHEMA }],
    [
      "the series",
      {
        type: "multi-update-configs",
        satelliteConfigs: [{ id: SAT_ID, label: "A", color: "#fff" }],
        metricNames: ["altitude"],
      },
    ],
  ])("broadcasts once more when %s changed", async (_what, msg) => {
    const { core, posted } = await setupQueried();
    core.handle(msg);
    await core.whenIdle();
    for (let i = 0; i < 5; i++) await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toEqual([1, 1]);
  });

  it("queries again after a query that failed", async () => {
    const { core, conn, posted } = await setupQueried();
    core.handle({ type: "multi-ingest", satelliteId: SAT_B, rows: rows(2), latestT: 2 });
    conn.failOn((sql) => sql.startsWith("WITH filtered"));
    await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toHaveLength(1);
    conn.failOn(null);
    for (let i = 0; i < 5; i++) await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toHaveLength(2);
  });

  it("queries again after dropping rows that moved the window", async () => {
    const { core, conn } = await setupQueried();
    core.handle({ type: "multi-configure", timeRange: 50, maxPoints: 2000 });
    await core.tickOnce();
    conn.failOn((sql) => sql.startsWith("INSERT"));
    core.handle({ type: "multi-ingest", satelliteId: SAT_B, rows: rows(1000), latestT: 1000 });
    const before = conn.queries.length;
    for (let i = 0; i < 5; i++) await core.tickOnce();
    expect(conn.queries.slice(before).some((q) => q.includes("t >= 950"))).toBe(true);
  });

  it("compacts a table that stopped growing, and broadcasts what is left", async () => {
    const { core, conn, posted } = setup();
    core.handle({
      type: "multi-init",
      baseSchema: EARTH_SCHEMA,
      satelliteConfigs: [{ id: SAT_ID, label: "A", color: "#fff" }],
      metricNames: ["altitude"],
      tickInterval: 1_000_000,
      queryEveryN: 1,
      compactEveryN: 3,
      duckDB: TEST_DUCKDB,
    });
    const n = COMPACT_DEFAULTS.maxRows + 1;
    core.handle({
      type: "multi-ingest",
      satelliteId: SAT_ID,
      rows: rows(...Array.from({ length: n }, (_, i) => i)),
      latestT: n - 1,
    });
    await core.whenIdle();
    const compactions = () => conn.queries.filter((q) => q.startsWith("DELETE FROM")).length;

    await core.tickOnce();
    await core.tickOnce();
    expect(compactions()).toBe(0);
    await core.tickOnce();
    expect(compactions()).toBe(1);
    expect(broadcastMetricCounts(posted)).toHaveLength(1);
    await core.tickOnce();
    expect(broadcastMetricCounts(posted)).toHaveLength(2);
  });
});

describe("MultiChartDataCore compaction", () => {
  /** The compaction check opens with a COUNT(*) per satellite table. */
  function compactionChecks(conn: FakeDuckDBConn): number {
    return conn.queries.filter((q) => q.startsWith("SELECT COUNT(*)")).length;
  }

  async function initCompactingEveryQuery(core: MultiChartDataCore): Promise<void> {
    core.handle({
      type: "multi-init",
      baseSchema: EARTH_SCHEMA,
      satelliteConfigs: [{ id: SAT_ID, label: "A", color: "#fff" }],
      metricNames: ["altitude"],
      tickInterval: 1_000_000,
      queryEveryN: 1,
      compactEveryN: 1,
    });
    core.handle({ type: "multi-configure", timeRange: null, maxPoints: 2000 });
    await core.whenIdle();
  }

  async function ingestAndTick(core: MultiChartDataCore): Promise<void> {
    core.handle({ type: "multi-ingest", satelliteId: SAT_ID, rows: rows(0, 1), latestT: 1 });
    for (let i = 0; i < 5; i++) await core.tickOnce();
  }

  it("checks a stream's tables for compaction", async () => {
    const { core, conn } = setup();
    await initCompactingEveryQuery(core);
    await ingestAndTick(core);
    expect(compactionChecks(conn)).toBeGreaterThan(0);
  });

  it("never compacts once compaction is turned off", async () => {
    const { core, conn } = setup();
    await initCompactingEveryQuery(core);
    core.handle({ type: "multi-set-compaction", enabled: false });
    await ingestAndTick(core);
    expect(compactionChecks(conn)).toBe(0);
  });
});
