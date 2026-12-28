/// <reference types="vite/client" />
import ehWorker from "@duckdb/duckdb-wasm/dist/duckdb-browser-eh.worker.js?url";
import mvpWorker from "@duckdb/duckdb-wasm/dist/duckdb-browser-mvp.worker.js?url";
import ehWasm from "@duckdb/duckdb-wasm/dist/duckdb-eh.wasm?url";
import mvpWasm from "@duckdb/duckdb-wasm/dist/duckdb-mvp.wasm?url";
import type { DuckDBInitOptions } from "../src/index.js";

/**
 * DuckDB-wasm served by the examples' own Vite server, so they run without
 * internet access. This is the setup the README shows for a Vite app.
 */
export const duckDB: DuckDBInitOptions = {
  bundles: {
    mvp: { mainModule: mvpWasm, mainWorker: mvpWorker },
    eh: { mainModule: ehWasm, mainWorker: ehWorker },
  },
};
