/**
 * E2E test: a loaded file's chart holds the file's first to last sample, and no
 * value the file does not give.
 *
 * A loaded file is charted from DuckDB, cut at the playback time, which rests
 * at the file's end.
 */

import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

test.describe.configure({ mode: "parallel" });

const ROW = "6778,0,0,0,7.669,0,6778,0,0.9,0,0,0";
const HEAD = ["# mu = 398600.4418 km^3/s^2", "# epoch_jd = 2451545.0"];

async function loadCsv(page: Page, name: string, lines: string[]): Promise<void> {
  const path = join(tmpdir(), `orts-${name}-${Date.now()}-${Math.random()}.csv`);
  writeFileSync(path, lines.join("\n"));
  await page.goto("/?noAutoConnect=1");
  await page.locator('input[type="file"]').setInputFiles(path);
  await expect(page.locator('[data-testid="playback-mode"]')).toHaveText("Replay", {
    timeout: 10_000,
  });
}

function chartTimes(page: Page): Promise<number[] | null> {
  return page.evaluate(() => {
    const data = (window as unknown as Record<string, unknown>).__debug_duckdb_chart_data as {
      t?: ArrayLike<number>;
    } | null;
    return data?.t ? Array.from(data.t) : null;
  });
}

test("the chart reaches a last sample that is off the half second", async ({ page }) => {
  const times = [0, 10, 20, 20.2];
  await loadCsv(page, "off-half-second", [...HEAD, ...times.map((t) => `${t},${ROW}`)]);
  await expect.poll(() => chartTimes(page), { timeout: 30_000 }).toEqual(times);
});

test("a file whose rows alone name its satellite is charted", async ({ page }) => {
  const header =
    "# satellite_id,t[s],x[km],y[km],z[km],vx[km/s],vy[km/s],vz[km/s],a[km],e[-],i[rad],raan[rad],omega[rad],nu[rad]";
  const times = [0, 10, 20];
  await loadCsv(page, "row-id", [...HEAD, header, ...times.map((t) => `sat-a,${t},${ROW}`)]);
  await expect.poll(() => chartTimes(page), { timeout: 30_000 }).toEqual(times);
});

// A source that recorded no velocity gives it as zero. The altitude needs only
// the position; the rest is unknown, not zero.
test("a file without velocity charts gaps for what needs it", async ({ page }) => {
  const row = "6778,0,0,0,0,0,6778,0,0.9,0,0,0";
  await loadCsv(page, "no-velocity", [...HEAD, ...[0, 10, 20].map((t) => `${t},${row}`)]);
  await expect.poll(() => chartTimes(page), { timeout: 30_000 }).toEqual([0, 10, 20]);

  const columns = await page.evaluate(() => {
    const data = (window as unknown as Record<string, unknown>).__debug_duckdb_chart_data as Record<
      string,
      ArrayLike<number>
    >;
    return ["altitude", "energy", "angular_momentum", "velocity"].map((name) =>
      Array.from(data[name], (v) => (Number.isNaN(v) ? "gap" : "value")),
    );
  });
  const gaps = ["gap", "gap", "gap"];
  expect(columns).toEqual([["value", "value", "value"], gaps, gaps, gaps]);
});

/** Pixels a chart's canvas draws in colour: the line, as axes and labels are grey. */
function linePixels(page: Page, title: string): Promise<number> {
  return page.evaluate((wanted) => {
    const chart = Array.from(document.querySelectorAll(".uplot")).find(
      (el) => el.querySelector(".u-title")?.textContent === wanted,
    );
    const canvas = chart?.querySelector("canvas");
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return 0;
    const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
    let count = 0;
    for (let i = 0; i < data.length; i += 4) {
      const rgb = [data[i], data[i + 1], data[i + 2]];
      if (data[i + 3] > 200 && Math.max(...rgb) - Math.min(...rgb) > 60) count++;
    }
    return count;
  }, title);
}

test("rows without velocity at the start of a file leave the later ones charted", async ({
  page,
}) => {
  const noVelocity = "6778,0,0,0,0,0,6778,0,0.9,0,0,0";
  const rows = [0, 10, 20, 30, 40, 50].map((t) => `${t},${t < 20 ? noVelocity : ROW}`);
  await loadCsv(page, "late-velocity", [...HEAD, ...rows]);
  for (const title of ["Specific Orbital Energy", "Angular Momentum", "Velocity"]) {
    await expect.poll(() => linePixels(page, title), { timeout: 30_000 }).toBeGreaterThan(50);
  }
});
