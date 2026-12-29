import type { AsyncDuckDBConnection } from "@duckdb/duckdb-wasm";
import { describe, expect, it } from "vitest";
import { FakeDuckDBConn } from "../testing/fakeDuckDB.js";
import type { TableSchema } from "../types.js";
import type { RowTuple } from "../worker/protocol.js";
import {
  buildCompactDeleteSQL,
  buildCompactKeepersSQL,
  buildCreateTableSQL,
  buildDerivedQuery,
  buildIncrementalQuery,
  buildInsertSQL,
  buildInsertSQLFromRows,
  insertPoints,
  insertRows,
  queryDerivedAround,
  replacePoints,
  replaceRows,
  withTransaction,
} from "./store.js";

// Test schema

interface TestPoint {
  t: number;
  value: number;
  extra: number;
}

const testSchema: TableSchema<TestPoint> = {
  tableName: "test_data",
  columns: [
    { name: "t", type: "DOUBLE" },
    { name: "value", type: "DOUBLE" },
    { name: "extra", type: "DOUBLE" },
  ],
  derived: [
    { name: "doubled", sql: "value * 2" },
    { name: "sum", sql: "value + extra" },
  ],
  toRow: (p) => [p.t, p.value, p.extra],
};

// Schema with no derived columns
const noDerivedSchema: TableSchema<TestPoint> = {
  tableName: "raw_data",
  columns: [
    { name: "t", type: "DOUBLE" },
    { name: "value", type: "DOUBLE" },
    { name: "extra", type: "DOUBLE" },
  ],
  derived: [],
  toRow: (p) => [p.t, p.value, p.extra],
};

// Schema with mixed column types
const mixedTypeSchema: TableSchema = {
  tableName: "mixed_data",
  columns: [
    { name: "t", type: "DOUBLE" },
    { name: "count", type: "INTEGER" },
    { name: "id", type: "BIGINT" },
    { name: "approx", type: "FLOAT" },
  ],
  derived: [],
  toRow: (p) => [p.t, p.count, p.id, p.approx],
};

// buildCreateTableSQL

describe("buildCreateTableSQL", () => {
  it("generates CREATE TABLE with all columns", () => {
    const sql = buildCreateTableSQL(testSchema);
    expect(sql).toContain("CREATE OR REPLACE TABLE test_data");
    expect(sql).toContain("t DOUBLE");
    expect(sql).toContain("value DOUBLE");
    expect(sql).toContain("extra DOUBLE");
  });

  it("uses correct column types", () => {
    const sql = buildCreateTableSQL(mixedTypeSchema);
    expect(sql).toContain("t DOUBLE");
    expect(sql).toContain("count INTEGER");
    expect(sql).toContain("id BIGINT");
    expect(sql).toContain("approx FLOAT");
  });
});

// buildInsertSQL

describe("buildInsertSQL", () => {
  it("generates correct VALUES for a batch of points", () => {
    const points: TestPoint[] = [
      { t: 0, value: 1.5, extra: 2.5 },
      { t: 1, value: 3.0, extra: 4.0 },
    ];
    const sql = buildInsertSQL(testSchema, points);
    expect(sql).toContain("INSERT INTO test_data VALUES");
    expect(sql).toContain("(0,1.5,2.5)");
    expect(sql).toContain("(1,3,4)");
  });

  it("returns empty string for empty batch", () => {
    const sql = buildInsertSQL(testSchema, []);
    expect(sql).toBe("");
  });
});

// buildInsertSQLFromRows

describe("buildInsertSQLFromRows", () => {
  it("generates correct VALUES from row tuples", () => {
    const rows = [
      [0, 1.5, 2.5],
      [1, 3.0, 4.0],
    ];
    const sql = buildInsertSQLFromRows("test_data", rows);
    expect(sql).toContain("INSERT INTO test_data VALUES");
    expect(sql).toContain("(0,1.5,2.5)");
    expect(sql).toContain("(1,3,4)");
  });

  it("returns empty string for empty rows", () => {
    expect(buildInsertSQLFromRows("test_data", [])).toBe("");
  });

  it("handles null values", () => {
    const sql = buildInsertSQLFromRows("t", [[1, null, 3]]);
    expect(sql).toBe("INSERT INTO t VALUES (1,NULL,3)");
  });

  it("handles NaN and Infinity as NULL", () => {
    const sql = buildInsertSQLFromRows("t", [[1, NaN, Infinity]]);
    expect(sql).toBe("INSERT INTO t VALUES (1,NULL,NULL)");
  });

  it("produces same SQL as buildInsertSQL for equivalent input", () => {
    const points = [
      { t: 0, value: 1.5, extra: 2.5 },
      { t: 1, value: 3.0, extra: 4.0 },
    ];
    const sqlA = buildInsertSQL(testSchema, points);
    const rows = points.map((p) => testSchema.toRow(p));
    const sqlB = buildInsertSQLFromRows(testSchema.tableName, rows);
    expect(sqlA).toBe(sqlB);
  });
});

// buildDerivedQuery

describe("buildDerivedQuery", () => {
  it("generates basic SELECT with derived column expressions", () => {
    const sql = buildDerivedQuery(testSchema);
    expect(sql).toContain("SELECT");
    expect(sql).toContain("t");
    expect(sql).toContain("value * 2 AS doubled");
    expect(sql).toContain("value + extra AS sum");
    expect(sql).toContain("FROM test_data");
    expect(sql).toContain("ORDER BY t");
    // No downsampling
    expect(sql).not.toContain("ROW_NUMBER");
  });

  it("includes WHERE clause when tMin is provided", () => {
    const sql = buildDerivedQuery(testSchema, 500);
    expect(sql).toContain("WHERE t >= 500");
    expect(sql).toContain("ORDER BY t");
  });

  it("uses time-bucket downsampling when maxPoints is provided", () => {
    const sql = buildDerivedQuery(testSchema, undefined, 2000);
    // Should use equal-duration time buckets for temporal coverage
    expect(sql).toContain("bounds AS");
    expect(sql).toContain("MIN(t) AS t_lo");
    expect(sql).toContain("MAX(t) AS t_hi");
    expect(sql).toContain("FLOOR");
    expect(sql).toContain("2000.0");
    expect(sql).toContain("ROW_NUMBER");
    expect(sql).toContain("PARTITION BY bucket");
    expect(sql).toContain("ORDER BY t");
  });

  it("picks first point per bucket (rn = 1)", () => {
    const sql = buildDerivedQuery(testSchema, undefined, 100);
    expect(sql).toContain("rn = 1");
    expect(sql).toContain("100.0");
    expect(sql).toContain("PARTITION BY bucket");
  });

  it("includes both tMin filter and maxPoints", () => {
    const sql = buildDerivedQuery(testSchema, 500, 2000);
    expect(sql).toContain("WHERE t >= 500");
    expect(sql).toContain("2000.0");
  });

  it("handles case with no derived columns (just SELECT t)", () => {
    const sql = buildDerivedQuery(noDerivedSchema);
    expect(sql).toContain("SELECT");
    expect(sql).toContain("t");
    expect(sql).toContain("FROM raw_data");
    expect(sql).toContain("ORDER BY t");
    // Should not have any AS clauses for derived columns
    expect(sql).not.toContain(" AS ");
  });

  it("passes all rows when maxPoints is 0", () => {
    const sql = buildDerivedQuery(testSchema, undefined, 0);
    expect(sql).not.toContain("bucket");
  });

  it("uses CTE with filtered, bounds, bucketed, and ranked for downsampled query", () => {
    const sql = buildDerivedQuery(testSchema, 100, 500);
    expect(sql).toContain("WITH filtered AS");
    expect(sql).toContain("bounds AS");
    expect(sql).toContain("bucketed AS");
    expect(sql).toContain("ranked AS");
    expect(sql).toContain("500.0");
  });

  it("bypasses downsampling when total <= maxPoints", () => {
    const sql = buildDerivedQuery(testSchema, undefined, 2000);
    expect(sql).toContain("total <= 2000");
  });

  it("handles t_hi == t_lo edge case with CASE WHEN and clamps with LEAST/GREATEST", () => {
    const sql = buildDerivedQuery(testSchema, undefined, 100);
    expect(sql).toContain("CASE WHEN b.t_hi = b.t_lo THEN 0");
    expect(sql).toContain("LEAST(");
    expect(sql).toContain("GREATEST(");
  });

  it("downsampled query includes MAX(t) boundary", () => {
    const sql = buildDerivedQuery(testSchema, undefined, 100);
    // The query must guarantee that the actual latest row (MAX(t)) is included
    // in the output, even when rn=1 picks the earliest per bucket.
    // Without this, the chart rightmost point lags behind the true latest.
    expect(sql).toMatch(/UNION[\s\S]*MAX\(t\)/);
  });

  it("downsampled query with tMin filter includes MAX(t) boundary", () => {
    const sql = buildDerivedQuery(testSchema, 500, 100);
    expect(sql).toContain("WHERE t >= 500");
    expect(sql).toMatch(/UNION[\s\S]*MAX\(t\)/);
  });

  it("no-downsampling path does not include UNION or MAX(t) boundary (regression)", () => {
    const sql = buildDerivedQuery(testSchema);
    expect(sql).not.toContain("UNION");
  });

  it("uses provided tMax in bounds CTE instead of computing MAX(t)", () => {
    const sql = buildDerivedQuery(testSchema, undefined, 100, 1000);
    // bounds CTE should use the provided tMax as t_hi, not MAX(t)
    expect(sql).toContain("1000 AS t_hi");
    // Should still compute MIN(t) and COUNT(*) from data
    expect(sql).toContain("MIN(t) AS t_lo");
    expect(sql).toContain("COUNT(*)");
  });

  it("two schemas with same tMax produce identical bucket boundaries", () => {
    const schemaA: TableSchema<TestPoint> = {
      ...testSchema,
      tableName: "orbit_SSO",
    };
    const schemaB: TableSchema<TestPoint> = {
      ...testSchema,
      tableName: "orbit_ISS",
    };
    const tMax = 2592000; // 30 days in seconds
    const sqlA = buildDerivedQuery(schemaA, undefined, 100, tMax);
    const sqlB = buildDerivedQuery(schemaB, undefined, 100, tMax);
    // Extract the bucket calculation part (everything after bucketed AS)
    // Both should use the same tMax value in the formula
    const bucketFormulaA = sqlA.replace(/orbit_SSO/g, "TABLE");
    const bucketFormulaB = sqlB.replace(/orbit_ISS/g, "TABLE");
    expect(bucketFormulaA).toBe(bucketFormulaB);
  });

  it("without tMax, bounds CTE computes MAX(t) from data", () => {
    const sql = buildDerivedQuery(testSchema, undefined, 100);
    // Default behavior: compute t_hi from data
    expect(sql).toContain("MAX(t) AS t_hi");
    expect(sql).not.toMatch(/\d+ AS t_hi/);
  });

  it("tMax is used with tMin together", () => {
    const sql = buildDerivedQuery(testSchema, 500, 100, 2000);
    expect(sql).toContain("WHERE t >= 500");
    expect(sql).toContain("2000 AS t_hi");
  });

  it("tMax has no effect without downsampling", () => {
    const sql = buildDerivedQuery(testSchema, undefined, undefined, 1000);
    // No downsampling → simple query, tMax is irrelevant
    expect(sql).not.toContain("bounds");
    expect(sql).not.toContain("bucket");
  });

  it("includes pass-through derived columns that reference base columns", () => {
    // When a base column (like 'value') should appear in chart output,
    // a pass-through derived entry { name: "value", sql: "value" } must exist.
    const schemaWithPassthrough: TableSchema<TestPoint> = {
      tableName: "passthrough_data",
      columns: [
        { name: "t", type: "DOUBLE" },
        { name: "value", type: "DOUBLE" },
        { name: "extra", type: "DOUBLE" },
      ],
      derived: [
        { name: "doubled", sql: "value * 2" },
        { name: "raw_value", sql: "value" }, // pass-through
      ],
      toRow: (p) => [p.t, p.value, p.extra],
    };
    const sql = buildDerivedQuery(schemaWithPassthrough);
    expect(sql).toContain("value AS raw_value");
    expect(sql).toContain("value * 2 AS doubled");
  });
});

// buildCompactKeepersSQL

describe("buildCompactKeepersSQL", () => {
  it("generates CREATE TEMP TABLE with NTILE bucketing", () => {
    const sql = buildCompactKeepersSQL("orbit_points", 5000, 1000);
    expect(sql).toContain("CREATE TEMP TABLE IF NOT EXISTS _compact_keepers");
    expect(sql).toContain("NTILE(1000)");
    expect(sql).toContain("WHERE t < 5000");
    expect(sql).toContain("GROUP BY bucket");
    expect(sql).toContain("MIN(t)");
  });

  it("uses the correct table name", () => {
    const sql = buildCompactKeepersSQL("custom_table", 100, 50);
    expect(sql).toContain("FROM custom_table");
  });

  it("uses the provided cutoff value", () => {
    const sql = buildCompactKeepersSQL("data", 42.5, 200);
    expect(sql).toContain("WHERE t < 42.5");
  });
});

// buildCompactDeleteSQL

describe("buildCompactDeleteSQL", () => {
  it("generates DELETE with NOT IN keepers subquery", () => {
    const sql = buildCompactDeleteSQL("orbit_points", 5000);
    expect(sql).toContain("DELETE FROM orbit_points");
    expect(sql).toContain("WHERE t < 5000");
    expect(sql).toContain("NOT IN");
    expect(sql).toContain("_compact_keepers");
  });

  it("uses the correct cutoff value", () => {
    const sql = buildCompactDeleteSQL("data", 99.9);
    expect(sql).toContain("WHERE t < 99.9");
  });
});

// buildIncrementalQuery

describe("buildIncrementalQuery", () => {
  it("generates simple SELECT with derived columns and WHERE t > tAfter", () => {
    const sql = buildIncrementalQuery(testSchema, 100.5);
    expect(sql).toBe(
      "SELECT t, value * 2 AS doubled, value + extra AS sum FROM test_data WHERE t > 100.5 ORDER BY t",
    );
  });

  it("handles schema with no derived columns (t only)", () => {
    const sql = buildIncrementalQuery(noDerivedSchema, 50);
    expect(sql).toBe("SELECT t FROM raw_data WHERE t > 50 ORDER BY t");
  });

  it("uses strict inequality (>) not >=", () => {
    const sql = buildIncrementalQuery(testSchema, 0);
    expect(sql).toContain("WHERE t > 0");
    expect(sql).not.toContain(">=");
  });

  it("does not include downsampling CTEs", () => {
    const sql = buildIncrementalQuery(testSchema, 100);
    expect(sql).not.toContain("WITH");
    expect(sql).not.toContain("ROW_NUMBER");
    expect(sql).not.toContain("NTILE");
    expect(sql).not.toContain("bucket");
  });
});

// Transactional writes (fake connection)

describe("withTransaction", () => {
  it("wraps the body in BEGIN/COMMIT", async () => {
    const conn = new FakeDuckDBConn();
    await withTransaction(conn as unknown as AsyncDuckDBConnection, async () => {
      await conn.query("INSERT INTO test_data VALUES (1,2,3)");
    });
    expect(conn.queries).toEqual([
      "BEGIN TRANSACTION",
      "INSERT INTO test_data VALUES (1,2,3)",
      "COMMIT",
    ]);
  });

  it("rolls back and re-throws when the body fails", async () => {
    const conn = new FakeDuckDBConn();
    await conn.query("CREATE OR REPLACE TABLE test_data (t DOUBLE)");
    await conn.query("INSERT INTO test_data VALUES (1)");
    conn.failOn((sql) => sql.includes("(2)"));

    await expect(
      withTransaction(conn as unknown as AsyncDuckDBConnection, async () => {
        await conn.query("INSERT INTO test_data VALUES (2)");
      }),
    ).rejects.toThrow();

    expect(conn.queries).toContain("ROLLBACK");
    expect(conn.tValuesOf("test_data")).toEqual([1]);
  });
});

describe("insertRows", () => {
  const rowsFrom = (n: number, from = 0): RowTuple[] =>
    Array.from({ length: n }, (_, i) => [from + i, 1, 2]);

  it("splits into batches of 1000 inside a single transaction", async () => {
    const conn = new FakeDuckDBConn();
    await conn.query("CREATE OR REPLACE TABLE test_data (t DOUBLE)");
    await insertRows(conn as unknown as AsyncDuckDBConnection, "test_data", rowsFrom(1500));

    expect(conn.queries.filter((q) => q.startsWith("INSERT"))).toHaveLength(2);
    expect(conn.queries.filter((q) => q === "BEGIN TRANSACTION")).toHaveLength(1);
    expect(conn.tValuesOf("test_data")).toHaveLength(1500);
  });

  it("commits nothing when a later batch fails, so a retry cannot duplicate rows", async () => {
    const conn = new FakeDuckDBConn();
    await conn.query("CREATE OR REPLACE TABLE test_data (t DOUBLE)");
    conn.failOnNthInsert(2);

    await expect(
      insertRows(conn as unknown as AsyncDuckDBConnection, "test_data", rowsFrom(1500)),
    ).rejects.toThrow();
    expect(conn.tValuesOf("test_data")).toEqual([]);

    // Retry of the same rows: exactly one copy lands.
    conn.failOn(null);
    await insertRows(conn as unknown as AsyncDuckDBConnection, "test_data", rowsFrom(1500));
    const ts = conn.tValuesOf("test_data");
    expect(ts).toHaveLength(1500);
    expect(new Set(ts).size).toBe(1500);
  });
});

describe("insertPoints / replacePoints", () => {
  const pts = (n: number) =>
    Array.from({ length: n }, (_, i) => ({ t: i, value: 1, extra: 2 }) as TestPoint);

  it("splits into batches of 1000 inside a single transaction", async () => {
    const conn = new FakeDuckDBConn();
    await conn.query("CREATE OR REPLACE TABLE test_data (t DOUBLE)");
    await insertPoints(conn as unknown as AsyncDuckDBConnection, testSchema, pts(1500));

    expect(conn.queries.filter((q) => q.startsWith("INSERT"))).toHaveLength(2);
    expect(conn.queries.filter((q) => q === "BEGIN TRANSACTION")).toHaveLength(1);
    expect(conn.tValuesOf("test_data")).toHaveLength(1500);
  });

  it("commits nothing when a later batch fails", async () => {
    const conn = new FakeDuckDBConn();
    await conn.query("CREATE OR REPLACE TABLE test_data (t DOUBLE)");
    conn.failOnNthInsert(2);

    await expect(
      insertPoints(conn as unknown as AsyncDuckDBConnection, testSchema, pts(1500)),
    ).rejects.toThrow();
    expect(conn.tValuesOf("test_data")).toEqual([]);
  });

  it("replacePoints keeps the previous content when an insert fails", async () => {
    const conn = new FakeDuckDBConn();
    await conn.query("CREATE OR REPLACE TABLE test_data (t DOUBLE)");
    await insertPoints(conn as unknown as AsyncDuckDBConnection, testSchema, pts(1));
    conn.failOnNthInsert(1);

    await expect(
      replacePoints(conn as unknown as AsyncDuckDBConnection, testSchema, pts(3)),
    ).rejects.toThrow();
    expect(conn.tValuesOf("test_data")).toEqual([0]);
  });
});

describe("replaceRows", () => {
  it("replaces the content atomically", async () => {
    const conn = new FakeDuckDBConn();
    await conn.query("CREATE OR REPLACE TABLE test_data (t DOUBLE)");
    await insertRows(conn as unknown as AsyncDuckDBConnection, "test_data", [[1, 0, 0]]);

    await replaceRows(conn as unknown as AsyncDuckDBConnection, "test_data", [
      [10, 0, 0],
      [11, 0, 0],
    ]);
    expect(conn.tValuesOf("test_data")).toEqual([10, 11]);
  });

  it("keeps the previous content when an insert fails", async () => {
    const conn = new FakeDuckDBConn();
    await conn.query("CREATE OR REPLACE TABLE test_data (t DOUBLE)");
    await insertRows(conn as unknown as AsyncDuckDBConnection, "test_data", [[1, 0, 0]]);
    conn.failOnNthInsert(1);

    await expect(
      replaceRows(conn as unknown as AsyncDuckDBConnection, "test_data", [[10, 0, 0]]),
    ).rejects.toThrow();

    // Neither emptied by the DELETE nor half-filled.
    expect(conn.tValuesOf("test_data")).toEqual([1]);
  });
});

describe("queryDerivedAround", () => {
  const timesAround = async (rows: number[], tMin: number, tMax: number) => {
    const conn = new FakeDuckDBConn() as unknown as AsyncDuckDBConnection;
    await insertPoints(
      conn,
      testSchema,
      rows.map((t) => ({ t, value: 0, extra: 0 })),
    );
    const { t, doubled } = await queryDerivedAround(conn, testSchema, tMin, 100, tMax);
    expect(doubled).toHaveLength(t.length);
    return Array.from(t);
  };

  it("adds the next sample on each side of the window", async () => {
    expect(await timesAround([0, 10, 20, 30, 40], 15, 25)).toEqual([10, 20, 30]);
    // Samples on the ends of the window are in it already.
    expect(await timesAround([0, 10, 20, 30, 40], 10, 30)).toEqual([0, 10, 20, 30, 40]);
  });

  it("gives the two samples around a window that holds none", async () => {
    expect(await timesAround([0, 100], 40, 60)).toEqual([0, 100]);
  });

  it("keeps the order of time where samples share one", async () => {
    expect(await timesAround([10, 10, 20, 30, 30], 15, 25)).toEqual([10, 10, 20, 30, 30]);
  });

  it("adds none where the data ends", async () => {
    expect(await timesAround([10, 20], 0, 15)).toEqual([10, 20]);
    expect(await timesAround([10, 20], 15, 30)).toEqual([10, 20]);
    expect(await timesAround([10, 20], 0, 30)).toEqual([10, 20]);
    expect(await timesAround([], 0, 30)).toEqual([]);
  });
});
