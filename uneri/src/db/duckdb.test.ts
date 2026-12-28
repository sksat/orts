import * as duckdb from "@duckdb/duckdb-wasm";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  checkDuckDBInitOptions,
  type DuckDBBundleUrls,
  type DuckDBInitOptions,
  getJsDelivrBundles,
  initDuckDB,
  toAbsoluteBundleUrl,
} from "./duckdb.js";

// Self-hosted bundle URLs as an app bundler (e.g. Vite `?url`) would resolve
// them: root-relative asset paths, never a CDN.
const LOCAL_BUNDLES: DuckDBBundleUrls = {
  mvp: {
    mainModule: "/assets/duckdb-mvp.wasm",
    mainWorker: "/assets/duckdb-browser-mvp.worker.js",
  },
  eh: {
    mainModule: "/assets/duckdb-eh.wasm",
    mainWorker: "/assets/duckdb-browser-eh.worker.js",
  },
};

describe("checkDuckDBInitOptions", () => {
  it("returns the bundles the app passed in, unchanged", () => {
    expect(checkDuckDBInitOptions({ bundles: LOCAL_BUNDLES })).toBe(LOCAL_BUNDLES);
  });

  it("accepts an mvp-only bundle set (eh and coi are optional)", () => {
    const mvpOnly: DuckDBBundleUrls = { mvp: LOCAL_BUNDLES.mvp };
    expect(checkDuckDBInitOptions({ bundles: mvpOnly })).toBe(mvpOnly);
  });

  // A JavaScript caller, or a worker message built without the field, gets
  // past the type checker; these must fail before any fetch, and name the
  // missing piece instead of falling back to a CDN.
  it.each([
    ["no options", undefined],
    ["no bundles", {}],
    ["no mvp bundle", { bundles: {} }],
    ["mvp without its worker", { bundles: { mvp: { mainModule: "/assets/duckdb-mvp.wasm" } } }],
    [
      "mvp with an empty module URL",
      { bundles: { mvp: { mainModule: "", mainWorker: "/assets/duckdb-browser-mvp.worker.js" } } },
    ],
  ])("rejects %s, saying there is no default CDN", (_label, options) => {
    expect(() => checkDuckDBInitOptions(options as unknown as DuckDBInitOptions)).toThrow(
      /DuckDB bundles are required[\s\S]*no default CDN/,
    );
  });
});

describe("checkDuckDBInitOptions with optional variants", () => {
  // DuckDB may pick eh or coi over mvp on a capable browser, so an incomplete
  // one would be fetched as `/undefined` instead of failing up front.
  it.each([
    [
      "eh",
      "mainModule",
      { ...LOCAL_BUNDLES, eh: { mainWorker: "/assets/duckdb-browser-eh.worker.js" } },
    ],
    [
      "coi",
      "pthreadWorker",
      {
        ...LOCAL_BUNDLES,
        coi: {
          mainModule: "/assets/duckdb-coi.wasm",
          mainWorker: "/assets/duckdb-browser-coi.worker.js",
        },
      },
    ],
  ])("rejects a %s bundle without its %s", (variant, field, bundles) => {
    expect(() => checkDuckDBInitOptions({ bundles } as unknown as DuckDBInitOptions)).toThrow(
      `DuckDB bundle "${variant}" is missing ${field}`,
    );
  });
});

describe("initDuckDB", () => {
  const RealWorker = globalThis.Worker;
  afterEach(() => {
    globalThis.Worker = RealWorker;
  });

  it("rejects missing bundles without starting a worker", async () => {
    const workerSpy = vi.fn();
    globalThis.Worker = workerSpy as unknown as typeof Worker;
    await expect(initDuckDB(undefined as unknown as DuckDBInitOptions)).rejects.toThrow(
      /DuckDB bundles are required/,
    );
    expect(workerSpy).not.toHaveBeenCalled();
  });
});

describe("initDuckDB after a successful start", () => {
  const RealWorker = globalThis.Worker;
  afterEach(() => {
    globalThis.Worker = RealWorker;
    vi.useRealTimers();
  });

  // The shared instance must not let a later call skip the bundle check: a
  // second worker `init` without `duckDB` would otherwise start silently.
  it("still rejects missing bundles once an instance is cached", async () => {
    vi.useFakeTimers();
    // A worker that never answers keeps the first start pending, so the
    // instance stays cached without a real DuckDB.
    globalThis.Worker = class {
      addEventListener() {}
      removeEventListener() {}
      postMessage() {}
      terminate() {}
    } as unknown as typeof Worker;
    vi.resetModules();
    const fresh = await import("./duckdb.js");
    void fresh.initDuckDB({ bundles: LOCAL_BUNDLES });
    await expect(fresh.initDuckDB(undefined as unknown as DuckDBInitOptions)).rejects.toThrow(
      /DuckDB bundles are required/,
    );
  });
});

describe("getJsDelivrBundles", () => {
  // The CDN is reachable only by passing these explicitly, so a search for
  // `getJsDelivrBundles` finds every place that needs internet access.
  it("points at jsDelivr and is accepted as an explicit bundle set", () => {
    const cdn = getJsDelivrBundles();
    expect(cdn.mvp.mainModule).toBe(duckdb.getJsDelivrBundles().mvp.mainModule);
    expect(new URL(cdn.mvp.mainModule).hostname).toBe("cdn.jsdelivr.net");
    expect(checkDuckDBInitOptions({ bundles: cdn })).toBe(cdn);
  });
});

describe("toAbsoluteBundleUrl", () => {
  // DuckDB instantiates its worker from a Blob whose base is the opaque
  // `blob:` URL, so root-relative paths (what a Vite `?url` import yields)
  // must be absolutized against the document origin before `importScripts`.
  const WORKER_BASE = "http://localhost:15173/@fs/repo/uneri/src/worker/multiChartDataWorker.ts";

  it("absolutizes a Vite build root-relative asset path against the origin", () => {
    expect(toAbsoluteBundleUrl("/assets/duckdb-eh.wasm", WORKER_BASE)).toBe(
      "http://localhost:15173/assets/duckdb-eh.wasm",
    );
  });

  it("absolutizes a Vite dev `/@fs/` path against the origin", () => {
    expect(toAbsoluteBundleUrl("/@fs/repo/node_modules/duckdb-eh.wasm?url", WORKER_BASE)).toBe(
      "http://localhost:15173/@fs/repo/node_modules/duckdb-eh.wasm?url",
    );
  });

  it("honors a configured base path in the root-relative URL", () => {
    expect(
      toAbsoluteBundleUrl(
        "/orts/viewer/assets/duckdb-eh.wasm",
        "https://sksat.github.io/orts/viewer/",
      ),
    ).toBe("https://sksat.github.io/orts/viewer/assets/duckdb-eh.wasm");
  });

  it("passes an already-absolute URL (e.g. jsDelivr) through unchanged", () => {
    const cdn = "https://cdn.jsdelivr.net/npm/@duckdb/duckdb-wasm/dist/duckdb-eh.wasm";
    expect(toAbsoluteBundleUrl(cdn, WORKER_BASE)).toBe(cdn);
  });
});
