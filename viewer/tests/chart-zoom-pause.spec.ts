/**
 * E2E test: a chart zoomed by dragging keeps the range dragged over as new data
 * arrives and when playback pauses, and shows all its data again on request.
 *
 * A zoomed chart of one satellite is drawn from the live buffer while that holds
 * the whole range, or else from DuckDB. Charts of several always are from DuckDB.
 */

import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import {
  BACKLOG_S,
  chartSpan,
  dragOverChart,
  openLiveStream,
  recordAxis,
  showsRange,
} from "./liveStream.js";

test.describe.configure({ mode: "parallel" });

type Range = [number, number];
type AxisLog = () => Promise<Range[]>;

/** Whether the first chart draws anything coloured, as only its lines are. */
function drawsLine(page: Page): Promise<boolean> {
  return page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>(".uplot canvas");
    const plot = document.querySelector<HTMLElement>(".uplot .u-over");
    const context = canvas?.getContext("2d");
    if (!canvas || !plot || !context) return false;
    const scale = canvas.width / canvas.clientWidth;
    const at = [plot.offsetLeft, plot.offsetTop, plot.clientWidth, plot.clientHeight];
    const [x, y, width, height] = at.map((px) => Math.round(px * scale));
    const { data } = context.getImageData(x, y, width, height);
    for (let i = 0; i < data.length; i += 4) {
      const [min, max] = [
        Math.min(data[i], data[i + 1], data[i + 2]),
        Math.max(data[i], data[i + 1], data[i + 2]),
      ];
      if (data[i + 3] > 200 && max - min > 80) return true;
    }
    return false;
  });
}

async function pause(page: Page): Promise<void> {
  await page.getByTestId("play-pause-btn").click();
  await expect(page.getByTestId("playback-mode")).toHaveText("Paused");
}

/** Zoom the live chart to the middle half of what it shows. */
async function zoomLive(
  page: Page,
  ids?: string[],
): Promise<{ zoomed: Range; axisLog: AxisLog; from: number }> {
  await openLiveStream(page, ids);
  await expect.poll(() => chartSpan(page), { timeout: 30_000 }).not.toBeNull();
  const axisLog = await recordAxis(page);
  const zoomed = await dragOverChart(page, 0.25, 0.75, axisLog);
  const firstZoomed = async () => (await axisLog()).findIndex((axis) => showsRange(axis, zoomed));
  await expect.poll(firstZoomed, { timeout: 30_000 }).toBeGreaterThanOrEqual(0);
  return { zoomed, axisLog, from: await firstZoomed() };
}

for (const ids of [["alpha"], ["alpha", "beta"]]) {
  test(`the zoomed live chart of ${ids.length} keeps its range, also over a pause`, async ({
    page,
  }) => {
    const { zoomed, axisLog, from } = await zoomLive(page, ids);
    // Past the zoom's own answer from DuckDB, with new samples arriving.
    await page.waitForTimeout(1500);
    const newest = page.getByTestId("playback-time");
    await expect(newest).not.toHaveText(await newest.innerText(), { timeout: 30_000 });
    await pause(page);
    // Past the data's own answer to the pause, from DuckDB.
    await page.waitForTimeout(1500);

    const drawn = (await axisLog()).slice(from);
    expect(drawn.filter((axis) => !showsRange(axis, zoomed))).toEqual([]);
  });
}

test("the selected time range's button leaves a zoom while paused", async ({ page }) => {
  const { axisLog } = await zoomLive(page);
  await pause(page);

  await page.getByRole("button", { name: "All", exact: true }).click();
  await expect
    .poll(async () => (await axisLog()).at(-1)?.[1], { timeout: 30_000 })
    .toBeGreaterThan(0.98 * BACKLOG_S);
  expect((await axisLog()).at(-1)?.[0]).toBeLessThan(0.02 * BACKLOG_S);
});

test("a double click leaves a zoom, and the live chart goes on with new data", async ({ page }) => {
  const { axisLog } = await zoomLive(page);
  await page.locator(".uplot .u-over").first().dblclick();
  const end = async () => (await axisLog()).at(-1)?.[1] ?? 0;
  await expect.poll(end, { timeout: 30_000 }).toBeGreaterThan(0.98 * BACKLOG_S);
  const shown = await end();
  await expect.poll(end, { timeout: 30_000 }).toBeGreaterThan(shown + 50);
  expect((await axisLog()).at(-1)?.[0]).toBeLessThan(0.02 * shown);
});

test("a zoom into what only the server has shows its samples", async ({ page }) => {
  await openLiveStream(page, ["alpha", "beta"], [200, 800]);
  await expect.poll(() => chartSpan(page), { timeout: 30_000 }).not.toBeNull();
  const axisLog = await recordAxis(page);
  // Within that part also on an axis that has grown to twice the backlog.
  const [min, max] = await dragOverChart(page, 0.25, 0.35, axisLog);
  const samplesWithin = () =>
    page.evaluate(
      ([from, to]) => {
        const charts = (window as unknown as Record<string, any>).__debug_multi_chart_data;
        const { t, values } = charts.altitude as { t: Float64Array; values: Float64Array[] };
        return values.map((v) => v.filter((y, i) => t[i] >= from && t[i] <= to && y > 0).length);
      },
      [min, max],
    );
  expect([min > 200, max < 800]).toEqual([true, true]);
  // A tenth of an axis of 1,000 s or more, with a sample every 10 s.
  await expect
    .poll(async () => Math.min(...(await samplesWithin())), { timeout: 30_000 })
    .toBeGreaterThan(5);
  expect(await samplesWithin()).toHaveLength(2);
});

for (const ids of [["alpha"], ["alpha", "beta"]]) {
  test(`a drag between two samples shows that part of the chart of ${ids.length}`, async ({
    page,
  }) => {
    const path = join(tmpdir(), `orts-narrow-zoom-${ids.length}-${Date.now()}.csv`);
    const rows = [0, 2000].flatMap((t) =>
      ids.map((id) => `${id},${t},${6778 + t / 5},0,0,0,7.669,0,6778,0,0.9,0,0,0`),
    );
    const header = ["# mu = 398600.4418 km^3/s^2", "# epoch_jd = 2451545.0"];
    writeFileSync(path, [...header, `# satellites = ${ids.join(", ")}`, ...rows].join("\n"));
    await page.goto("/?noAutoConnect=1");
    await page.locator('input[type="file"]').setInputFiles(path);
    await expect(page.getByTestId("playback-mode")).toHaveText("Replay", { timeout: 10_000 });
    await expect.poll(() => chartSpan(page), { timeout: 30_000 }).toEqual([0, 2000]);
    // Past the last answer from DuckDB, which would redraw the chart anyway.
    await expect(page.getByText("Loading DuckDB...")).toBeHidden({ timeout: 30_000 });
    await page.waitForTimeout(1000);
    const axisLog = await recordAxis(page);

    const box = await page.locator(".uplot .u-over").first().boundingBox();
    if (!box) throw new Error("the chart has no box");
    const y = box.y + box.height / 2;
    // Both ends are nearest to the first sample.
    await page.mouse.move(box.x + box.width * 0.05, y);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width * 0.45, y, { steps: 5 });
    await page.mouse.up();
    // Past the zoom's answer from DuckDB, which has no sample in the range.
    await page.waitForTimeout(1500);
    const last = async () => (await axisLog()).at(-1);
    expect(showsRange(await last(), [100, 900])).toBe(true);
    // The samples around the range are held, so the line through it is drawn.
    expect(await chartSpan(page)).toEqual([0, 2000]);
    expect(await drawsLine(page)).toBe(true);

    await page.getByRole("button", { name: "All", exact: true }).click();
    await expect.poll(async () => showsRange(await last(), [0, 2000])).toBe(true);
  });
}
