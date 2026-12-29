/**
 * E2E test: with a time range selected, the chart of a loaded file shows the
 * range that ends at the playback time, wherever that is in the file.
 */

import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

const ROW = "6778,0,0,0,7.669,0,6778,0,0.9,0,0,0";

/** First and last time of the chart, or null while it holds no sample. */
function chartSpan(page: Page): Promise<[number, number] | null> {
  return page.evaluate(() => {
    const t = (
      (window as unknown as Record<string, unknown>).__debug_duckdb_chart_data as {
        t?: ArrayLike<number>;
      } | null
    )?.t;
    return t && t.length > 0 ? [t[0], t[t.length - 1]] : null;
  });
}

test("the chart shows the range before the time sought to", async ({ page }) => {
  // One row every 10 s, from 0 to 1000 s.
  const path = join(tmpdir(), `orts-seek-range-${Date.now()}.csv`);
  writeFileSync(
    path,
    [
      "# mu = 398600.4418 km^3/s^2",
      "# epoch_jd = 2451545.0",
      ...Array.from({ length: 101 }, (_, i) => `${i * 10},${ROW}`),
    ].join("\n"),
  );
  await page.goto("/?noAutoConnect=1&timeRange=300");
  await page.locator('input[type="file"]').setInputFiles(path);
  await expect(page.getByTestId("playback-mode")).toHaveText("Replay", { timeout: 10_000 });
  await expect.poll(() => chartSpan(page), { timeout: 30_000 }).toEqual([700, 1000]);

  const slider = page.getByTestId("time-slider");
  const max = Number(await slider.getAttribute("max"));
  for (const [fraction, span] of [
    [0.2, [0, 200]],
    [0.9, [600, 900]],
    [0.2, [0, 200]],
  ] as const) {
    await slider.fill(String(fraction * max));
    await expect.poll(() => chartSpan(page), { timeout: 10_000 }).toEqual(span);
  }
});
