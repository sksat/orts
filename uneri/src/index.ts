// uneri - DuckDB + uPlot time-series charting library

export type {
  MultiSeriesData,
  SeriesConfig,
} from "./components/TimeSeriesChart.js";
// Components
export {
  buildMultiSeriesConfig,
  safeYRange,
  TimeSeriesChart,
} from "./components/TimeSeriesChart.js";
// DB
export type { DuckDBBundleUrls, DuckDBInitOptions } from "./db/duckdb.js";
export { getJsDelivrBundles, initDuckDB } from "./db/duckdb.js";
export { IngestBuffer } from "./db/IngestBuffer.js";
export type { CompactOptions } from "./db/store.js";
export {
  buildCompactDeleteSQL,
  buildCompactKeepersSQL,
  buildCreateTableSQL,
  buildDerivedQuery,
  buildIncrementalQuery,
  buildInsertSQL,
  buildInsertSQLFromRows,
  COMPACT_DEFAULTS,
  clearTable,
  compactTable,
  createTable,
  insertPoints,
  insertRows,
  queryDerived,
  queryDerivedIncremental,
  replacePoints,
  replaceRows,
  withTransaction,
} from "./db/store.js";
export type { UseDuckDBReturn } from "./hooks/useDuckDB.js";
// Hooks
export { useDuckDB } from "./hooks/useDuckDB.js";
export type {
  FetchWindow,
  TimeRange,
  UseTimeSeriesStoreOptions,
  UseTimeSeriesStoreReturn,
} from "./hooks/useTimeSeriesStore.js";
export {
  computeTMin,
  DISPLAY_MAX_POINTS,
  useTimeSeriesStore,
} from "./hooks/useTimeSeriesStore.js";
export type { UseTimeSeriesStoreWorkerOptions } from "./hooks/useTimeSeriesStoreWorker.js";
export { useTimeSeriesStoreWorker } from "./hooks/useTimeSeriesStoreWorker.js";
// Types
export type {
  ChartDataMap,
  ColumnDef,
  ColumnType,
  DerivedColumn,
  TableSchema,
  TimePoint,
} from "./types.js";
export type {
  AlignedMultiSeries,
  NamedTimeSeries,
} from "./utils/alignTimeSeries.js";
export { alignTimeSeries } from "./utils/alignTimeSeries.js";
export { ChartBuffer } from "./utils/ChartBuffer.js";
// Utilities
export {
  lowerBound,
  quantizeChartTime,
  sliceArrays,
  upperBound,
} from "./utils/chartViewport.js";
export { mergeChartData, trimChartDataLeft } from "./utils/mergeChartData.js";
// Worker
export { ChartDataWorkerClient } from "./worker/chartDataWorkerClient.js";
export type { RowTuple, WorkerTableSchema } from "./worker/protocol.js";
