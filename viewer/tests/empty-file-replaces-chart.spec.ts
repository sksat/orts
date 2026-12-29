/**
 * E2E test: a file with no points replaces the chart of the file before it.
 *
 * The single-satellite chart worker, and the DuckDB table in it, outlive a
 * source switch. A loaded file is charted from that table, so a file that
 * brings no points (an empty `.rrd` decodes to none) has to empty it, or the
 * previous file's rows stay on the chart.
 */

import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

function chartSpan(page: Page): Promise<number[] | null> {
  return page.evaluate(() => {
    const data = (window as unknown as Record<string, unknown>).__debug_chart_data as {
      t?: ArrayLike<number>;
    } | null;
    if (!data?.t || data.t.length === 0) return null;
    return [data.t[0], data.t[data.t.length - 1]];
  });
}

/** Write a CSV of 50 points per satellite; the ids go in the file when given. */
function writeCsv(name: string, ids: string[] = []): string {
  const lines = ["# mu = 398600.4418 km^3/s^2", "# epoch_jd = 2451545.0"];
  if (ids.length > 0) lines.push(`# satellites = ${ids.join(", ")}`);
  for (let i = 0; i < 50; i++) {
    const row = `${i * 10},6778,0,0,0,7.669,0,6778,0,0.9,0,0,0`;
    if (ids.length === 0) lines.push(row);
    for (const id of ids) lines.push(`${id},${row}`);
  }
  const path = join(tmpdir(), `orts-${name}-${Date.now()}.csv`);
  writeFileSync(path, lines.join("\n"));
  return path;
}

function writeEmptyRrd(): string {
  const path = join(tmpdir(), `orts-empty-${Date.now()}.rrd`);
  writeFileSync(path, "");
  return path;
}

test("a file with no points replaces the chart of the file before it", async ({ page }) => {
  const csvPath = writeCsv("before-empty");
  const emptyRrd = writeEmptyRrd();

  await page.goto("/?noAutoConnect=1");
  const fileInput = page.locator('input[type="file"]');
  const info = page.locator('[data-testid="orbit-info-file"]');

  await fileInput.setInputFiles(csvPath);
  await expect(info).toContainText("50 points", { timeout: 10_000 });
  await expect.poll(() => chartSpan(page), { timeout: 30_000 }).toEqual([0, 490]);

  await fileInput.setInputFiles(emptyRrd);
  await expect(info).toContainText("0 points", { timeout: 10_000 });
  await expect.poll(() => chartSpan(page), { timeout: 30_000 }).toBeNull();
});

// The multi-satellite file in between ends the first single-satellite Worker.
// The one that replaces it has sent no rows, so it does not send an empty
// result for the empty file either.
test("a file with no points shows no chart from before a multi-satellite file", async ({
  page,
}) => {
  const fileInput = page.locator('input[type="file"]');
  const info = page.locator('[data-testid="orbit-info-file"]');

  await page.goto("/?noAutoConnect=1");
  await fileInput.setInputFiles(writeCsv("single"));
  await expect.poll(() => chartSpan(page), { timeout: 30_000 }).toEqual([0, 490]);

  await fileInput.setInputFiles(writeCsv("fleet", ["a", "b"]));
  await expect(info).toContainText("100 points", { timeout: 10_000 });
  await page.waitForFunction(
    () => (window as unknown as Record<string, unknown>).__debug_is_multi_satellite === true,
  );

  await fileInput.setInputFiles(writeEmptyRrd());
  await expect(info).toContainText("0 points", { timeout: 10_000 });
  await expect(info).not.toContainText("100 points");
  await expect.poll(() => chartSpan(page), { timeout: 10_000 }).toBeNull();
  await expect(page.getByText("Loading DuckDB...")).toHaveCount(0, { timeout: 30_000 });
});
