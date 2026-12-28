/**
 * E2E test for the `center`, `frame` and `cameraFrom` URL parameters, which open
 * the orbit view centred on a satellite, in the orientation and from the side
 * asked for, without a click (a kiosk display has no pointer).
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

test("?frame=eci opens the satellite centre in inertial axes and is written back", async ({
  page,
}) => {
  await page.goto("/?noAutoConnect=1&center=satellite:default&frame=eci");
  // Kept in the URL while the satellite has not arrived.
  expect(new URL(page.url()).searchParams.get("frame")).toBe("eci");

  await loadCsv(page);
  await expect(page.locator(centerSelect)).toHaveValue("satellite:default");
  await expect(page.locator('[data-testid="frame-orientation-inertial"]')).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (window as unknown as { __debug_scene_frame?: { lvlhActive: boolean } })
            .__debug_scene_frame?.lvlhActive,
      ),
    )
    .toBe(false);

  // The orbit frame is the default, and is written as no parameter.
  await page.locator('[data-testid="frame-orientation-lvlh"]').click();
  await expect.poll(() => new URL(page.url()).searchParams.get("frame")).toBeNull();
  await page.locator('[data-testid="frame-orientation-inertial"]').click();
  await expect.poll(() => new URL(page.url()).searchParams.get("frame")).toBe("eci");
});

test("?cameraFrom=sun starts the camera on the Sun side of the centred satellite", async ({
  page,
}) => {
  await page.goto("/?noAutoConnect=1&center=satellite:default&frame=eci&cameraFrom=sun");
  await loadCsv(page);
  await expect(page.locator(centerSelect)).toHaveValue("satellite:default");

  // The Sun at the CSV's epoch, J2000.0, from the low-precision solar
  // coordinates (Astronomical Almanac): ecliptic longitude 280.46° + 1.915°·sin g
  // with mean anomaly g = 357.53°, obliquity 23.439°. Rotated into the
  // equatorial frame, which the satellite-centred ECI view draws in. The hour of
  // sim time the CSV spans moves it by under 0.05°.
  const deg = Math.PI / 180;
  const lambda = (280.46 + 1.915 * Math.sin(357.53 * deg)) * deg;
  const eps = 23.439 * deg;
  const sun = [
    Math.cos(lambda),
    Math.sin(lambda) * Math.cos(eps),
    Math.sin(lambda) * Math.sin(eps),
  ];

  const cameraDirection = () =>
    page.evaluate(() => {
      const view = (
        window as unknown as {
          __debug_get_camera_view?: () => { position: [number, number, number] } | null;
        }
      ).__debug_get_camera_view?.();
      if (!view) return null;
      const [x, y, z] = view.position;
      const len = Math.hypot(x, y, z);
      return [x / len, y / len, z / len];
    });
  await expect
    .poll(
      async () => {
        const dir = await cameraDirection();
        return dir == null ? -1 : dir[0] * sun[0] + dir[1] * sun[1] + dir[2] * sun[2];
      },
      { timeout: 15000 },
    )
    .toBeGreaterThan(Math.cos(1 * deg));
});

test("?cameraFrom=dir:<x>,<y>,<z> starts the camera along that orbit-frame direction", async ({
  page,
}) => {
  await page.goto("/?noAutoConnect=1&center=satellite:default&cameraFrom=dir:-1,0.6,0.3");
  await loadCsv(page);
  await expect(page.locator(centerSelect)).toHaveValue("satellite:default");
  await expect(page.locator('[data-testid="frame-orientation-lvlh"]')).toHaveAttribute(
    "aria-pressed",
    "true",
  );

  // The orbit frame is drawn in the data (+X in-track, +Y cross-track, +Z
  // radial), so the camera's scene position is the requested direction.
  const len = Math.hypot(-1, 0.6, 0.3);
  const want = [-1 / len, 0.6 / len, 0.3 / len];
  await expect
    .poll(
      async () => {
        const dir = await page.evaluate(() => {
          const view = (
            window as unknown as {
              __debug_get_camera_view?: () => { position: [number, number, number] } | null;
            }
          ).__debug_get_camera_view?.();
          if (!view) return null;
          const [x, y, z] = view.position;
          const n = Math.hypot(x, y, z);
          return [x / n, y / n, z / n];
        });
        return dir == null ? -1 : dir[0] * want[0] + dir[1] * want[1] + dir[2] * want[2];
      },
      { timeout: 15000 },
    )
    .toBeGreaterThan(Math.cos((0.5 * Math.PI) / 180));
});

test("a celestial body picked as the centre is centred again after a reload", async ({ page }) => {
  const moon = "/world/celestial_body/moon";
  const csvPath = join(tmpdir(), `orts-center-body-${Date.now()}-${Math.random()}.csv`);
  const times = Array.from({ length: 20 }, (_, i) => i * 30);
  writeFileSync(
    csvPath,
    [
      "# mu = 398600.4418 km^3/s^2",
      "# epoch_jd = 2451545.0",
      "# central_body = earth",
      "# central_body_radius = 6378.137 km",
      "# entity,t[s],x[km],y[km],z[km],vx[km/s],vy[km/s],vz[km/s]",
      ...times.map((t) => `${moon},${t},384400,0,0,,,`),
      ...times.map((t) => `/world/sat/a,${t},7378,${t * 7.35},0,0,7.35,0`),
    ].join("\n"),
  );
  const open = () => page.locator('input[type="file"]').setInputFiles(csvPath);

  await page.goto("/?noAutoConnect=1");
  await open();
  await page.locator(centerSelect).selectOption({ label: "Moon" });
  await expect.poll(() => new URL(page.url()).searchParams.get("center")).toBe(`satellite:${moon}`);

  await page.reload();
  await open();
  await expect(page.locator(centerSelect)).toHaveValue(`satellite:${moon}`);
});
