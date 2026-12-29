/**
 * E2E test: the chart stays drawn while DuckDB prepares its answer.
 *
 * A loaded file is charted from the live buffer while it loads and from DuckDB
 * once it rests at its end. DuckDB takes up to a second or so to answer, and
 * the points are already in the page.
 */

import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "@playwright/test";

test("a loaded file's chart does not go blank before DuckDB answers", async ({ page }) => {
  const path = join(tmpdir(), `orts-no-blank-${Date.now()}.csv`);
  const rows = [0, 10, 20].map((t) => `${t},6778,0,0,0,7.669,0,6778,0,0.9,0,0,0`);
  writeFileSync(
    path,
    ["# mu = 398600.4418 km^3/s^2", "# epoch_jd = 2451545.0", ...rows].join("\n"),
  );

  // The number of points of each chart the page draws, in order.
  await page.addInitScript(() => {
    const drawn: number[] = [];
    let current: { t?: ArrayLike<number> } | null = null;
    Object.defineProperty(window, "__debug_chart_data", {
      get: () => current,
      set: (next) => {
        current = next;
        drawn.push(next?.t?.length ?? 0);
      },
    });
    (window as unknown as Record<string, unknown>).__drawn = drawn;
  });
  await page.goto("/?noAutoConnect=1");
  await page.locator('input[type="file"]').setInputFiles(path);
  await expect
    .poll(
      () =>
        page.evaluate(
          () => (window as unknown as Record<string, any>).__debug_duckdb_chart_data?.t.length,
        ),
      { timeout: 30_000 },
    )
    .toBe(3);

  const drawn = await page.evaluate(() => (window as unknown as Record<string, number[]>).__drawn);
  const fromFirst = drawn.slice(drawn.findIndex((n) => n > 0));
  expect(fromFirst.every((n) => n === 3)).toBe(true);
});
