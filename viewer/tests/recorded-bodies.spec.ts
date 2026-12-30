import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { openPanel } from "./panels.js";

/** A recording of more than satellites: the Moon by its position alone, and a
 * reference orbit, beside one satellite.
 *
 * Every entity used to be listed and charted as a satellite. What each is now
 * comes from its entity path, in the layout `orts convert` writes.
 */

const SATELLITE = "/world/sat/a";
const MOON = "/world/celestial_body/moon";
const REFERENCE = "/world/ref/a";
const MOON_X_KM = 384400;

const HEADER =
  "# entity,t[s],x[km],y[km],z[km],vx[km/s],vy[km/s],vz[km/s],a[km],e[-],i[rad],raan[rad],omega[rad],nu[rad],qw,qx,qy,qz";

function recording(): string {
  const r = 6778.137;
  const v = 7.668558;
  const times = Array.from({ length: 50 }, (_, i) => i * 10);
  const state = (t: number, radius: number) => {
    const angle = (v / r) * t;
    const [c, s] = [Math.cos(angle), Math.sin(angle)];
    return `${t},${radius * c},${radius * s},0,${-v * s},${v * c},0`;
  };
  return [
    "# orts simulation",
    "# mu = 398600.4418 km^3/s^2",
    "# epoch_jd = 2451545.0",
    "# central_body = earth",
    "# central_body_radius = 6378.137 km",
    HEADER,
    // Recorded for less time than the satellite, whose end the view opens at.
    ...times.slice(0, 5).map((t) => `${MOON},${t},${MOON_X_KM},0,0,,,,,,,,,,,,,`),
    ...times.map((t) => `${REFERENCE},${state(t, r + 10)},,,,,,,1,0,0,0`),
    ...times.map((t) => `${SATELLITE},${state(t, r)},${r},0,0,0,0,0,1,0,0,0`),
  ].join("\n");
}

test("a recorded body is a centre and no satellite", async ({ page }) => {
  const csv = path.join(os.tmpdir(), `orts-bodies-${process.pid}-${Date.now()}.csv`);
  fs.writeFileSync(csv, recording());
  try {
    await page.goto("/?noAutoConnect=1");
    await page.locator('input[type="file"]').setInputFiles(csv);

    const centre = page.getByTestId("frame-selector-select");
    await expect(centre.locator("option")).toHaveText(["Central Body", "a", "Moon"], {
      timeout: 20000,
    });

    await expect(page.getByText(/T\+8m 10\.0s/)).toBeVisible();

    // One satellite, so the charts are the single-satellite ones and are fed by
    // it alone.
    const charted = await page.evaluate(() => {
      const w = window as unknown as Record<string, unknown>;
      return {
        multi: w.__debug_is_multi_satellite,
        ids: [...(w.__debug_ingest_buffers as Map<string, unknown>).keys()],
      };
    });
    expect(charted).toEqual({ multi: false, ids: [SATELLITE] });

    // Only the satellite has a marker: the reference orbit is its trail. Both
    // carry an attitude, which is what puts a marker in this registry.
    const markers = () =>
      page.evaluate(() => {
        const registry = (window as unknown as Record<string, unknown>).__debug_sat_quat_registry as
          | Map<string, unknown>
          | undefined;
        return [...(registry?.keys() ?? [])];
      });
    await expect.poll(markers).toEqual([SATELLITE]);

    await openPanel(page, "frame");
    await centre.selectOption({ label: "Moon" });
    await expect
      .poll(() =>
        page.evaluate(() => {
          const frame = (window as unknown as Record<string, unknown>).__debug_scene_frame as
            | { originPosition: number[] | null }
            | undefined;
          return frame?.originPosition ?? null;
        }),
      )
      .toEqual([MOON_X_KM, 0, 0]);
  } finally {
    fs.unlinkSync(csv);
  }
});
