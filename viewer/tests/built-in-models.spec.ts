/**
 * E2E for what a satellite is drawn with: the model its name selects, the one the
 * URL gives, and the one picked in the panel, with the credit of a built-in model
 * on screen while it is drawn.
 */
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";
import { openPanel } from "./panels.js";

/** One triangle, served in place of the models (see orbit-viewer-public.spec.ts). */
const STAND_IN_MODEL = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  "../fixtures/test-spacecraft.gltf",
);
const ISS_MODEL = "https://assets.science.nasa.gov/**/ISS_stationary.glb";

/** `sat` is named like the ISS, and `other` only contains its letters. */
const SATELLITES = [
  { id: "sat", name: "ISS (ZARYA)", radius: 6778 },
  { id: "other", name: "MISSION", radius: 7178 },
];

function state(id: string, radius: number, t: number) {
  const a = t * 0.0011;
  return {
    type: "state",
    entity_path: id,
    t,
    position: [radius * Math.cos(a), radius * Math.sin(a), 0],
    velocity: [-7.6 * Math.sin(a), 7.6 * Math.cos(a), 0],
    semi_major_axis: radius,
    eccentricity: 0,
    inclination: 0,
    raan: 0,
    argument_of_periapsis: 0,
    true_anomaly: a,
    altitude: radius - 6378.137,
    specific_energy: -398600.4418 / (2 * radius),
    angular_momentum: radius * 7.6,
    velocity_mag: 7.6,
    attitude: {
      quaternion_wxyz: [1, 0, 0, 0],
      angular_velocity_body: [0, 0, 0],
      source: "propagated",
    },
  };
}

async function open(page: Page, query = ""): Promise<void> {
  await page.routeWebSocket(/\/ws$/, (ws) => {
    ws.send(
      JSON.stringify({
        type: "info",
        mu: 398600.4418,
        dt: 10,
        output_interval: 10,
        stream_interval: 10,
        central_body: "earth",
        central_body_radius: 6378.137,
        epoch_jd: null,
        satellites: SATELLITES.map(({ id, name, radius }) => ({
          id,
          name,
          altitude: radius - 6378,
          period: 5554,
        })),
      }),
    );
    ws.send(JSON.stringify({ type: "history", states: [] }));
    for (let t = 0; t <= 200; t += 10) {
      for (const { id, radius } of SATELLITES) ws.send(JSON.stringify(state(id, radius, t)));
    }
  });
  await page.goto(`/${query}`);
}

function visualOf(page: Page, id: string): Promise<string | undefined> {
  return page.evaluate(
    (sat) =>
      (
        window as unknown as { __debug_spacecraft_visual?: Map<string, string> }
      ).__debug_spacecraft_visual?.get(sat),
    id,
  );
}

async function openModels(page: Page): Promise<void> {
  await openPanel(page, "display");
  await page.getByTestId("model-selector").locator("summary").click();
}

test.beforeEach(async ({ page }) => {
  await page.route(ISS_MODEL, (route) =>
    route.fulfill({
      path: STAND_IN_MODEL,
      contentType: "model/gltf+json",
      headers: { "Access-Control-Allow-Origin": "*" },
    }),
  );
});

test("a satellite's model can be picked, and the ones drawn are credited", async ({ page }) => {
  await open(page);
  const credits = page.getByTestId("model-credits");

  await expect.poll(() => visualOf(page, "sat")).toBe("model");
  await expect.poll(() => visualOf(page, "other")).toBe("marker");
  await expect(credits).toHaveText("3D model: ISS (NASA VTAD)");
  await expect(credits.getByRole("link")).toHaveAttribute(
    "href",
    "https://science.nasa.gov/resource/international-space-station-3d-model/",
  );

  await openModels(page);
  const sat = page.getByTestId("model-select-sat");
  const other = page.getByTestId("model-select-other");
  await expect(sat.locator("option").first()).toHaveText("Auto (ISS)");
  await expect(other.locator("option").first()).toHaveText("Auto (marker)");

  await other.selectOption("iss");
  await expect.poll(() => visualOf(page, "other")).toBe("model");
  // One of the two that share the model leaves; the credit stays for the other.
  await sat.selectOption("marker");
  await expect.poll(() => visualOf(page, "sat")).toBe("marker");
  await expect(credits).toHaveText("3D model: ISS (NASA VTAD)");
  await other.selectOption("marker");
  await expect(credits).toHaveCount(0);

  await sat.selectOption("__auto__");
  await expect.poll(() => visualOf(page, "sat")).toBe("model");
  await expect(credits).toBeVisible();
});

test("a pick holds in the attitude view, which credits its own model", async ({ page }) => {
  await open(page);
  await expect(page.getByTestId("model-credits")).toBeVisible();
  await page.getByTestId("view-attitude").click();
  await expect(page.getByTestId("model-credits")).toBeVisible();

  await openModels(page);
  await expect(page.getByTestId("model-select-other")).toHaveCount(0);
  await page.getByTestId("model-select-sat").selectOption("marker");
  await expect(page.getByTestId("model-credits")).toHaveCount(0);
  await expect.poll(() => visualOf(page, "sat")).toBe("marker");

  await page.getByTestId("view-orbit").click();
  await expect(page.getByTestId("model-select-sat")).toHaveValue("marker");
  await expect.poll(() => visualOf(page, "sat")).toBe("marker");
  await expect(page.getByTestId("model-credits")).toHaveCount(0);
});

test("a pick replaces the URL's model, and Auto returns to it", async ({ page }) => {
  await page.route("http://models.example.test/own.glb", (route) =>
    route.fulfill({
      path: STAND_IN_MODEL,
      contentType: "model/gltf+json",
      headers: { "Access-Control-Allow-Origin": "*" },
    }),
  );
  await open(
    page,
    "?satModel=http://models.example.test/own.glb&satModelNativeSpan=1&satModelFor=other",
  );
  await expect.poll(() => visualOf(page, "other")).toBe("model");
  await openModels(page);
  const other = page.getByTestId("model-select-other");
  await expect(other.locator("option").first()).toHaveText("Auto (from URL)");
  await other.selectOption("marker");
  await expect.poll(() => visualOf(page, "other")).toBe("marker");
  await other.selectOption("__auto__");
  await expect.poll(() => visualOf(page, "other")).toBe("model");
});

test("satModel takes a built-in model by name", async ({ page }) => {
  await open(page, "?satModel=iss&satModelFor=other");
  await expect.poll(() => visualOf(page, "other")).toBe("model");
  await openModels(page);
  await expect(page.getByTestId("model-select-other").locator("option").first()).toHaveText(
    "Auto (ISS)",
  );
});

test("a built-in model that cannot be loaded is not credited, and the panel says so", async ({
  page,
}) => {
  await page.route(ISS_MODEL, (route) => route.fulfill({ status: 404, body: "" }));
  await open(page);
  await expect.poll(() => visualOf(page, "sat"), { timeout: 20000 }).toBe("marker");
  await expect(page.getByTestId("model-credits")).toHaveCount(0);
  await openModels(page);
  await expect(page.getByTestId("model-failed-sat")).toBeVisible();
  await expect(page.getByTestId("model-failed-other")).toHaveCount(0);
  await page.getByTestId("model-select-sat").selectOption("marker");
  await expect(page.getByTestId("model-failed-sat")).toHaveCount(0);
});

test("the embeddable viewers credit the model they draw", async ({ page }) => {
  await page.goto("/fixtures/orbit-viewer.html?sats=0:7000,0,0&name=ISS&att=1,0,0,0");
  await expect(page.getByTestId("model-credits")).toHaveText("3D model: ISS (NASA VTAD)");
  await page.goto("/fixtures/attitude-viewer.html?attitude=1,0,0,0&name=ISS");
  await expect(page.getByTestId("model-credits")).toHaveText("3D model: ISS (NASA VTAD)");
});
