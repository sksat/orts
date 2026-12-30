/**
 * E2E test for the central body shown before a source says which one it has:
 * the `body` URL parameter and the Body choice in the frame panel. A source's
 * own central body replaces either.
 */
import { writeFileSync } from "node:fs";
import { expect, type Page, test } from "@playwright/test";
import { openPanel } from "./panels.js";

const bodySelect = '[data-testid="central-body-select"]';

/** The day texture of `body` being fetched, which only a scene that draws the body does. */
const textureOf = (page: Page, body: string) =>
  page.waitForRequest((request) => new RegExp(`/textures/${body}[^/]*\\.jpg`).test(request.url()));

/** One circular orbit's worth of CSV about the Earth. */
function earthOrbitCsv(): string {
  const mu = 398600.4418;
  const r = 7378;
  const v = Math.sqrt(mu / r);
  const lines = [
    "# orts 2-body orbit propagation",
    `# mu = ${mu} km^3/s^2`,
    "# epoch_jd = 2451545.0",
    "# central_body = earth",
    "# central_body_radius = 6378.137 km",
  ];
  for (let i = 0; i < 60; i++) {
    const t = i * 30;
    const a = (v / r) * t;
    const [c, s] = [Math.cos(a), Math.sin(a)];
    lines.push(`${t},${r * c},${r * s},0,${-v * s},${v * c},0,${r},0,0,0,0,${a}`);
  }
  return lines.join("\n");
}

test("?body=moon opens the viewer on the Moon", async ({ page }) => {
  const moon = textureOf(page, "moon");
  await page.goto("/?noAutoConnect=1&body=moon");
  await moon;
  await openPanel(page, "frame");
  await expect(page.locator(bodySelect)).toHaveValue("moon");
});

test("the frame panel changes the body and keeps it in the URL", async ({ page }) => {
  const earth = textureOf(page, "earth");
  await page.goto("/?noAutoConnect=1");
  await earth;
  await openPanel(page, "frame");
  await expect(page.locator(bodySelect)).toHaveValue("earth");
  await expect(page.locator(`${bodySelect} option`)).toHaveText(["Earth", "Moon", "Sun", "Mars"]);

  const mars = textureOf(page, "mars");
  await page.locator(bodySelect).selectOption("mars");
  await mars;
  await expect(page).toHaveURL(/[?&]body=mars(&|$)/);

  const reloaded = textureOf(page, "mars");
  await page.reload();
  await reloaded;

  await openPanel(page, "frame");
  await page.locator(bodySelect).selectOption("earth");
  await expect(page).not.toHaveURL(/body=/);
});

test("a file's central body replaces the chosen one", async ({ page }, testInfo) => {
  await page.goto("/?noAutoConnect=1&body=moon");
  await openPanel(page, "frame");
  await expect(page.locator(bodySelect)).toHaveValue("moon");

  const csv = testInfo.outputPath("earth-orbit.csv");
  writeFileSync(csv, earthOrbitCsv());
  const earth = textureOf(page, "earth");
  await page.locator('input[type="file"]').setInputFiles(csv);
  await earth;
  // The body is the recording's now, so there is nothing to choose.
  await openPanel(page, "frame");
  await expect(page.locator(bodySelect)).toHaveCount(0);
});

test("the chosen body is back once the file's data is gone", async ({ page }, testInfo) => {
  await page.routeWebSocket(/\/ws$/, (ws) => {
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
  });
  await page.goto("/?noAutoConnect=1&body=moon");
  const csv = testInfo.outputPath("earth-orbit.csv");
  writeFileSync(csv, earthOrbitCsv());
  await page.locator('input[type="file"]').setInputFiles(csv);
  const frame = page.locator('[data-testid="panel-frame-btn"]');
  await expect(frame).toContainText("Earth");

  await page.locator('[data-testid="ws-connect-btn"]').click();
  await expect(page.locator('[data-testid="ws-status-text"]')).toHaveText("Connected (Idle)");
  await expect(frame).toContainText("Moon");
  await openPanel(page, "frame");
  await expect(page.locator(bodySelect)).toHaveValue("moon");
});

test("an unknown body warns and shows the Earth", async ({ page }) => {
  const warnings: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "warning") warnings.push(message.text());
  });
  const earth = textureOf(page, "earth");
  await page.goto("/?noAutoConnect=1&body=pluto");
  await earth;
  await openPanel(page, "frame");
  await expect(page.locator(bodySelect)).toHaveValue("earth");
  expect(warnings.some((text) => text.includes('unknown central body "pluto"'))).toBe(true);
});
