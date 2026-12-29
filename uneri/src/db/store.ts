import type { AsyncDuckDBConnection } from "@duckdb/duckdb-wasm";
import type { ChartDataMap, TableSchema, TimePoint } from "../types.js";
import type { RowTuple } from "../worker/protocol.js";

// SQL builders (pure functions, testable without DuckDB)

/**
 * Generate a CREATE OR REPLACE TABLE statement from a schema definition.
 */
export function buildCreateTableSQL(schema: TableSchema): string {
  const cols = schema.columns.map((c) => `${c.name} ${c.type}`).join(", ");
  return `CREATE OR REPLACE TABLE ${schema.tableName} (${cols})`;
}

const sqlVal = (v: number | null | undefined): string =>
  v == null || !Number.isFinite(v) ? "NULL" : String(v);

/**
 * Generate an INSERT INTO ... VALUES statement from pre-converted row tuples.
 * This is the core SQL builder used by both `buildInsertSQL` (with toRow)
 * and the chart data Worker (which receives already-converted tuples).
 * Returns an empty string when the batch is empty.
 */
export function buildInsertSQLFromRows(tableName: string, rows: RowTuple[]): string {
  if (rows.length === 0) return "";
  const values = rows.map((r) => `(${r.map(sqlVal).join(",")})`).join(",");
  return `INSERT INTO ${tableName} VALUES ${values}`;
}

/**
 * Generate an INSERT INTO ... VALUES statement for a batch of points.
 * Delegates to `buildInsertSQLFromRows` after converting via `schema.toRow()`.
 * Returns an empty string when the batch is empty.
 */
export function buildInsertSQL<T extends TimePoint>(schema: TableSchema<T>, points: T[]): string {
  if (points.length === 0) return "";
  const rows = points.map((p) => schema.toRow(p));
  return buildInsertSQLFromRows(schema.tableName, rows);
}

/**
 * Build a SELECT query for derived quantities with optional query-time
 * downsampling via time-bucket partitioning.
 *
 * When maxPoints is specified and > 0, divides the time range into
 * maxPoints equal-duration buckets and picks the first point in each
 * bucket. This ensures even *temporal* coverage regardless of data
 * density — critical when sparse overview data and dense streaming
 * data coexist in the same table.
 */
export function buildDerivedQuery(
  schema: TableSchema,
  tMin?: number,
  maxPoints?: number,
  tMax?: number,
): string {
  const conditions: string[] = [];
  if (tMin != null) conditions.push(`t >= ${tMin}`);
  if (tMax != null) conditions.push(`t <= ${tMax}`);
  const whereClause = conditions.length > 0 ? `WHERE ${conditions.join(" AND ")}` : "";
  const maxPts = maxPoints ?? 0;

  // Build the SELECT column list: always include t, plus derived expressions
  const derivedCols = schema.derived.map((d) => `${d.sql} AS ${d.name}`).join(", ");
  const selectColumns = derivedCols ? `t, ${derivedCols}` : "t";

  // Base column names for the filtered CTE (all raw columns needed by derived expressions)
  const baseCols = schema.columns.map((c) => c.name).join(", ");

  // No downsampling: simple query
  if (maxPts <= 0) {
    return `SELECT ${selectColumns} FROM ${schema.tableName} ${whereClause} ORDER BY t`;
  }

  // Time-bucket downsampling: divide the time range [tMin, tMax] into
  // maxPoints equal-duration buckets and pick the first row from each.
  // This ensures even *temporal* coverage regardless of data density —
  // sparse overview regions retain proportional representation even when
  // dense streaming data dominates by row count.
  //
  // When tMax is provided, all tables use the same t_hi for bucket
  // boundaries, ensuring aligned timestamps across multi-table queries.
  const tHiExpr = tMax != null ? `${tMax} AS t_hi` : `MAX(t) AS t_hi`;

  return (
    `WITH filtered AS (SELECT ${baseCols} FROM ${schema.tableName} ${whereClause}), ` +
    `bounds AS (SELECT MIN(t) AS t_lo, ${tHiExpr}, COUNT(*) AS total FROM filtered), ` +
    `bucketed AS (SELECT f.*, ` +
    `CASE WHEN b.t_hi = b.t_lo THEN 0 ` +
    `ELSE LEAST(GREATEST(CAST(FLOOR((CAST(f.t AS DOUBLE) - CAST(b.t_lo AS DOUBLE)) ` +
    `* ${maxPts}.0 / (CAST(b.t_hi AS DOUBLE) - CAST(b.t_lo AS DOUBLE))) AS INTEGER), 0), ${maxPts} - 1) ` +
    `END AS bucket, b.total FROM filtered f, bounds b), ` +
    `ranked AS (SELECT *, ROW_NUMBER() OVER (PARTITION BY bucket ORDER BY t) AS rn FROM bucketed) ` +
    `SELECT ${selectColumns} FROM (` +
    `SELECT * FROM ranked WHERE total <= ${maxPts} OR rn = 1 ` +
    `UNION ` +
    `SELECT * FROM ranked WHERE t = (SELECT MAX(t) FROM filtered)` +
    `) sub ORDER BY t`
  );
}

// Compaction SQL builders

/**
 * Build SQL to create a temp table of "keeper" t values from old data.
 * Uses NTILE to divide old rows into equal-count buckets, keeping the
 * earliest t (MIN) from each bucket as the representative point.
 */
export function buildCompactKeepersSQL(
  tableName: string,
  cutoffT: number,
  targetOldRows: number,
): string {
  return (
    `CREATE TEMP TABLE IF NOT EXISTS _compact_keepers AS ` +
    `WITH old_data AS (` +
    `SELECT t, NTILE(${targetOldRows}) OVER (ORDER BY t) AS bucket ` +
    `FROM ${tableName} WHERE t < ${cutoffT}) ` +
    `SELECT MIN(t) AS t FROM old_data GROUP BY bucket`
  );
}

/**
 * Build SQL to delete non-keeper old rows (those older than cutoff
 * and not in the keepers temp table).
 */
export function buildCompactDeleteSQL(tableName: string, cutoffT: number): string {
  return (
    `DELETE FROM ${tableName} ` +
    `WHERE t < ${cutoffT} AND t NOT IN (SELECT t FROM _compact_keepers)`
  );
}

// Async DuckDB operations

const BATCH_SIZE = 1000;

/**
 * Create (or replace) the table described by the schema.
 */
export async function createTable(conn: AsyncDuckDBConnection, schema: TableSchema): Promise<void> {
  await conn.query(buildCreateTableSQL(schema));
}

/**
 * Run `body` inside a DuckDB transaction, committing on success and rolling
 * back on failure. The rejection is re-thrown after the rollback so callers
 * can retry the whole unit of work: because nothing was committed, a retry
 * cannot duplicate the rows a partially-applied batch loop would have left
 * behind.
 *
 * DuckDB has no nested transactions, so callers must not overlap two
 * `withTransaction` calls on the same connection.
 */
export async function withTransaction<T>(
  conn: AsyncDuckDBConnection,
  body: () => Promise<T>,
): Promise<T> {
  await conn.query("BEGIN TRANSACTION");
  try {
    const result = await body();
    await conn.query("COMMIT");
    return result;
  } catch (e) {
    try {
      await conn.query("ROLLBACK");
    } catch (rollbackError) {
      console.warn("store: ROLLBACK failed:", rollbackError);
    }
    throw e;
  }
}

/**
 * Insert pre-converted row tuples in batches of 1000, atomically:
 * either every row lands or none does.
 *
 * Opens its own transaction, so it must not run inside another
 * `withTransaction` on the same connection, and two calls on one connection
 * must not overlap — DuckDB has no nested transactions.
 */
export async function insertRows(
  conn: AsyncDuckDBConnection,
  tableName: string,
  rows: RowTuple[],
): Promise<void> {
  if (rows.length === 0) return;
  await withTransaction(conn, async () => {
    for (let i = 0; i < rows.length; i += BATCH_SIZE) {
      const sql = buildInsertSQLFromRows(tableName, rows.slice(i, i + BATCH_SIZE));
      if (sql) await conn.query(sql);
    }
  });
}

/**
 * Replace the whole table content with `rows`, atomically: the delete and all
 * insert batches share one transaction, so a failure part-way through leaves
 * the previous content intact instead of an emptied or half-filled table.
 *
 * Same transaction rule as `insertRows`: no nesting, no overlapping calls on
 * one connection.
 */
export async function replaceRows(
  conn: AsyncDuckDBConnection,
  tableName: string,
  rows: RowTuple[],
): Promise<void> {
  await withTransaction(conn, async () => {
    await conn.query(`DELETE FROM ${tableName}`);
    for (let i = 0; i < rows.length; i += BATCH_SIZE) {
      const sql = buildInsertSQLFromRows(tableName, rows.slice(i, i + BATCH_SIZE));
      if (sql) await conn.query(sql);
    }
  });
}

/**
 * Insert the batches of `points` one statement at a time. Each batch is
 * converted as it is sent, so a large history never holds a second full-size
 * array of row tuples alongside the points.
 */
async function insertPointBatches<T extends TimePoint>(
  conn: AsyncDuckDBConnection,
  schema: TableSchema<T>,
  points: T[],
): Promise<void> {
  for (let i = 0; i < points.length; i += BATCH_SIZE) {
    const sql = buildInsertSQL(schema, points.slice(i, i + BATCH_SIZE));
    if (sql) await conn.query(sql);
  }
}

/**
 * Insert an array of points into the table in batches of 1000, atomically
 * (see `insertRows` for the transaction rule).
 */
export async function insertPoints<T extends TimePoint>(
  conn: AsyncDuckDBConnection,
  schema: TableSchema<T>,
  points: T[],
): Promise<void> {
  if (points.length === 0) return;
  await withTransaction(conn, () => insertPointBatches(conn, schema, points));
}

/**
 * Replace the whole table content with `points`, atomically
 * (see `replaceRows`, including the transaction rule).
 */
export async function replacePoints<T extends TimePoint>(
  conn: AsyncDuckDBConnection,
  schema: TableSchema<T>,
  points: T[],
): Promise<void> {
  await withTransaction(conn, async () => {
    await conn.query(`DELETE FROM ${schema.tableName}`);
    await insertPointBatches(conn, schema, points);
  });
}

/**
 * Delete all rows from the table.
 */
export async function clearTable(conn: AsyncDuckDBConnection, schema: TableSchema): Promise<void> {
  await conn.query(`DELETE FROM ${schema.tableName}`);
}

/**
 * Run the derived query and return results as a ChartDataMap.
 */
export async function queryDerived(
  conn: AsyncDuckDBConnection,
  schema: TableSchema,
  tMin?: number,
  maxPoints?: number,
  tMax?: number,
): Promise<ChartDataMap> {
  const sql = buildDerivedQuery(schema, tMin, maxPoints, tMax);
  const result = await conn.query(sql);

  const t = result.getChildAt(0)!.toArray() as Float64Array;
  const map: ChartDataMap = { t };

  for (let i = 0; i < schema.derived.length; i++) {
    const col = result.getChildAt(i + 1)!.toArray() as Float64Array;
    map[schema.derived[i].name] = col;
  }

  return map;
}

// Zoom query (a window, and the samples next to it)

/** Build a SELECT for the last row before `tMin` and the first one after `tMax`. */
export function buildNeighborsQuery(schema: TableSchema, tMin: number, tMax: number): string {
  const { tableName, derived } = schema;
  const columns = ["t", ...derived.map((d) => `${d.sql} AS ${d.name}`)].join(", ");
  return (
    `SELECT ${columns} FROM ${tableName} ` +
    `WHERE t = (SELECT MAX(t) FROM ${tableName} WHERE t < ${tMin}) ` +
    `OR t = (SELECT MIN(t) FROM ${tableName} WHERE t > ${tMax}) ORDER BY t`
  );
}

/**
 * Like `queryDerived` for `[tMin, tMax]`, with the next sample on each side of it
 * added, so that a line through the result crosses the whole window.
 */
export async function queryDerivedAround(
  conn: AsyncDuckDBConnection,
  schema: TableSchema,
  tMin: number,
  maxPoints: number,
  tMax: number,
): Promise<ChartDataMap> {
  const inside = await queryDerived(conn, schema, tMin, maxPoints, tMax);
  const next = await conn.query(buildNeighborsQuery(schema, tMin, tMax));
  const times = next.getChildAt(0)?.toArray() as Float64Array | undefined;
  if (!times || times.length === 0) return inside;
  // More than one where samples share a time.
  const before = times.filter((t) => t < tMin).length;
  const around: ChartDataMap = { t: inside.t };
  ["t", ...schema.derived.map((d) => d.name)].forEach((name, i) => {
    const edges = next.getChildAt(i)?.toArray() as Float64Array;
    around[name] = Float64Array.from([
      ...edges.subarray(0, before),
      ...inside[name],
      ...edges.subarray(before),
    ]);
  });
  return around;
}

// Incremental query (no downsampling — for hot path)

/**
 * Build a simple SELECT for new rows after `tAfter` (up to `tMax` when given),
 * with no downsampling.
 * Used for the hot path in cold/hot incremental updates.
 *
 * Relies on the monotonicity contract: t is strictly increasing, so
 * `t > tAfter` with strict inequality avoids re-fetching the boundary point.
 *
 * Derived columns must be row-local (no window functions or aggregation).
 */
export function buildIncrementalQuery(schema: TableSchema, tAfter: number, tMax?: number): string {
  const derivedCols = schema.derived.map((d) => `${d.sql} AS ${d.name}`);
  const selectCols = derivedCols.length > 0 ? `t, ${derivedCols.join(", ")}` : "t";
  const upper = tMax != null ? ` AND t <= ${tMax}` : "";
  return `SELECT ${selectCols} FROM ${schema.tableName} WHERE t > ${tAfter}${upper} ORDER BY t`;
}

/**
 * Run the incremental query and return results as a ChartDataMap.
 * No downsampling — returns all rows matching the condition.
 */
export async function queryDerivedIncremental(
  conn: AsyncDuckDBConnection,
  schema: TableSchema,
  tAfter: number,
  tMax?: number,
): Promise<ChartDataMap> {
  const sql = buildIncrementalQuery(schema, tAfter, tMax);
  const result = await conn.query(sql);

  const t = result.getChildAt(0)!.toArray() as Float64Array;
  const map: ChartDataMap = { t };

  for (let i = 0; i < schema.derived.length; i++) {
    const col = result.getChildAt(i + 1)!.toArray() as Float64Array;
    map[schema.derived[i].name] = col;
  }

  return map;
}

/** Configuration for periodic DuckDB compaction. */
export interface CompactOptions {
  /** Compact when total rows exceed this threshold. */
  maxRows: number;
  /** Keep this many recent rows at full resolution. */
  keepRecentRows: number;
  /** Downsample old data to this many representative rows. */
  targetOldRows: number;
}

/** Default compaction thresholds (see plan for rationale). */
export const COMPACT_DEFAULTS: CompactOptions = {
  maxRows: 50_000,
  keepRecentRows: 10_000,
  targetOldRows: 5_000,
};

/**
 * Compact old data in DuckDB to control memory usage.
 *
 * Keeps the most recent `keepRecentRows` at full resolution and
 * downsamples older rows to `targetOldRows` using NTILE bucketing.
 * Returns true if compaction was performed.
 *
 * Assumes t values are unique (one per simulation step).
 */
export async function compactTable(
  conn: AsyncDuckDBConnection,
  schema: TableSchema,
  opts: CompactOptions = COMPACT_DEFAULTS,
): Promise<boolean> {
  // 1. Check row count
  const countRes = await conn.query(`SELECT COUNT(*) AS total FROM ${schema.tableName}`);
  const total = Number(countRes.getChildAt(0)!.get(0));
  if (total <= opts.maxRows) return false;

  // 2. Find cutoff t (boundary between old and recent)
  if (opts.keepRecentRows >= total) return false;
  const cutoffRes = await conn.query(
    `SELECT t FROM (SELECT t, ROW_NUMBER() OVER (ORDER BY t DESC) AS rn ` +
      `FROM ${schema.tableName}) sub WHERE rn = ${opts.keepRecentRows} LIMIT 1`,
  );
  const cutoffT = Number(cutoffRes.getChildAt(0)!.get(0));

  // 3. Create temp table of keeper t values, delete non-keepers, cleanup
  try {
    await conn.query(buildCompactKeepersSQL(schema.tableName, cutoffT, opts.targetOldRows));
    await conn.query(buildCompactDeleteSQL(schema.tableName, cutoffT));
  } finally {
    await conn.query(`DROP TABLE IF EXISTS _compact_keepers`);
  }

  return true;
}
