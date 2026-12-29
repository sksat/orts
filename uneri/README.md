# uneri

DuckDB-wasm + uPlot time-series charting library for real-time streaming data.

Generic schema-driven design: define columns and derived SQL expressions, and uneri handles DuckDB ingestion, query-time downsampling, and chart rendering.

## DuckDB-wasm assets

uneri loads the DuckDB-wasm worker and wasm only from URLs you pass in, so an app that serves them itself runs without internet access. Every API that starts DuckDB takes them: `initDuckDB(options)`, `useDuckDB(schema, options)`, and the `duckDB` option of `useTimeSeriesStoreWorker` and the worker clients. There is no default.

Install `@duckdb/duckdb-wasm` as a direct dependency of your app, at the version uneri depends on (uneri's build contains that version's JavaScript, and the wasm must match it):

```bash
pnpm add @sksat/uneri @duckdb/duckdb-wasm@1.32.0
```

With Vite, `?url` imports emit the files into your build and give their URLs:

```ts
import ehWorker from "@duckdb/duckdb-wasm/dist/duckdb-browser-eh.worker.js?url";
import mvpWorker from "@duckdb/duckdb-wasm/dist/duckdb-browser-mvp.worker.js?url";
import ehWasm from "@duckdb/duckdb-wasm/dist/duckdb-eh.wasm?url";
import mvpWasm from "@duckdb/duckdb-wasm/dist/duckdb-mvp.wasm?url";
import type { DuckDBInitOptions } from "@sksat/uneri";

export const duckDB: DuckDBInitOptions = {
  bundles: {
    mvp: { mainModule: mvpWasm, mainWorker: mvpWorker },
    eh: { mainModule: ehWasm, mainWorker: ehWorker },
  },
};

// useDuckDB(schema, duckDB)
// useTimeSeriesStoreWorker({ schema, ingestBufferRef, duckDB })
```

DuckDB picks `eh` on browsers with WebAssembly exception handling and falls back to `mvp`. To load from the jsDelivr CDN instead, pass `{ bundles: getJsDelivrBundles() }`; that needs internet access.

## Build

```bash
pnpm install
pnpm build
```

## Test

```bash
pnpm test        # vitest unit tests
pnpm test:e2e    # Playwright E2E tests
```

## Examples

### sine-wave

Basic real-time sine/cosine visualization.

```bash
pnpm example:sine-wave
```

Open http://localhost:5174

### mixed-density

Mixed-density data test: sparse overview (100 points over 5000s) + dense streaming (100 msg/sec). Used for E2E testing of the time-bucket downsampling algorithm.

```bash
pnpm example:mixed-density
```

Open http://localhost:5175

## Architecture

- `IngestBuffer<T>` — staging buffer with drain pattern (decouples WebSocket arrival from DuckDB insertion)
- `useDuckDB(schema, options)` — initializes DuckDB-wasm from `options.bundles`, creates table
- `useTimeSeriesStore(options)` — tick loop: drain buffer → INSERT → periodic query with downsampling
- `TimeSeriesChart` — uPlot wrapper that takes new data without rebuilding the chart, and reports a drag as `onZoom`
- `buildDerivedQuery(schema, tMin, maxPoints)` — time-bucket downsampling SQL
- `sliceArrays` / `lowerBound` / `upperBound` — binary search viewport clipping
