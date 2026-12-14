import * as duckdb from "@duckdb/duckdb-wasm";

let dbPromise: Promise<duckdb.AsyncDuckDB> | null = null;

const MAX_ATTEMPTS = 3;
// Generous backstop for a silently-dead/hung worker — kept long so it does NOT
// abort a slow-but-healthy first load (large wasm fetch + compile on a slow
// network/device). The worker `error` listener below fast-fails the common
// load-failure case well before this fires.
const INIT_TIMEOUT_MS = 45000;

/**
 * URLs for one DuckDB-wasm platform bundle variant. Matches the shape
 * `duckdb.selectBundle` expects, but every field is a plain string so the
 * whole object is structured-clonable across a `postMessage` boundary
 * (Worker `init`) and free of any bundler-specific import syntax.
 */
export interface DuckDBBundleUrls {
  mvp: { mainModule: string; mainWorker: string };
  eh?: { mainModule: string; mainWorker: string };
  coi?: { mainModule: string; mainWorker: string; pthreadWorker: string };
}

/**
 * Where `initDuckDB` loads the DuckDB-wasm worker and wasm from.
 *
 * Required: uneri has no default source, so it never reaches the network
 * unless the app says so. The app resolves the URLs with its own bundler
 * (for Vite, `?url` imports of `@duckdb/duckdb-wasm/dist/*`) and passes them
 * in; to load from the jsDelivr CDN instead, pass `getJsDelivrBundles()`.
 */
export interface DuckDBInitOptions {
  bundles: DuckDBBundleUrls;
}

/**
 * The jsDelivr CDN bundle URLs for the `@duckdb/duckdb-wasm` version uneri is
 * built against. Loading from these needs internet access; pass them as
 * `{ bundles: getJsDelivrBundles() }` only when that is intended.
 */
export function getJsDelivrBundles(): DuckDBBundleUrls {
  return duckdb.getJsDelivrBundles();
}

const MISSING_BUNDLES_MESSAGE =
  "[uneri] DuckDB bundles are required: pass { bundles } with at least " +
  "mvp.mainModule and mvp.mainWorker. uneri has no default CDN; pass " +
  "getJsDelivrBundles() to load from jsDelivr on purpose.";

/**
 * Check that `options` names the bundle URLs to load, and return them.
 * Throws before any fetch when they are missing, since a JavaScript caller or
 * a hand-built worker message can omit them despite the types. Pure.
 */
export function checkDuckDBInitOptions(options: DuckDBInitOptions): DuckDBBundleUrls {
  const bundles = options?.bundles;
  const mvp = bundles?.mvp;
  if (!mvp?.mainModule || !mvp?.mainWorker) {
    throw new Error(MISSING_BUNDLES_MESSAGE);
  }
  // `selectBundle` may pick eh or coi over mvp, so each one passed in must be
  // complete too.
  const optional: [string, Record<string, string | undefined> | undefined, string[]][] = [
    ["eh", bundles.eh, ["mainModule", "mainWorker"]],
    ["coi", bundles.coi, ["mainModule", "mainWorker", "pthreadWorker"]],
  ];
  for (const [variant, urls, fields] of optional) {
    if (urls == null) continue;
    const missing = fields.find((f) => !urls[f]);
    if (missing) {
      throw new Error(`[uneri] DuckDB bundle "${variant}" is missing ${missing}.`);
    }
  }
  return bundles;
}

/**
 * Resolve a (possibly root-relative) bundle URL to an absolute URL against
 * `base`. DuckDB instantiates its worker from a Blob whose base is the opaque
 * `blob:` URL, against which a root-relative path like `/assets/duckdb-eh.wasm`
 * (what a Vite `?url` import yields) cannot be resolved — `importScripts` throws
 * "invalid URL". Absolutizing here lets callers pass the URLs their bundler
 * produces verbatim. Already-absolute URLs (e.g. jsDelivr) pass through
 * unchanged. Pure.
 */
export function toAbsoluteBundleUrl(url: string, base: string): string {
  return new URL(url, base).href;
}

/**
 * One DuckDB-wasm instantiation attempt against an already-selected bundle set.
 *
 * Rejects (rather than hanging) when the worker/wasm can't be fetched: a failed
 * `importScripts` kills the worker, after which `instantiate()` would otherwise
 * wait forever for a dead worker to reply. A worker `error` event or an overall
 * timeout both abort the attempt so the caller can retry.
 */
async function instantiateOnce(bundles: duckdb.DuckDBBundles): Promise<duckdb.AsyncDuckDB> {
  const selected = await duckdb.selectBundle(bundles);

  if (!selected.mainWorker) {
    throw new Error("Selected DuckDB bundle has no mainWorker URL");
  }
  // Absolutize against the worker's own origin so root-relative bundler URLs
  // work inside the blob worker below (see `toAbsoluteBundleUrl`).
  const base = self.location.href;
  const mainWorker = toAbsoluteBundleUrl(selected.mainWorker, base);
  const mainModule = toAbsoluteBundleUrl(selected.mainModule, base);
  const pthreadWorker =
    selected.pthreadWorker != null ? toAbsoluteBundleUrl(selected.pthreadWorker, base) : undefined;

  const workerUrl = URL.createObjectURL(
    new Blob([`importScripts("${mainWorker}");`], { type: "text/javascript" }),
  );
  const worker = new Worker(workerUrl);
  const db = new duckdb.AsyncDuckDB(new duckdb.VoidLogger(), worker);

  try {
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`DuckDB init timed out after ${INIT_TIMEOUT_MS}ms`)),
        INIT_TIMEOUT_MS,
      );
      const settle = (fn: () => void) => {
        clearTimeout(timer);
        fn();
      };
      worker.addEventListener(
        "error",
        (ev: ErrorEvent) =>
          settle(() =>
            reject(new Error(`DuckDB worker failed to load: ${ev.message || "unknown error"}`)),
          ),
        { once: true },
      );
      db.instantiate(mainModule, pthreadWorker).then(
        () => settle(resolve),
        (err) => settle(() => reject(err)),
      );
    });
    return db;
  } catch (e) {
    worker.terminate();
    throw e;
  } finally {
    URL.revokeObjectURL(workerUrl);
  }
}

/** Run `instantiateOnce` up to `MAX_ATTEMPTS` times with linear backoff. */
async function instantiateWithRetry(bundles: duckdb.DuckDBBundles): Promise<duckdb.AsyncDuckDB> {
  let lastError: unknown;
  for (let attempt = 1; attempt <= MAX_ATTEMPTS; attempt++) {
    try {
      return await instantiateOnce(bundles);
    } catch (e) {
      lastError = e;
      if (attempt < MAX_ATTEMPTS) {
        await new Promise((r) => setTimeout(r, attempt * 500));
      }
    }
  }
  throw lastError instanceof Error ? lastError : new Error(String(lastError));
}

/**
 * Initialize DuckDB-wasm (singleton) from the bundle URLs in `options`.
 * Retries a few times so a transient load hiccup doesn't fail the whole
 * session — historically a source of viewer E2E flakiness (see #70/#65).
 * Safe to call multiple times — returns the same promise, so the first
 * caller's `options` win.
 */
export function initDuckDB(options: DuckDBInitOptions): Promise<duckdb.AsyncDuckDB> {
  // Checked on every call, before the cached instance is returned, so a call
  // without bundles fails even after another caller has started DuckDB.
  let bundles: DuckDBBundleUrls;
  try {
    bundles = checkDuckDBInitOptions(options);
  } catch (e) {
    // Not cached: a later call with valid options should still succeed.
    return Promise.reject(e);
  }

  // TODO: a later call with different bundles silently gets the first
  // caller's instance; reject that as a configuration conflict instead.
  if (dbPromise) return dbPromise;

  dbPromise = instantiateWithRetry(bundles as duckdb.DuckDBBundles);

  // If every attempt failed, drop the cached rejected promise so a later call
  // (e.g. after the user reconnects) retries from scratch instead of replaying
  // the same rejection for the rest of the session.
  dbPromise.catch(() => {
    dbPromise = null;
  });

  return dbPromise;
}
