import { expect, type Page, test } from "@playwright/test";

/**
 * uneri works without internet access: DuckDB-wasm starts from the bundle URLs
 * the app passes in, and nothing is fetched from outside the local servers.
 *
 * Two layers block the internet. `--host-resolver-rules` makes every hostname
 * but localhost unresolvable inside the browser, which also covers DuckDB's
 * worker: uneri starts it from a blob URL inside its own chart worker, and a
 * nested worker's requests may not reach Playwright's routing. The route
 * handler aborts and records what Playwright does see, so the test can name
 * the URL that tried to leave.
 */

const LOCAL_HOSTS = new Set(["localhost", "127.0.0.1"]);

test.use({
  launchOptions: {
    args: ["--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1"],
  },
});

async function blockInternet(page: Page): Promise<string[]> {
  const external: string[] = [];
  await page.context().route("**/*", async (route) => {
    const url = new URL(route.request().url());
    if (url.protocol === "blob:" || url.protocol === "data:" || LOCAL_HOSTS.has(url.hostname)) {
      await route.continue();
      return;
    }
    external.push(url.href);
    await route.abort("internetdisconnected");
  });
  return external;
}

test("worker path: DuckDB in the chart worker answers queries with the internet blocked", async ({
  page,
}) => {
  test.setTimeout(60000);
  const external = await blockInternet(page);
  await page.goto("http://localhost:5175");

  // The row count is a SQL query against the worker's DuckDB; it only comes
  // back once DuckDB has started. Each attempt gives up after 2 s so that a
  // DuckDB that never starts fails the poll instead of hanging the test.
  await expect
    .poll(
      () =>
        page.evaluate(async () => {
          const debug = (window as any).__uneriDebug;
          if (!debug?.queryRowCount) return 0;
          const timeout = new Promise<number>((r) => setTimeout(() => r(0), 2000));
          return Promise.race([debug.queryRowCount() as Promise<number>, timeout]);
        }),
      { timeout: 45000 },
    )
    .toBeGreaterThan(0);

  expect(external).toEqual([]);
});

test("main-thread path: useDuckDB connects and queries with the internet blocked", async ({
  page,
}) => {
  test.setTimeout(60000);
  const external = await blockInternet(page);
  await page.goto("http://localhost:5177");

  // `queryAlignment` runs SQL on the main-thread DuckDB. It throws until the
  // connection exists and the first rows are flushed into the tables, so poll
  // until it returns rows.
  await expect
    .poll(
      () =>
        page.evaluate(async () => {
          const debug = (window as any).__multiTableDebug;
          if (debug?.conn == null) return 0;
          try {
            const result = await debug.queryAlignment();
            return result.alphaT.length as number;
          } catch {
            return 0;
          }
        }),
      { timeout: 45000 },
    )
    .toBeGreaterThan(0);

  expect(external).toEqual([]);
});
