/**
 * E2E test for the `satModel` URL parameters, which draw a satellite with a model
 * kept outside this repository — served from another origin, as on a bench where
 * the asset sits on its own static server.
 */
import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";
import { openPanel } from "./panels.js";

/** One triangle, served in place of the remote model (see orbit-viewer-public.spec.ts). */
const STAND_IN_MODEL = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  "../fixtures/test-spacecraft.gltf",
);

/** A host other than the viewer's: nothing may assume the model is same-origin. */
const MODEL_URL = "http://models.example.test/spacecraft.glb";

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
  const csvPath = path.join(tmpdir(), `orts-sat-model-${Date.now()}-${Math.random()}.csv`);
  writeFileSync(csvPath, generateOrbitCSV(120, 30));
  await page.locator('input[type="file"]').setInputFiles(csvPath);
  await expect(page.locator('[data-testid="orbit-info-file"]')).toContainText("points", {
    timeout: 10000,
  });
}

/** Which visual the CSV's satellite (`default`) selected. */
async function visualOf(page: Page): Promise<string | null> {
  return await page.evaluate(
    () =>
      (
        window as unknown as { __debug_spacecraft_visual?: Map<string, string> }
      ).__debug_spacecraft_visual?.get("default") ?? null,
  );
}

/** Whether the stand-in model's mesh is in the scene, found from the centred satellite's arrows. */
async function modelInScene(page: Page): Promise<boolean> {
  return await page.evaluate(() => {
    const w = window as unknown as {
      __debug_direction_vector_registry?: Map<
        string,
        () => { origin: { parent: unknown } | null }[]
      >;
    };
    const start = w.__debug_direction_vector_registry?.get("default")?.()?.[0]?.origin;
    if (start == null) return false;
    type Node = { name?: string; parent: Node | null; children: Node[] };
    let root = start as unknown as Node;
    while (root.parent != null) root = root.parent;
    const walk = (node: Node): boolean =>
      node.name === "test-spacecraft" || node.children.some(walk);
    return walk(root);
  });
}

const query = (extra: string) =>
  `/?noAutoConnect=1&center=satellite:default&satModel=${encodeURIComponent(MODEL_URL)}${extra}`;

test("satModel loads a model from another origin and draws it for the satellite", async ({
  page,
}) => {
  let fetched = 0;
  await page.route(MODEL_URL, (route) => {
    fetched++;
    return route.fulfill({
      path: STAND_IN_MODEL,
      contentType: "model/gltf+json",
      headers: { "Access-Control-Allow-Origin": "*" },
    });
  });

  await page.goto(query("&satModelNativeSpan=1&satModelRotation=90,0,0"));
  await loadCsv(page);

  await expect.poll(() => visualOf(page)).toBe("model");
  await expect.poll(() => modelInScene(page), { timeout: 20000 }).toBe(true);
  expect(fetched).toBeGreaterThan(0);
});

test("a model that cannot be loaded falls back to the marker, reported once", async ({ page }) => {
  await page.route(MODEL_URL, (route) => route.fulfill({ status: 404, body: "not found" }));
  const warnings: string[] = [];
  page.on("console", (msg) => {
    if (msg.type() === "warning" && msg.text().includes("[SatelliteModel] could not load")) {
      warnings.push(msg.text());
    }
  });

  await page.goto(query("&satModelNativeSpan=1"));
  await loadCsv(page);

  await expect.poll(() => visualOf(page), { timeout: 20000 }).toBe("marker");
  // Leaving and re-entering the satellite centre remounts it; the failure is
  // remembered rather than retried and reported again.
  const select = page.locator('[data-testid="frame-selector-select"]');
  await openPanel(page, "frame");
  await select.selectOption("central_body");
  await select.selectOption("satellite:default");
  await expect.poll(() => visualOf(page)).toBe("marker");
  expect(warnings).toHaveLength(1);
});

test("satModel without a native span is ignored, leaving the marker", async ({ page }) => {
  let fetched = 0;
  await page.route(MODEL_URL, (route) => {
    fetched++;
    return route.fulfill({ status: 404 });
  });

  await page.goto(query("&satModelScale=0.00002"));
  await loadCsv(page);

  await expect.poll(() => visualOf(page)).toBe("marker");
  expect(fetched).toBe(0);
});
