import type { AsyncDuckDB, AsyncDuckDBConnection } from "@duckdb/duckdb-wasm";
import { useEffect, useRef, useState } from "react";
import { type DuckDBInitOptions, initDuckDB } from "../db/duckdb.js";
import { createTable } from "../db/store.js";
import type { TableSchema } from "../types.js";

export interface UseDuckDBReturn {
  db: AsyncDuckDB | null;
  conn: AsyncDuckDBConnection | null;
  isReady: boolean;
  error: string | null;
}

/**
 * Start DuckDB-wasm on the main thread from `options.bundles` and create
 * `schema`'s table. `options` is read once, on mount.
 */
export function useDuckDB(schema: TableSchema, options: DuckDBInitOptions): UseDuckDBReturn {
  const [db, setDb] = useState<AsyncDuckDB | null>(null);
  const [conn, setConn] = useState<AsyncDuckDBConnection | null>(null);
  const [error, setError] = useState<string | null>(null);
  const initRef = useRef(false);

  useEffect(() => {
    if (initRef.current) return;
    initRef.current = true;

    (async () => {
      try {
        const database = await initDuckDB(options);
        const connection = await database.connect();
        await createTable(connection, schema);
        setDb(database);
        setConn(connection);
      } catch (e) {
        console.error("DuckDB init failed:", e);
        setError(e instanceof Error ? e.message : "DuckDB init failed");
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return { db, conn, isReady: conn !== null, error };
}
