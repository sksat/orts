/**
 * E2E test: once a file with several satellites is charted, the chart worker
 * sends nothing more while the data stays the same.
 */

import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

const ROW = "6778,0,0,0,7.669,0,6778,0,0.9,0,0,0";
const LAST_T = 1000;
/** Longer than two query cycles of the worker (4 ticks of 500 ms each). */
const IDLE_MS = 5_000;

function broadcasts(page: Page): Promise<number> {
  return page.evaluate(() => (window as unknown as { __broadcasts: number }).__broadcasts);
}

test("an unchanged multi-satellite chart is not queried again", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __broadcasts: number; Worker: typeof Worker };
    w.__broadcasts = 0;
    w.Worker = class extends Worker {
      constructor(url: string | URL, options?: WorkerOptions) {
        super(url, options);
        this.addEventListener("message", (e) => {
          if (e.data?.type === "multi-chart-data") w.__broadcasts++;
        });
      }
    };
  });
  const lines = [
    "# mu = 398600.4418 km^3/s^2",
    "# epoch_jd = 2451545.0",
    "# satellites = sat-a, sat-b",
  ];
  for (let t = 0; t <= LAST_T; t += 10) lines.push(`sat-a,${t},${ROW}`, `sat-b,${t},${ROW}`);
  const path = join(tmpdir(), `orts-multi-idle-${Date.now()}.csv`);
  writeFileSync(path, lines.join("\n"));

  await page.goto("/?noAutoConnect=1");
  await page.locator('input[type="file"]').setInputFiles(path);
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const data = (window as unknown as Record<string, unknown>).__debug_multi_chart_data as {
            altitude?: { t: ArrayLike<number>; values: unknown[] } | null;
          } | null;
          const altitude = data?.altitude;
          return altitude ? [altitude.values.length, altitude.t[altitude.t.length - 1]] : null;
        }),
      { timeout: 30_000 },
    )
    .toEqual([2, LAST_T]);

  const before = await broadcasts(page);
  expect(before).toBeGreaterThan(0);
  await page.waitForTimeout(IDLE_MS);
  expect(await broadcasts(page)).toBe(before);
});
