import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { drawnArrows, drawnPanels, forceToggle } from "./forces.js";
import { openPanel } from "./panels.js";

/** Opening what `orts run` wrote draws the forces on the satellite, as following
 * the run does.
 *
 * The orbit is equatorial, where the air turns with the Earth along the orbit: drag
 * is exactly against the velocity, which starts along +Y.
 */

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ORTS = process.env.ORTS_BINARY ?? path.resolve(__dirname, "../../target/debug/orts");
const SAT = "/world/sat/plate";

const CONFIG = `
record_panel_forces = false
body = "earth"
epoch = "2024-03-20T12:00:00Z"
dt = 1.0
output_interval = 10.0
duration = 100.0

[[satellites]]
id = "plate"
orbit = { type = "circular", altitude = 300 }
attitude = { inertia_diag = [10, 10, 10], mass = 50 }

[[satellites.panels]]
half_extent = [0.5, 1.0]
in_plane_x = [1, 0, 0]
normal = [0, 1, 0]
cd = 2.2
two_sided = true
`;

for (const format of ["rrd", "csv"]) {
  test(`a recording draws the drag and the panels: ${format}`, async ({ page }, testInfo) => {
    const config = testInfo.outputPath("orts.toml");
    writeFileSync(config, CONFIG);
    const csv = testInfo.outputPath("plate.csv");
    execFileSync(ORTS, ["run", "--config", config, "--format", "csv", "--output", csv]);
    let file = csv;
    if (format === "rrd") {
      file = testInfo.outputPath("plate.rrd");
      execFileSync(ORTS, ["run", "--config", config, "--output", file]);
    }

    await page.goto("/?noAutoConnect=1");
    await page.locator('input[type="file"]').setInputFiles(file);
    const slider = page.getByTestId("time-slider");
    await expect(slider).toBeEnabled({ timeout: 60000 });
    await slider.fill("0");
    await page.getByTestId("view-attitude").click();
    await openPanel(page, "display");
    await forceToggle(page, "drag").click();

    const direction = async () => {
      const { drag } = await drawnArrows(page, SAT);
      if (!drag) return null;
      const [tail, tip] = drag;
      const along = tip.map((c, i) => c - tail[i]);
      return along.map((c) => Math.round((c / Math.hypot(...along)) * 100) / 100 + 0);
    };
    await expect.poll(direction).toEqual([0, -1, 0]);
    // The two sides of the plate are drawn once, 1 m by 2 m in a view 2 m across.
    await expect
      .poll(() => drawnPanels(page, SAT))
      .toEqual([
        [
          [-0.25, 0, -0.5],
          [0.25, 0, 0.5],
        ],
      ]);

    const lines = readFileSync(csv, "utf8").split("\n");
    const header = lines.find((line) => line.startsWith("# entity,"))?.split(",") ?? [];
    const first = lines.find((line) => line.startsWith(`${SAT},`))?.split(",") ?? [];
    const newtons = -Number(first[header.indexOf("panel_drag.force_body_y_N")]);
    expect(newtons).toBeGreaterThan(1e-3);
    await expect(page.getByTestId("force-readout-drag")).toContainText(
      `Drag${(newtons * 1e3).toPrecision(3)} mN`,
    );
    await expect(forceToggle(page, "srp")).toHaveAttribute("aria-disabled", "false");
    // How it is spread over the panels was not recorded, and the viewer says so.
    expect(Object.keys(await drawnArrows(page, SAT))).toEqual(["drag"]);
    await expect(page.getByTestId("panel-forces-missing")).toBeVisible();
  });

  test(`a recording that keeps the force on each panel draws it: ${format}`, async ({
    page,
  }, testInfo) => {
    const config = testInfo.outputPath("orts.toml");
    writeFileSync(
      config,
      CONFIG.replace("record_panel_forces = false", "record_panel_forces = true"),
    );
    const file = testInfo.outputPath(`plate.${format}`);
    execFileSync(ORTS, ["run", "--config", config, "--format", format, "--output", file]);

    await page.goto("/?noAutoConnect=1");
    await page.locator('input[type="file"]').setInputFiles(file);
    const slider = page.getByTestId("time-slider");
    await expect(slider).toBeEnabled({ timeout: 60000 });
    await slider.fill("0");
    await page.getByTestId("view-attitude").click();
    await openPanel(page, "display");
    await forceToggle(page, "drag").click();
    // The front of the plate, which the spacecraft moves towards, takes all of it: the
    // arrow comes from ahead and ends at its middle.
    await expect
      .poll(async () => Object.keys(await drawnArrows(page, SAT)).sort())
      .toEqual(["drag", "drag:0"]);
    const arrows = await drawnArrows(page, SAT);
    const [tail, tip] = arrows["drag:0"];
    expect(tip.map((c) => Math.round(c * 100) / 100 + 0)).toEqual([0, 0, 0]);
    expect(tail[1]).toBeCloseTo(arrows.drag[0][1] - arrows.drag[1][1], 2);
    await expect(page.getByTestId("panel-forces-missing")).toHaveCount(0);
  });
}
