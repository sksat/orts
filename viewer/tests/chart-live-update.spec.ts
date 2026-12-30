/**
 * E2E test: a chart takes new data without being built again, so what the user
 * is doing with it, or has set on it, outlasts the next sample.
 */

import { expect, test } from "@playwright/test";
import { chartSpan, openLiveStream, recordAxis, showsRange } from "./liveStream.js";

test.describe.configure({ mode: "parallel" });

test("a live chart keeps its time axis still while it is dragged over", async ({ page }) => {
  await openLiveStream(page);
  await expect.poll(() => chartSpan(page), { timeout: 30_000 }).not.toBeNull();
  const axisLog = await recordAxis(page);
  await expect.poll(async () => (await axisLog()).length, { timeout: 30_000 }).toBeGreaterThan(1);

  const box = await page.locator(".uplot .u-over").first().boundingBox();
  if (!box) throw new Error("the chart has no box");
  const y = box.y + box.height / 2;
  await page.mouse.move(box.x + box.width * 0.25, y);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.75, y, { steps: 4 });
  const start = (await axisLog()).length;
  const pressed = await chartSpan(page);
  if (!pressed) throw new Error("the chart holds no sample");
  // Long enough for the data to outgrow the axis visibly.
  await expect
    .poll(async () => (await chartSpan(page))?.[1], { timeout: 30_000 })
    .toBeGreaterThan(pressed[1] * 1.2);
  const dragged = (await axisLog()).slice(start);
  await page.mouse.up();

  expect(dragged.length).toBeGreaterThan(2);
  expect(dragged.filter((axis) => !showsRange(axis, dragged[0]))).toEqual([]);
  const [min, max] = dragged[0];
  const selected: [number, number] = [min + 0.25 * (max - min), min + 0.75 * (max - min)];
  await expect
    .poll(async () => showsRange((await axisLog()).at(-1), selected), { timeout: 30_000 })
    .toBe(true);
});

test("a drag released in the frame that draws new data still zooms", async ({ page }) => {
  await openLiveStream(page);
  await expect.poll(() => chartSpan(page), { timeout: 30_000 }).not.toBeNull();
  const axisLog = await recordAxis(page);
  const box = await page.locator(".uplot .u-over").first().boundingBox();
  if (!box) throw new Error("the chart has no box");
  const y = box.y + box.height / 2;
  await page.mouse.move(box.x + box.width * 0.25, y);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.75, y, { steps: 4 });
  // The viewer publishes what it has just given to the charts here.
  await page.evaluate(() => {
    const w = window as unknown as Record<string, unknown>;
    let shown = w.__debug_chart_data;
    let isReleased = false;
    Object.defineProperty(w, "__debug_chart_data", {
      get: () => shown,
      set: (next) => {
        // Also set to what it was, on an answer from DuckDB.
        const isDrawn = next !== shown;
        shown = next;
        if (isReleased || !isDrawn) return;
        isReleased = true;
        document.dispatchEvent(new MouseEvent("mouseup", { button: 0, bubbles: true }));
      },
    });
  });
  // Past the samples that would have the chart show all its data again.
  await page.waitForTimeout(1000);
  await expect
    .poll(async () => (await axisLog()).at(-1)?.[0], { timeout: 30_000 })
    .toBeGreaterThan(100);
  await page.mouse.up();
});

test("a drag during which the window loses focus selects nothing", async ({ page }) => {
  await openLiveStream(page);
  await expect.poll(() => chartSpan(page), { timeout: 30_000 }).not.toBeNull();
  const axisLog = await recordAxis(page);
  const box = await page.locator(".uplot .u-over").first().boundingBox();
  if (!box) throw new Error("the chart has no box");
  const y = box.y + box.height / 2;
  await page.mouse.move(box.x + box.width * 0.25, y);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.5, y);
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  const before = (await chartSpan(page))?.[1] ?? 0;
  await page.mouse.move(box.x + box.width * 0.75, y);
  await expect(page.locator(".uplot .u-select").first()).toHaveCSS("width", "0px");

  // The axis follows the stream again.
  await expect
    .poll(async () => (await axisLog()).at(-1)?.[1], { timeout: 30_000 })
    .toBeGreaterThan(before + 50);
  expect((await axisLog()).at(-1)?.[0]).toBeLessThan(10);
});

test("a series hidden from the legend stays hidden as data arrives", async ({ page }) => {
  await openLiveStream(page, ["alpha", "beta"]);
  const legend = page.locator(".uplot").first().locator(".u-legend .u-series");
  const alpha = legend.filter({ hasText: "alpha" });
  const beta = legend.filter({ hasText: "beta" });
  await expect(beta).toBeVisible({ timeout: 30_000 });

  // A click isolates the series.
  await alpha.locator("th").click();
  await expect(beta).toHaveClass(/u-off/);
  const latest = () =>
    page.evaluate(() => {
      const charts = (window as unknown as Record<string, Record<string, { t: number[] }> | null>)
        .__debug_multi_chart_data;
      return charts?.altitude?.t.at(-1) ?? 0;
    });
  const before = await latest();
  await expect.poll(latest, { timeout: 30_000 }).toBeGreaterThan(before);
  await expect(beta).toHaveClass(/u-off/);
  await expect(alpha).not.toHaveClass(/u-off/);
});
