/**
 * E2E test for the `center` URL parameter, which opens the orbit view centred on
 * a satellite without a click (a kiosk display has no pointer).
 *
 * The satellite list arrives from the source after load, so the parameter waits
 * for it: these tests load a CSV after the page is up, which is the same order a
 * WebSocket source delivers in.
 */
import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

/** Equatorial circular orbit with position and velocity; the CSV satellite id is `default`. */
function generateOrbitCSV(numPoints: number, dt: number): string {
  const mu = 398600.4418;
  const r = 7378;
  const v = Math.sqrt(mu / r);
  const omega = v / r;
  const lines = [
    "# orts 2-body orbit propagation",
    `# mu = ${mu} km^3/s^2`,
    "# epoch_jd = 2451545.0",
    "# central_body = earth",
    "# central_body_radius = 6378.137 km",
  ];
  for (let i = 0; i < numPoints; i++) {
    const t = i * dt;
    const a = omega * t;
    lines.push(
      `${t},${r * Math.cos(a)},${r * Math.sin(a)},0,${-v * Math.sin(a)},${v * Math.cos(a)},0,${r},0,0,0,0,${a}`,
    );
  }
  return lines.join("\n");
}

async function loadCsv(page: Page): Promise<void> {
  const csvPath = join(tmpdir(), `orts-center-param-${Date.now()}-${Math.random()}.csv`);
  writeFileSync(csvPath, generateOrbitCSV(120, 30));
  await page.locator('input[type="file"]').setInputFiles(csvPath);
  await expect(page.locator('[data-testid="orbit-info-file"]')).toContainText("points", {
    timeout: 10000,
  });
}

const centerSelect = '[data-testid="frame-selector-select"]';

test("?center=satellite:<id> centres the orbit view on that satellite once it arrives", async ({
  page,
}) => {
  await page.goto("/?noAutoConnect=1&center=satellite:default");
  // No satellite yet: the view stays on the central body and the request stays
  // in the URL.
  await expect(page.locator(centerSelect)).toHaveValue("central_body");
  expect(new URL(page.url()).searchParams.get("center")).toBe("satellite:default");

  await loadCsv(page);

  await expect(page.locator(centerSelect)).toHaveValue("satellite:default");
  // Same orientation as choosing the satellite in the selector: the orbit frame.
  await expect(page.locator('[data-testid="frame-orientation-lvlh"]')).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(new URL(page.url()).searchParams.get("center")).toBe("satellite:default");
});

test("an unknown satellite id leaves the central body centred", async ({ page }) => {
  await page.goto("/?noAutoConnect=1&center=satellite:no-such-sat");
  await loadCsv(page);

  await expect(page.locator(centerSelect)).toHaveValue("central_body");
  // The request is kept, so a reload still asks for it if the satellite appears.
  expect(new URL(page.url()).searchParams.get("center")).toBe("satellite:no-such-sat");
});

test("changing the centre writes it to the URL", async ({ page }) => {
  await page.goto("/?noAutoConnect=1");
  await loadCsv(page);

  await page.locator(centerSelect).selectOption("satellite:default");
  await expect.poll(() => new URL(page.url()).searchParams.get("center")).toBe("satellite:default");

  await page.locator(centerSelect).selectOption("central_body");
  await expect.poll(() => new URL(page.url()).searchParams.get("center")).toBeNull();
});

test("a centre picked before the satellite arrives replaces the URL's request", async ({
  page,
}) => {
  await page.goto("/?noAutoConnect=1&center=satellite:default");
  // The reader acts first: picking an orientation is a frame choice of its own.
  await page.locator('[data-testid="frame-orientation-inertial"]').click();
  await expect.poll(() => new URL(page.url()).searchParams.get("center")).toBeNull();

  await loadCsv(page);
  await expect(page.locator(centerSelect)).toHaveValue("central_body");
});
