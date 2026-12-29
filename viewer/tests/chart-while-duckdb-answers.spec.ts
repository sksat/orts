/**
 * E2E test: the chart stays drawn while DuckDB prepares its answer.
 *
 * A loaded file is charted from the live buffer while it loads and from DuckDB
 * once it rests at its end. DuckDB takes up to a second or so to answer, and
 * the points are already in the page. The tests hold its answers back, so what
 * they see drawn cannot come from it.
 */

import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

/** Deliver no chart data from the Worker while `window.__holdChartData` is set. */
async function holdableChartData(page: Page, held: boolean): Promise<void> {
  await page.addInitScript((initial) => {
    const w = window as unknown as { __holdChartData: boolean; __releaseChartData: () => void };
    w.__holdChartData = initial;
    let last: (() => void) | null = null;
    w.__releaseChartData = () => {
      w.__holdChartData = false;
      last?.();
      last = null;
    };
    const Native = window.Worker;
    window.Worker = class extends Native {
      set onmessage(handler: ((e: MessageEvent) => void) | null) {
        super.onmessage = (e: MessageEvent) => {
          if (w.__holdChartData && e.data?.type === "chart-data") {
            last = () => handler?.(e);
            return;
          }
          handler?.(e);
        };
      }
    };
  }, held);
}

function setHeld(page: Page, held: boolean): Promise<void> {
  return page.evaluate((hold) => {
    const w = window as unknown as { __holdChartData: boolean; __releaseChartData: () => void };
    if (hold) w.__holdChartData = true;
    else w.__releaseChartData();
  }, held);
}

/** First and last time, or null without a sample. */
function span(page: Page, hook: string): Promise<[number, number] | null> {
  return page.evaluate((name) => {
    const t = (window as unknown as Record<string, { t?: ArrayLike<number> } | null>)[name]?.t;
    return t && t.length > 0 ? [t[0], t[t.length - 1]] : null;
  }, hook);
}
const drawn = (page: Page) => span(page, "__debug_chart_data");
const drawnFromDuckDb = (page: Page) => span(page, "__debug_duckdb_chart_data");

/** Pixels the first chart draws in colour: the line, as axes and labels are grey. */
function linePixels(page: Page): Promise<number> {
  return page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>(".uplot canvas");
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return 0;
    const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
    let count = 0;
    for (let i = 0; i < data.length; i += 4) {
      const rgb = [data[i], data[i + 1], data[i + 2]];
      if (data[i + 3] > 200 && Math.max(...rgb) - Math.min(...rgb) > 60) count++;
    }
    return count;
  });
}

/** The chart shows a line. Reading a canvas back takes seconds on a busy machine. */
function expectLine(page: Page): Promise<void> {
  return expect.poll(() => linePixels(page), { timeout: 30_000 }).toBeGreaterThan(100);
}

/** Load a file with one row every 10 s, from 0 to 1000 s. */
async function loadFile(page: Page, query: string): Promise<void> {
  const path = join(tmpdir(), `orts-held-duckdb-${Date.now()}-${Math.random()}.csv`);
  const rows = Array.from(
    { length: 101 },
    (_, i) => `${i * 10},6778,0,0,0,7.669,0,6778,0,0.9,0,0,0`,
  );
  writeFileSync(
    path,
    ["# mu = 398600.4418 km^3/s^2", "# epoch_jd = 2451545.0", ...rows].join("\n"),
  );
  await page.goto(`/?noAutoConnect=1${query}`);
  await page.locator('input[type="file"]').setInputFiles(path);
  await expect(page.getByTestId("playback-mode")).toHaveText("Replay", { timeout: 10_000 });
}

test("a loaded file is charted before DuckDB answers", async ({ page }) => {
  await holdableChartData(page, true);
  await loadFile(page, "");

  await expect.poll(() => drawn(page)).toEqual([0, 1000]);
  expect(await drawnFromDuckDb(page)).toBeNull();
  await expectLine(page);

  await setHeld(page, false);
  await expect.poll(() => drawnFromDuckDb(page), { timeout: 30_000 }).toEqual([0, 1000]);
});

test("a seek is charted before DuckDB answers for the new range", async ({ page }) => {
  await holdableChartData(page, false);
  await loadFile(page, "&timeRange=300");
  await expect.poll(() => drawnFromDuckDb(page), { timeout: 30_000 }).toEqual([700, 1000]);

  await setHeld(page, true);
  // 700 s is the one sample the answer for 700..1000 s shares with the new range.
  const slider = page.getByTestId("time-slider");
  await slider.fill(String(0.7 * Number(await slider.getAttribute("max"))));

  await expect.poll(() => drawn(page)).toEqual([400, 700]);
  expect(await drawnFromDuckDb(page)).toBeNull();
  await expectLine(page);

  await setHeld(page, false);
  await expect.poll(() => drawnFromDuckDb(page), { timeout: 30_000 }).toEqual([400, 700]);
});
