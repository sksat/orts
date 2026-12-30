/**
 * E2E: the panels over the scene.
 *
 * The scene fills the window and the panels lie over it (viewer/DESIGN.md
 * "画面の構成"), so what is checked here is the boundary between the two: a panel
 * leaves the canvas and the camera alone, takes the input over it, and lets the
 * rest through.
 */
import { expect, type Page, test } from "@playwright/test";
import { NARROW_MAX_WIDTH } from "../src/panelState.js";
import { openPanel } from "./panels.js";

test.describe.configure({ mode: "parallel" });

/** One circular orbit, under a file name close to the longest a file system takes. */
async function loadOrbit(page: Page, entity?: string): Promise<void> {
  const r = 6778;
  const rows = Array.from({ length: 50 }, (_, i) => {
    const a = (7.669 / r) * i * 10;
    const [c, s] = [Math.cos(a), Math.sin(a)];
    return `${entity ? `${entity},` : ""}${i * 10},${r * c},${r * s},0,${-7.669 * s},${7.669 * c},0,${r},0,0.9,0,0,${a}`;
  });
  const header = [
    "# mu = 398600.4418 km^3/s^2",
    "# epoch_jd = 2451545.0",
    "# central_body = earth",
    "# central_body_radius = 6378.137 km",
    ...(entity
      ? [
          "# entity,t[s],x[km],y[km],z[km],vx[km/s],vy[km/s],vz[km/s],a[km],e[-],i[rad],raan[rad],omega[rad],nu[rad]",
        ]
      : []),
  ];
  await page.locator('input[type="file"]').setInputFiles({
    name: `${"a-long-recording-name-".repeat(11)}.csv`,
    mimeType: "text/csv",
    buffer: Buffer.from([...header, ...rows].join("\n")),
  });
  await expect(page.locator('[data-testid="orbit-info-file"]')).toContainText("50 points", {
    timeout: 15000,
  });
  await expect(page.locator('[data-testid="charts-toggle"]')).toBeVisible({ timeout: 30000 });
}

const canvasSize = (page: Page) =>
  page
    .locator("canvas[data-engine]")
    .evaluate((el) => [(el as HTMLCanvasElement).width, (el as HTMLCanvasElement).height]);

const cameraPosition = (page: Page) =>
  page.evaluate(() => {
    const read = (window as unknown as Record<string, unknown>).__debug_get_camera_view as
      | (() => { position: number[] } | null)
      | undefined;
    const view = read?.();
    if (!view) throw new Error("no camera is registered");
    return view.position;
  });

const distanceOf = (p: number[]) => Math.hypot(...p);

test("opening and closing panels leaves the canvas and the camera alone", async ({ page }) => {
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  const size = await canvasSize(page);
  const camera = await cameraPosition(page);

  await page.locator('[data-testid="charts-toggle"]').click();
  await expect(page.locator('[data-testid="time-series-chart"]')).toHaveCount(0);
  for (const id of ["frame", "display", "run"] as const) await openPanel(page, id);
  await page.waitForTimeout(500);

  expect(await canvasSize(page)).toEqual(size);
  expect(await cameraPosition(page)).toEqual(camera);
  const { width, height } = page.viewportSize() ?? { width: 0, height: 0 };
  expect(size, "the scene fills the window").toEqual([width, height]);
});

test("the wheel moves the camera over the scene and not over a panel", async ({ page }) => {
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  await openPanel(page, "run");
  const start = distanceOf(await cameraPosition(page));

  for (const selector of [
    "#panel-run",
    '[data-testid="orbit-info-file"]',
    '[data-testid="time-series-chart"] >> nth=0',
  ]) {
    await page.locator(selector).hover();
    await page.mouse.wheel(0, 400);
    await page.waitForTimeout(300);
    expect(distanceOf(await cameraPosition(page)), `the wheel over ${selector}`).toBe(start);
  }

  // Below the open panel, inside the left column: the layout is there and no
  // panel is, so the scene has to receive it.
  const panel = await page.locator("#panel-run").boundingBox();
  const file = await page.locator('[data-testid="orbit-info-file"]').boundingBox();
  if (!panel || !file) throw new Error("the left column is not laid out");
  await page.mouse.move(panel.x + 20, file.y + file.height + 40);
  await page.mouse.wheel(0, 400);
  await expect
    .poll(async () => distanceOf(await cameraPosition(page)))
    .toBeGreaterThan(start * 1.01);
});

test("a panel outlives a drag on the scene, and Escape returns focus to its button", async ({
  page,
}) => {
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  await openPanel(page, "frame");

  const { width, height } = page.viewportSize() ?? { width: 0, height: 0 };
  const before = await cameraPosition(page);
  await page.mouse.move(width / 2, height / 2);
  await page.mouse.down();
  await page.mouse.move(width / 2 + 80, height / 2 + 30, { steps: 4 });
  await page.mouse.up();
  await expect.poll(() => cameraPosition(page)).not.toEqual(before);
  await expect(page.locator("#panel-frame")).toBeVisible();

  await page.keyboard.press("Escape");
  await expect(page.locator("#panel-frame")).not.toBeVisible();
  await expect(page.locator('[data-testid="panel-frame-btn"]')).toBeFocused();
});

for (const [width, height] of [
  [390, 844],
  [844, 390],
  [NARROW_MAX_WIDTH + 1, 600],
  [1440, 900],
]) {
  test(`every panel stays inside a ${width}x${height} window, clear of the others`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.goto("/?noAutoConnect=1");
    await loadOrbit(page);

    for (const id of ["frame", "display", "run"] as const) {
      await openPanel(page, id);
      const boxes = await Promise.all(
        [
          '[data-testid="ui-overlay"]',
          `#panel-${id}`,
          '[data-testid="orbit-info-file"]',
          '[data-testid="charts-toggle"]',
          '[data-testid="play-pause-btn"]',
        ].map(async (selector) => {
          const box = await page.locator(selector).boundingBox();
          if (!box) throw new Error(`${selector} is not on screen with ${id} open`);
          return { selector, ...box };
        }),
      );
      for (const box of boxes) {
        expect(box.x, box.selector).toBeGreaterThanOrEqual(0);
        expect(box.y, box.selector).toBeGreaterThanOrEqual(0);
        expect(box.x + box.width, box.selector).toBeLessThanOrEqual(width);
        expect(box.y + box.height, box.selector).toBeLessThanOrEqual(height);
      }
      for (const [i, a] of boxes.entries()) {
        for (const b of boxes.slice(i + 1)) {
          const apart =
            a.x + a.width <= b.x ||
            b.x + b.width <= a.x ||
            a.y + a.height <= b.y ||
            b.y + b.height <= a.y;
          expect(apart, `${a.selector} and ${b.selector} overlap with ${id} open`).toBe(true);
        }
      }
    }
  });
}

test("the middle of the scene stays clear with the charts and a panel open", async ({ page }) => {
  const [width, height] = [NARROW_MAX_WIDTH + 1, 600];
  await page.setViewportSize({ width, height });
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  await openPanel(page, "frame");
  await expect(page.locator('[data-testid="time-series-chart"]').first()).toBeVisible();

  const onTop = await page.evaluate(
    ([x, y]) => document.elementFromPoint(x, y)?.tagName,
    [width / 2, height / 2],
  );
  expect(onTop).toBe("CANVAS");
});

test("a window too short for every bar scrolls to a panel's controls, the charts and the playback", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 300 });
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  await openPanel(page, "frame");
  const panel = await page.locator("#panel-frame").boundingBox();
  expect(panel?.height, "the open panel has room for its controls").toBeGreaterThan(40);

  // A click scrolls its target into view and fails when something covers it.
  const bodyFixed = page.locator('[data-testid="frame-orientation-body-fixed"]');
  await bodyFixed.click();
  await expect(bodyFixed).toHaveAttribute("aria-pressed", "true");
  const play = page.locator('[data-testid="play-pause-btn"]');
  const label = await play.textContent();
  await play.click();
  await expect(play).not.toHaveText(label ?? "");
  await page.locator('[data-testid="charts-toggle"]').click();
  await expect(page.locator("#panel-frame")).not.toBeVisible();
  await page.getByRole("button", { name: "5 min", exact: true }).click();
});

test("the frame button shows the axes however long the centre's name is", async ({ page }) => {
  const entity = `/world/sat/${"long-name-".repeat(8)}`;
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page, entity);
  await openPanel(page, "frame");
  await page
    .locator('[data-testid="frame-selector-select"]')
    .selectOption({ value: `satellite:${entity}` });

  const axes = page.locator('[data-testid="panel-frame-axes"]');
  await expect(axes).toHaveText(", LVLH");
  const button = await page.locator('[data-testid="panel-frame-btn"]').boundingBox();
  const text = await axes.boundingBox();
  if (!button || !text) throw new Error("the button is not laid out");
  expect(text.x + text.width).toBeLessThanOrEqual(button.x + button.width);
});

test("the attitude view's controls stay in reach in a short window", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 320 });
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  await page.locator('[data-testid="view-attitude"]').click();
  await openPanel(page, "frame");
  const panel = await page.locator("#panel-frame").boundingBox();
  expect(panel?.height).toBeGreaterThanOrEqual(56);

  // The notes below the panel scroll in the column, clear of the playback.
  const info = page.locator('[data-testid="attitude-info"]');
  await info.scrollIntoViewIfNeeded();
  await expect(info).toBeInViewport();
  await page.locator('[data-testid="play-pause-btn"]').click();
});

test("the run's conditions scroll from the keyboard", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 320 });
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  await openPanel(page, "run");
  const panel = page.locator("#panel-run");
  // Chromium gives every scrolling region a tab stop; Safari needs it stated.
  await expect(panel).toHaveAttribute("tabindex", "0");

  await page.locator('[data-testid="panel-run-btn"]').focus();
  await page.keyboard.press("Tab");
  await expect(panel).toBeFocused();
  await page.keyboard.press("PageDown");
  await expect.poll(() => panel.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
});

test("a file that fails to load says so under a panel taller than the window", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 320 });
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  await page.locator('[data-testid="view-attitude"]').click();
  await openPanel(page, "run");
  await page.locator('input[type="file"]').setInputFiles({
    name: `${"a-long-recording-name-".repeat(4)}.csv`,
    mimeType: "text/csv",
    buffer: Buffer.from("# central_body = nowhere\n0,7000,0,0,0,7.5,0\n"),
  });
  const notice = page.locator('[data-testid="orbit-info-file"]');
  await expect(notice).toContainText(/^Failed to load .*nowhere/);
  await expect(notice).toBeInViewport({ ratio: 1 });
  const shown = await notice.evaluate((el) => [el.clientHeight, el.scrollHeight]);
  expect(shown[0], "the whole message is in sight").toBe(shown[1]);

  // The panel's own controls are clear of the message: a click fails when
  // something covers its target.
  await openPanel(page, "frame");
  await page.locator('[data-testid="attitude-spacecraft-select"]').click({ trial: true });
  await page.locator('[data-testid="attitude-orientation-inertial"]').click();
});

test("a file that fails to load scrolls its message into view", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 180 });
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  await openPanel(page, "run");
  await page.locator('[data-testid="view-orbit"]').scrollIntoViewIfNeeded();
  const notice = page.locator('[data-testid="orbit-info-file"]');
  await expect(notice).not.toBeInViewport();

  await page.locator('input[type="file"]').setInputFiles({
    name: "bad.csv",
    mimeType: "text/csv",
    buffer: Buffer.from("# central_body = nowhere\n0,7000,0,0,0,7.5,0\n"),
  });
  await expect(notice).toContainText(/^Failed to load bad.csv: .*nowhere/);
  await expect(notice).toBeInViewport({ ratio: 1 });
});

test("a large file's warning is in sight once it loads, in a short window", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 180 });
  await page.goto("/?noAutoConnect=1");
  // A dev build takes the threshold from here, so 50 points stand in for a million.
  await page.evaluate(() => {
    (window as unknown as Record<string, unknown>).__debug_large_file_points = 50;
  });
  await loadOrbit(page);
  await expect(page.locator('[data-testid="file-size-warning"]')).toBeInViewport({ ratio: 1 });
});

test("a long file message leaves the panel buttons usable in a short window", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 300 });
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  await page.locator('input[type="file"]').setInputFiles({
    name: `${"a-long-recording-name-".repeat(4)}.csv`,
    mimeType: "text/csv",
    buffer: Buffer.from(`# central_body = ${"nowhere-".repeat(20)}\n0,7000,0,0,0,7.5,0\n`),
  });
  await expect(page.locator('[data-testid="orbit-info-file"]')).toContainText("Failed to load");

  const button = page.locator('[data-testid="panel-frame-btn"]');
  await button.scrollIntoViewIfNeeded();
  const notice = page.locator('[data-testid="orbit-info-file"]');
  await expect(notice, "a keyboard can scroll it").toHaveAttribute("tabindex", "0");
  await expect(notice, "the whole name is there to read").toHaveAttribute(
    "title",
    `${"a-long-recording-name-".repeat(4)}.csv`,
  );
  await expect(button, "the whole button shows").toBeInViewport({ ratio: 1 });
  await openPanel(page, "frame");
  await page.locator('[data-testid="frame-orientation-body-fixed"]').click();
});

test("a narrow window shows the charts or a panel, one at a time", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/?noAutoConnect=1");
  await loadOrbit(page);
  const chart = page.locator('[data-testid="time-series-chart"]').first();
  await expect(chart, "the charts start closed, so the scene shows").not.toBeVisible();

  await page.locator('[data-testid="charts-toggle"]').click();
  await expect(chart).toBeVisible();
  await openPanel(page, "frame");
  await expect(chart).not.toBeVisible();
  await page.locator('[data-testid="charts-toggle"]').click();
  await expect(page.locator("#panel-frame")).not.toBeVisible();
});
