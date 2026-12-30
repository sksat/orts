/**
 * E2E test for opening a recording of a run with mechanisms: it shows the joints as
 * following the run does.
 *
 * The recording is committed: flight software deploys the paddles, and its WASM is not
 * built where these tests run. It was written in `plugin-sdk/examples/sap-deploy` by
 * `orts run --config orts.toml --output sap-deploy.rrd`.
 */
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { DEPLOYABLE_MODEL, paddleAngles } from "./paddle.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ORTS = process.env.ORTS_BINARY ?? path.resolve(__dirname, "../../target/debug/orts");
const RECORDING = path.join(__dirname, "../fixtures/sap-deploy.rrd");
const MODEL_URL = "http://models.example.test/spacecraft.glb";
const SAT = "/world/sat/sap-deploy-demo";

for (const format of ["rrd", "csv"]) {
  test(`a recording shows how each paddle ended: ${format}`, async ({ page }) => {
    let file: string | { name: string; mimeType: string; buffer: Buffer } = RECORDING;
    if (format === "csv") {
      const buffer = execFileSync(ORTS, ["convert", RECORDING, "--format", "csv"]);
      file = { name: "sap-deploy.csv", mimeType: "text/csv", buffer };
    }
    await page.route(MODEL_URL, (route) =>
      route.fulfill({
        path: DEPLOYABLE_MODEL,
        contentType: "model/gltf+json",
        headers: { "Access-Control-Allow-Origin": "*" },
      }),
    );
    // The clip of the model runs from 0 to 90 deg, here with the hinge that gets stuck.
    await page.goto(
      `/?noAutoConnect=1&center=satellite:${encodeURIComponent(SAT)}` +
        `&satModel=${encodeURIComponent(MODEL_URL)}&satModelNativeSpan=1` +
        "&satModelJoint=Deploy,sap_my_hinge,0,90",
    );
    await page.locator('input[type="file"]').setInputFiles(file);

    // The run is 300 s long. The paddles are released at 137 s.
    const slider = page.getByTestId("time-slider");
    await expect(slider).toBeEnabled({ timeout: 60000 });
    // Read off the last frame drawn, and one can take seconds without a GPU.
    const drawn = { timeout: 20000 };
    const paddle = async () => (await paddleAngles(page, SAT))[0] ?? Number.NaN;
    await slider.fill("1000");
    await expect(page.getByTestId("joint-sap_py_hinge")).toHaveText("sap_py_hinge90.0°");
    await expect(page.getByTestId("joint-sap_my_hinge")).toHaveText("sap_my_hinge35.0°");
    await expect(page.getByTestId("mechanism-sap_my")).toHaveText("⚠ sap_myFailed");
    await expect(page.getByTestId("mechanism-sap_py")).toHaveCount(0);
    await expect.poll(paddle, drawn).toBeCloseTo(35, 3);

    await slider.fill("300");
    await expect(page.getByTestId("joint-sap_py_hinge")).toHaveText("sap_py_hinge0.0°");
    await expect(page.getByTestId("joint-sap_my_hinge")).toHaveText("sap_my_hinge0.0°");
    await expect(page.getByTestId("mechanism-sap_my")).toHaveCount(0);
    await expect.poll(paddle, drawn).toBeCloseTo(0, 3);
  });
}

test("a failure is listed without the angle of any joint", async ({ page }) => {
  const rows = [0, 100].map((t) => `/world/sat/a,${t},7000,0,0,0,7.5,0,1.0`);
  const csv = [
    "# entity,t[s],x[km],y[km],z[km],vx[km/s],vy[km/s],vz[km/s],mechanism.latch.faulted",
    ...rows,
  ].join("\n");
  await page.goto(`/?noAutoConnect=1&center=satellite:${encodeURIComponent("/world/sat/a")}`);
  await page
    .locator('input[type="file"]')
    .setInputFiles({ name: "latch.csv", mimeType: "text/csv", buffer: Buffer.from(csv) });
  await expect(page.getByTestId("joints")).toHaveText("⚠ latchFailed", { timeout: 60000 });
});
