/**
 * E2E test for the central body shown before a source says which one it has:
 * the `body` URL parameter and the Body choice in the frame panel. A source's
 * own central body replaces either.
 */
import { writeFileSync } from "node:fs";
import { expect, type Page, test, type WebSocketRoute } from "@playwright/test";
import { state } from "./liveStream.js";
import { openPanel } from "./panels.js";

const bodySelect = '[data-testid="central-body-select"]';

/** The day texture of `body` being fetched, which only a scene that draws the body does. */
const textureOf = (page: Page, body: string) =>
  page.waitForRequest((request) => new RegExp(`/textures/${body}[^/]*\\.jpg`).test(request.url()));

const EARTH = { id: "earth", mu: 398600.4418, radius: 6378.137 };
const MOON = { id: "moon", mu: 4902.800066, radius: 1737.4 };

/** How many body images have reached the GPU, which is some time after they are fetched. */
async function countTextureUploads(page: Page): Promise<() => Promise<number>> {
  await page.addInitScript(() => {
    const w = window as unknown as { __uploads: number };
    w.__uploads = 0;
    const gl = WebGL2RenderingContext.prototype;
    for (const name of ["texImage2D", "texSubImage2D"] as const) {
      const upload = gl[name] as (...args: unknown[]) => void;
      (gl as unknown as Record<string, unknown>)[name] = function (
        this: WebGL2RenderingContext,
        ...args: unknown[]
      ) {
        const image = args.at(-1);
        const isImage = image instanceof ImageBitmap || image instanceof HTMLImageElement;
        if (isImage && image.width >= 1024) w.__uploads++;
        upload.apply(this, args);
      };
    }
  });
  return () => page.evaluate(() => (window as unknown as { __uploads: number }).__uploads);
}

/** CSV of a circular orbit about `body`, 1000 km above it. */
function orbitCsv(body: typeof EARTH): string {
  const { mu } = body;
  const r = body.radius + 1000;
  const v = Math.sqrt(mu / r);
  const lines = [
    "# orts 2-body orbit propagation",
    `# mu = ${mu} km^3/s^2`,
    "# epoch_jd = 2451545.0",
    `# central_body = ${body.id}`,
    `# central_body_radius = ${body.radius} km`,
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
  writeFileSync(csv, orbitCsv(EARTH));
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
  writeFileSync(csv, orbitCsv(EARTH));
  await page.locator('input[type="file"]').setInputFiles(csv);
  const frame = page.locator('[data-testid="panel-frame-btn"]');
  await expect(frame).toContainText("Earth");

  await page.locator('[data-testid="ws-connect-btn"]').click();
  await expect(page.locator('[data-testid="ws-status-text"]')).toHaveText("Connected (Idle)");
  await expect(frame).toContainText("Moon");
  await openPanel(page, "frame");
  await expect(page.locator(bodySelect)).toHaveValue("moon");
});

test("the chosen body is seen from outside after a close-up of a satellite", async ({
  page,
}, testInfo) => {
  let server!: WebSocketRoute;
  await page.routeWebSocket(/\/ws$/, (ws) => {
    server = ws;
    ws.send(JSON.stringify({ type: "status", state: "idle" }));
  });
  await page.goto("/?noAutoConnect=1&body=moon");
  const csv = testInfo.outputPath("earth-orbit.csv");
  writeFileSync(csv, orbitCsv(EARTH));
  await page.locator('input[type="file"]').setInputFiles(csv);
  await openPanel(page, "frame");
  await page.getByTestId("frame-selector-select").selectOption("satellite:default");
  /** Distance of the camera from the scene's centre in radii of the central body, the
   * direction it is in, and the angle between that centre and where it looks [deg]. */
  const view = () =>
    page.evaluate(() => {
      const w = window as unknown as {
        __debug_get_camera_view?: () => { position: number[]; forward: number[] } | null;
      };
      const { position, forward } = w.__debug_get_camera_view?.() ?? {
        position: [Number.NaN],
        forward: [Number.NaN],
      };
      const distance = Math.hypot(...position);
      const along = position.reduce((sum, x, i) => sum - x * forward[i], 0) / distance;
      return {
        distance,
        side: position.map((x) => x / distance),
        off: (Math.acos(Math.min(along, 1)) * 180) / Math.PI,
      };
    });
  const distance = async () => (await view()).distance;
  const off = async () => (await view()).off;
  await expect.poll(distance).toBeLessThan(1);
  // Panned aside, so the camera does not look at the satellite any more.
  const { width, height } = page.viewportSize() ?? { width: 0, height: 0 };
  await page.mouse.move(width / 2, height / 2);
  await page.mouse.down({ button: "right" });
  await page.mouse.move(width / 2 - 200, height / 2 + 100, { steps: 5 });
  await page.mouse.up({ button: "right" });
  await expect.poll(off).toBeGreaterThan(5);
  // Damping plays the drag out after the button is up, a tenth of the rest per frame.
  await page.evaluate(async () => {
    const at = () =>
      (
        window as unknown as { __debug_get_camera_view: () => { position: number[] } }
      ).__debug_get_camera_view().position;
    let last = at();
    let step = Number.POSITIVE_INFINITY;
    while (step > 1e-6) {
      await new Promise(requestAnimationFrame);
      const now = at();
      step = Math.hypot(...now.map((x, i) => x - last[i]));
      last = now;
    }
  });
  const settled = await view();

  await page.locator('[data-testid="ws-connect-btn"]').click();
  await expect(page.locator('[data-testid="ws-status-text"]')).toHaveText("Connected (Idle)");
  await expect(page.locator(bodySelect)).toHaveValue("moon");
  await expect.poll(distance).toBeGreaterThan(1.5);
  await expect.poll(off).toBeLessThan(0.1);
  // From the side the camera was on.
  const { side } = await view();
  expect(Math.hypot(...side.map((x, i) => x - settled.side[i]))).toBeLessThan(1e-3);
  await expect(page.locator('[data-testid="panel-frame-btn"]')).toContainText("Moon");

  // The next run has another satellite, so there is still nothing to close up on.
  server.send(
    JSON.stringify({
      type: "info",
      mu: EARTH.mu,
      dt: 10,
      output_interval: 10,
      stream_interval: 10,
      central_body: "earth",
      central_body_radius: EARTH.radius,
      epoch_jd: null,
      satellites: [{ id: "other", name: "other", altitude: 400, period: 5554 }],
    }),
  );
  server.send(state("other", 0, EARTH.radius + 400));
  await expect(page.locator('[data-testid="panel-frame-btn"]')).toContainText("Earth");
  await expect(page.getByTestId("frame-selector-select")).toHaveValue("central_body");
  await expect.poll(distance).toBeGreaterThan(1.5);
});

test("a run that ends without data leaves the choice of body", async ({ page }) => {
  await page.routeWebSocket(/\/ws$/, (ws) => {
    ws.send(
      JSON.stringify({
        type: "info",
        mu: EARTH.mu,
        dt: 10,
        output_interval: 10,
        stream_interval: 10,
        central_body: "earth",
        central_body_radius: EARTH.radius,
        epoch_jd: null,
        satellites: [{ id: "sat", name: "sat", altitude: 400, period: 5554 }],
      }),
    );
    ws.send(state("sat", 0, EARTH.radius + 400));
    ws.send(JSON.stringify({ type: "history", states: [] }));
    setTimeout(() => ws.send(JSON.stringify({ type: "status", state: "idle" })), 500);
  });
  await page.goto("/?body=moon");
  await expect(page.locator('[data-testid="ws-status-text"]')).toHaveText("Connected (Idle)");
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

test("a body whose texture does not load is not drawn with the last one's", async ({ page }) => {
  // The mean colour of the middle of the view, which the body fills.
  const redOverBlue = async () => {
    const { width, height } = page.viewportSize() as { width: number; height: number };
    const clip = { x: width / 2 - 20, y: height / 2 - 60, width: 40, height: 40 };
    const png = (await page.screenshot({ clip })).toString("base64");
    return page.evaluate(async (data) => {
      const image = await createImageBitmap(
        await (await fetch(`data:image/png;base64,${data}`)).blob(),
      );
      const context = new OffscreenCanvas(image.width, image.height).getContext(
        "2d",
      ) as OffscreenCanvasRenderingContext2D;
      context.drawImage(image, 0, 0);
      const { data: rgba } = context.getImageData(0, 0, image.width, image.height);
      let [red, blue] = [0, 0];
      for (let i = 0; i < rgba.length; i += 4) {
        red += rgba[i];
        blue += rgba[i + 2];
      }
      return red / Math.max(blue, 1);
    }, png);
  };
  await page.route(/\/textures\/mars/, (route) => route.abort());
  // Without its texture the Moon is plain grey, so its colour cannot tell that the
  // texture is on it.
  const uploads = await countTextureUploads(page);
  await page.goto("/?noAutoConnect=1&body=moon");
  await expect.poll(uploads).toBe(1);
  await expect.poll(redOverBlue).toBeLessThan(1.3); // grey
  await openPanel(page, "frame");
  await page.locator(bodySelect).selectOption("mars");
  await expect.poll(redOverBlue).toBeGreaterThan(1.6); // the plain Mars colour
});

test("the rotating frame is offered for the Earth only", async ({ page }, testInfo) => {
  await page.goto("/?noAutoConnect=1");
  const load = async (body: typeof EARTH) => {
    const csv = testInfo.outputPath(`${body.id}.csv`);
    writeFileSync(csv, orbitCsv(body));
    await page.locator('input[type="file"]').setInputFiles(csv);
  };
  await load(EARTH);
  await openPanel(page, "frame");
  const rotating = page.locator('[data-testid="frame-orientation-body-fixed"]');
  await rotating.click();
  const frame = page.locator('[data-testid="panel-frame-btn"]');
  await expect(frame).toContainText("ECEF");

  await load(MOON);
  await expect(frame).toContainText("Moon");
  await expect(frame).toContainText("Inertial");
  await expect(rotating).toBeDisabled();
  // And what the scene was given, which turns any body at the Earth's rate.
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (window as unknown as { __debug_scene_frame?: { orientation: string } })
            .__debug_scene_frame?.orientation,
      ),
    )
    .toBe("inertial");
});

test("a run about the Moon keeps its altitudes after it ends", async ({ page }) => {
  let server!: WebSocketRoute;
  await page.routeWebSocket(/\/ws$/, (ws) => {
    server = ws;
    ws.send(
      JSON.stringify({
        type: "info",
        mu: MOON.mu,
        dt: 10,
        output_interval: 10,
        stream_interval: 10,
        central_body: "moon",
        central_body_radius: MOON.radius,
        epoch_jd: null,
        satellites: [{ id: "sat", name: "sat", altitude: 400, period: 7000 }],
      }),
    );
    for (let t = 0; t <= 300; t += 10) ws.send(state("sat", t, MOON.radius + 400));
  });
  await page.goto("/");
  await expect(page.locator('[data-testid="panel-frame-btn"]')).toContainText("Moon");
  server.send(JSON.stringify({ type: "status", state: "idle" }));
  await expect(page.locator('[data-testid="ws-status-text"]')).toHaveText("Connected (Idle)");
  await page.getByTestId("play-pause-btn").click();
  // Paused, the chart is drawn from DuckDB, which works the altitude out itself.
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const w = window as unknown as Record<string, { altitude: ArrayLike<number> } | null>;
          const altitude = w.__debug_duckdb_chart_data?.altitude;
          return altitude ? [...new Set(Array.from(altitude, Math.round))] : null;
        }),
      { timeout: 15_000 },
    )
    .toEqual([400]);
});

test("a body switched away from gives its textures back", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __liveTextures: number };
    w.__liveTextures = 0;
    const gl = WebGL2RenderingContext.prototype;
    const { createTexture, deleteTexture } = gl;
    gl.createTexture = function () {
      w.__liveTextures++;
      return createTexture.call(this);
    };
    gl.deleteTexture = function (texture) {
      if (texture) w.__liveTextures--;
      deleteTexture.call(this, texture);
    };
  });
  const live = () =>
    page.evaluate(() => (window as unknown as { __liveTextures: number }).__liveTextures);
  const uploads = await countTextureUploads(page);
  await page.goto("/?noAutoConnect=1&body=moon");
  await expect.poll(uploads).toBe(1);
  await openPanel(page, "frame");
  const before = await live();
  let uploaded = 1;
  for (let i = 0; i < 2; i++) {
    await page.locator(bodySelect).selectOption("earth");
    // Its day and night images.
    await expect.poll(uploads).toBeGreaterThanOrEqual(uploaded + 2);
    uploaded = await uploads();
    await page.locator(bodySelect).selectOption("moon");
    await expect.poll(uploads).toBeGreaterThan(uploaded);
    uploaded = await uploads();
    await expect.poll(live).toBe(before);
  }
});
