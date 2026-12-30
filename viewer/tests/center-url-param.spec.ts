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
import { openPanel } from "./panels.js";

test.describe.configure({ mode: "parallel" });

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

  await openPanel(page, "frame");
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
  await openPanel(page, "frame");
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
  await openPanel(page, "frame");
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
  await openPanel(page, "frame");
  await page.locator(centerSelect).selectOption({ label: "Moon" });
  await expect.poll(() => new URL(page.url()).searchParams.get("center")).toBe(`satellite:${moon}`);

  await page.reload();
  await open();
  await expect(page.locator(centerSelect)).toHaveValue(`satellite:${moon}`);
});

interface View {
  position: [number, number, number];
  forward: [number, number, number];
}

const cameraView = (page: Page): Promise<View | null> =>
  page.evaluate(
    () =>
      (
        window as unknown as { __debug_get_camera_view?: () => View | null }
      ).__debug_get_camera_view?.() ?? null,
  );

/** Cosine of the angle between two vectors of any length; -1 when there is no view yet. */
const cosine = (a: number[] | undefined, b: number[]): number =>
  a == null
    ? -1
    : a.reduce((sum, v, i) => sum + v * b[i], 0) / (Math.hypot(...a) * Math.hypot(...b));

test("a camera placed again looks at the centre, wherever the reader had panned", async ({
  page,
}) => {
  await page.goto("/?noAutoConnect=1&center=satellite:default&cameraFrom=dir:-1,0.6,0.3");
  await loadCsv(page);
  const want = [-1, 0.6, 0.3];
  await expect
    .poll(async () => cosine((await cameraView(page))?.position, want), { timeout: 15000 })
    .toBeGreaterThan(0.9999);

  // Pan: the right button drags the point the camera looks at off the satellite.
  const box = await page.locator("canvas").first().boundingBox();
  if (!box) throw new Error("no canvas");
  const [cx, cy] = [box.x + box.width / 2, box.y + box.height / 2];
  await page.mouse.move(cx, cy);
  await page.mouse.down({ button: "right" });
  await page.mouse.move(cx + 200, cy + 120, { steps: 5 });
  await page.mouse.up({ button: "right" });
  const towardCentre = async () => {
    const view = await cameraView(page);
    return cosine(
      view?.forward,
      (view?.position ?? [0, 0, 1]).map((v) => -v),
    );
  };
  await expect.poll(towardCentre).toBeLessThan(0.999);

  await openPanel(page, "frame");
  await page.locator('[data-testid="frame-orientation-inertial"]').click();
  await expect
    .poll(async () => cosine((await cameraView(page))?.position, want))
    .toBeGreaterThan(0.9999);
  await expect.poll(towardCentre).toBeGreaterThan(0.9999);
});

test("leaving the orbit frame of a body places the camera again", async ({ page }) => {
  const moon = "/world/celestial_body/moon";
  const csvPath = join(tmpdir(), `orts-aim-body-${Date.now()}-${Math.random()}.csv`);
  // A quarter of the Moon's orbit, which the camera follows in LVLH.
  const [r, v] = [384400, 1.022];
  const row = (id: string, t: number, radius: number, speed: number, angle: number) =>
    [
      id,
      t,
      radius * Math.cos(angle),
      radius * Math.sin(angle),
      0,
      -speed * Math.sin(angle),
      speed * Math.cos(angle),
      0,
    ].join(",");
  const steps = Array.from({ length: 41 }, (_, i) => i / 40);
  const span = ((Math.PI / 2) * r) / v;
  writeFileSync(
    csvPath,
    [
      "# mu = 398600.4418 km^3/s^2",
      "# epoch_jd = 2451545.0",
      "# central_body = earth",
      "# central_body_radius = 6378.137 km",
      "# entity,t[s],x[km],y[km],z[km],vx[km/s],vy[km/s],vz[km/s]",
      ...steps.map((f) => row(moon, f * span, r, v, (f * Math.PI) / 2)),
      ...steps.map((f) => row("/world/sat/a", f * span, 7378, 7.35, f)),
    ].join("\n"),
  );
  const want = [1, 0.2, 0.3];
  await page.goto(`/?noAutoConnect=1&center=satellite:${moon}&cameraFrom=dir:${want.join(",")}`);
  await page.locator('input[type="file"]').setInputFiles(csvPath);
  await expect(page.locator(centerSelect)).toHaveValue(`satellite:${moon}`);
  const along = (direction: number[]) => async () =>
    cosine((await cameraView(page))?.position, direction);
  // A body is drawn in inertial axes and the camera turns with its orbit. At the
  // end of the recording the Moon is on +Y moving toward -X, so the orbit frame's
  // in-track, cross-track and radial axes are -X, +Z and +Y.
  const [inTrack, crossTrack, radial] = want;
  await expect
    .poll(along([-inTrack, radial, crossTrack]), { timeout: 15000 })
    .toBeGreaterThan(0.999);

  // Back to the start, where the Moon is on +X moving toward +Y.
  await page.locator('[data-testid="time-slider"]').fill("0");
  await expect.poll(along([radial, inTrack, crossTrack])).toBeGreaterThan(0.999);

  // In inertial axes the direction is along those.
  await openPanel(page, "frame");
  await page.locator('[data-testid="frame-orientation-inertial"]').click();
  await expect.poll(along(want)).toBeGreaterThan(0.999);
});

test("the camera stays where it was placed when the centre moves to another body", async ({
  page,
}) => {
  const [moon, mars] = ["/world/celestial_body/moon", "/world/celestial_body/mars"];
  const csvPath = join(tmpdir(), `orts-aim-two-bodies-${Date.now()}-${Math.random()}.csv`);
  // A quarter turn apart, so their orbit frames are too. The camera follows the
  // orbit frame of the body it is centred on.
  const times = [0, 60, 120];
  writeFileSync(
    csvPath,
    [
      "# mu = 398600.4418 km^3/s^2",
      "# epoch_jd = 2451545.0",
      "# central_body = earth",
      "# central_body_radius = 6378.137 km",
      "# entity,t[s],x[km],y[km],z[km],vx[km/s],vy[km/s],vz[km/s]",
      ...times.map((t) => `${moon},${t},384400,${1.022 * t},0,0,1.022,0`),
      ...times.map((t) => `${mars},${t},${-1.022 * t},384400,0,-1.022,0,0`),
      ...times.map((t) => `/world/sat/a,${t},7378,${7.35 * t},0,0,7.35,0`),
    ].join("\n"),
  );
  const want = [1, 0.2, 0.3];
  await page.goto(`/?noAutoConnect=1&center=satellite:${moon}&cameraFrom=dir:${want.join(",")}`);
  await page.locator('input[type="file"]').setInputFiles(csvPath);
  await expect(page.locator(centerSelect)).toHaveValue(`satellite:${moon}`);
  const along = async (direction: number[]) =>
    cosine((await cameraView(page))?.position, direction);
  // In-track, cross-track and radial are +Y, +Z and +X for the Moon here.
  const [inTrack, crossTrack, radial] = want;
  await expect
    .poll(() => along([radial, inTrack, crossTrack]), { timeout: 15000 })
    .toBeGreaterThan(0.999);

  await openPanel(page, "frame");
  await page.locator(centerSelect).selectOption(`satellite:${mars}`);
  await expect
    .poll(() =>
      page.evaluate(() => {
        const frame = (
          window as unknown as {
            __debug_scene_frame?: { cameraTracking: boolean; originPosition: number[] | null };
          }
        ).__debug_scene_frame;
        return frame?.cameraTracking === true && (frame.originPosition?.[1] ?? 0) > 384000;
      }),
    )
    .toBe(true);
  // The camera eases into a frame that turned within a second; wait that out.
  await page.waitForTimeout(1500);
  // And -X, +Z and +Y for Mars.
  expect(await along([-inTrack, radial, crossTrack])).toBeGreaterThan(0.999);
});
