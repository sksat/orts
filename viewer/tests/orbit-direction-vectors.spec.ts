/**
 * E2E for the reference-direction arrows in the *orbit* view.
 *
 * The arrows are drawn only at a centred satellite: this view can hold many
 * satellites, and a pair of arrows on each of them fills the screen; in a
 * central-body view the body itself is on screen, so a nadir arrow repeats what
 * the picture already shows. Both halves of that rule are asserted here.
 *
 * Directions are read from the live Three.js scene graph via
 * `window.__debug_get_direction_vectors(id)`, which measures each arrow as the
 * unit vector from its origin to its head. Reading the resolved input instead
 * would pass even with the geometry's own axis, the rotation onto it, or the
 * head's placement wrong — and an arrow is a few triangles on a dark background,
 * so a pixel test on it would fail for reasons unrelated to the geometry.
 *
 * The satellite is on an equatorial circular orbit, so in the satellite-centred
 * local-orbital view — whose basis is [in-track, cross-track, radial] = scene
 * [X, Y, Z] — nadir is exactly scene -Z, at every orbital phase. That invariant
 * is what catches a nadir arrow built from a different axis order than the
 * positions use.
 */
import { type ChildProcess, spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { openPanel } from "./panels.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

const SAT_ID = "dir-test";
/** Entity path the viewer keys the satellite by (`/world/sat/{id}`). */
const SAT_ENTITY_PATH = `/world/sat/${SAT_ID}`;

interface DrawnVector {
  kind: string;
  direction: [number, number, number];
  /** Distance from the arrow's origin to its head's centre, in scene units. */
  distance: number;
  /** World position of the arrow's name. */
  label: [number, number, number] | null;
}

let ortsProcess: ChildProcess | undefined;
let wsUrl: string;
let configPath: string;

/** Spawn an `orts serve` instance and resolve once it prints its ws:// URL. */
function spawnServer(configFile: string): Promise<{ child: ChildProcess; port: number }> {
  const binary = process.env.ORTS_BINARY ?? path.resolve(__dirname, "../../target/debug/orts");
  const child = spawn(binary, ["serve", "--port", "0", "--config", configFile], {
    // stderr is where the server announces its URL. Named explicitly so the
    // reader below cannot end up on the runner's own stdin, which never ends.
    stdio: ["ignore", "ignore", "pipe"],
    env: { ...process.env, ORTS_DISABLE_TEXTURE_DOWNLOAD: "1" },
  });
  return new Promise((resolve, reject) => {
    const serverLog = child.stderr;
    if (serverLog == null) {
      reject(new Error("orts serve was spawned without a stderr pipe"));
      return;
    }
    const rl = createInterface({ input: serverLog });
    const onError = (err: Error) => {
      settle();
      reject(err);
    };
    const onExit = (code: number | null) => {
      settle();
      reject(new Error(`orts exited with code ${code} before listening`));
    };
    const timeout = setTimeout(() => {
      settle();
      // Nothing else will: `beforeAll` throws before it can record the child, so
      // `afterAll` has nothing to kill and the server would outlive the run.
      child.kill("SIGTERM");
      reject(new Error("Timed out waiting for orts server to start"));
    }, 30000);
    /**
     * Stop watching for the startup line. The readline interface stays attached
     * on purpose: it is what drains the child's stderr, and a paused pipe fills
     * up and blocks the server on its next log line.
     */
    function settle() {
      clearTimeout(timeout);
      rl.removeAllListeners("line");
      child.off("error", onError);
      child.off("exit", onExit);
    }
    rl.on("line", (line) => {
      const match = line.match(/ws:\/\/localhost:(\d+)/);
      if (match) {
        settle();
        resolve({ child, port: parseInt(match[1], 10) });
      }
    });
    child.on("error", onError);
    child.on("exit", onExit);
  });
}

test.beforeAll(async () => {
  const config = {
    body: "earth",
    dt: 1.0,
    output_interval: 10,
    satellites: [
      {
        id: SAT_ID,
        name: "Direction Vector Test",
        orbit: { type: "circular", altitude: 500 },
        attitude: {
          mass: 500,
          inertia_diag: [100, 100, 50],
          initial_angular_velocity: [0, 0, 0],
        },
      },
    ],
  };
  configPath = path.join(os.tmpdir(), `orts-direction-vectors-e2e-${Date.now()}.json`);
  fs.writeFileSync(configPath, JSON.stringify(config));

  const { child, port } = await spawnServer(configPath);
  ortsProcess = child;
  wsUrl = `ws://localhost:${port}/ws`;
  console.log(`orts direction-vector server started at ${wsUrl}`);
});

test.afterAll(async () => {
  if (ortsProcess && !ortsProcess.killed) {
    ortsProcess.kill("SIGTERM");
  }
  if (configPath) {
    try {
      fs.unlinkSync(configPath);
    } catch {
      // ignore
    }
  }
});

/** Connect the viewer to the test server through the normal UI path. */
async function connect(page: import("@playwright/test").Page, query = "") {
  await page.goto(`/?noAutoConnect=1${query}`);
  await page.locator('[data-testid="ws-url-input"]').fill(wsUrl);
  await page.locator('[data-testid="ws-connect-btn"]').click();
  await expect(page.locator('[data-testid="ws-status-text"]')).toContainText("Connected", {
    timeout: 15000,
  });
  await expect(page.locator("canvas").first()).toBeVisible();
  await page.waitForFunction(
    () =>
      typeof (window as unknown as Record<string, unknown>).__debug_get_sat_world_quat ===
      "function",
    { timeout: 15000 },
  );
}

/** Read the drawn arrows, retrying while the scene graph settles. */
async function drawnVectors(
  page: import("@playwright/test").Page,
  id: string,
  { expectKinds }: { expectKinds: readonly string[] },
): Promise<DrawnVector[] | null> {
  return page.evaluate(
    async ([entityId, wanted]) => {
      const w = window as unknown as Record<string, unknown>;
      // Re-read the hook each pass: it is installed when the arrows first mount,
      // which can be after the connection is up. Reading it once and giving up
      // would make this pass or fail on scene-mount timing.
      const read = () =>
        (w.__debug_get_direction_vectors as ((id: string) => DrawnVector[] | null) | undefined)?.(
          entityId as string,
        ) ?? null;
      const wantedKinds = wanted as readonly string[];
      // Waiting for an arrow to appear needs a window as long as the slowest
      // thing it waits on: the Sun's direction comes from the arika WASM, and
      // `OrbitScene` passes no epoch until that module resolves, which on a cold
      // CI run takes longer than mounting the scene does. Concluding that nothing
      // is drawn needs only the scene to settle — the caller has already drawn
      // the arrows in this same document, so a slow module cannot make that
      // conclusion arrive for the wrong reason.
      const passes = wantedKinds.length === 0 ? 40 : 150;
      for (let i = 0; i < passes; i++) {
        const drawn = read();
        if (wantedKinds.length === 0) {
          // Absence has to settle too: give the scene a window to draw something
          // before concluding it drew nothing. `null` is returned as it is — a
          // missing hook is a different fact from an empty list, and coercing it
          // here would make the caller's null check unfailable.
          if (i === passes - 1) return drawn;
        } else if (drawn != null && wantedKinds.every((k) => drawn.some((d) => d.kind === k))) {
          // Wait for the *named* arrows, not for any arrow: nadir needs nothing
          // but a position, while the Sun waits on the WASM ephemeris, so a
          // caller asserting both would otherwise read the moment nadir alone
          // had arrived.
          return drawn;
        }
        await new Promise((r) => setTimeout(r, 100));
      }
      return read();
    },
    [id, expectKinds] as [string, readonly string[]],
  );
}

test("centred satellite gets Sun and nadir arrows, in the local-orbital basis", async ({
  page,
}) => {
  await connect(page);

  // Centre on the satellite; the selector defaults a satellite centre to LVLH.
  await openPanel(page, "frame");
  await page
    .locator('[data-testid="frame-selector-select"]')
    .selectOption(`satellite:${SAT_ENTITY_PATH}`);
  await expect(page.locator('[data-testid="frame-orientation-lvlh"]')).toBeVisible();

  const vectors = await drawnVectors(page, SAT_ENTITY_PATH, { expectKinds: ["sun", "nadir"] });
  expect(vectors, "the debug hook should expose the drawn arrows").not.toBeNull();
  if (vectors == null) return;

  expect(
    vectors.map((v) => v.kind).sort(),
    "both reference directions should be drawn once the epoch and position are known",
  ).toEqual(["nadir", "sun"]);

  const nadir = vectors.find((v) => v.kind === "nadir")?.direction;
  expect(nadir).toBeDefined();
  if (nadir == null) return;

  // [in-track, cross-track, radial] = scene [X, Y, Z], so the central body is
  // exactly along scene -Z whatever the orbital phase.
  expect(
    nadir[2],
    `nadir should point along scene -Z in the local-orbital view, got ` +
      `(${nadir.map((c) => c.toFixed(3)).join(", ")}). A non-Z direction means the arrow ` +
      `was built from a different axis order than the positions use.`,
  ).toBeLessThan(-0.99);
  expect(Math.abs(nadir[0]), "nadir should have no in-track component").toBeLessThan(0.02);
  expect(Math.abs(nadir[1]), "nadir should have no cross-track component").toBeLessThan(0.02);

  // The head's distance from the origin pins the rendered proportions, which the
  // normalised direction cannot: this satellite has no 3D model, so it is drawn
  // as the orientation cube (half-extent 0.008 → apparent size 0.016), and the
  // head's centre sits at `startOffset + length - headLength / 2`. The centred
  // satellite draws the cube marker, whose corners stand at sqrt(3)/2 of the
  // span, so the tail starts there: sqrt(3)/2 + 1.5 - 0.1 = 2.266 spans.
  const EXPECTED_HEAD_DISTANCE = (Math.sqrt(3) / 2 + 1.5 - 0.1) * 0.016;
  for (const v of vectors) {
    expect(
      v.distance,
      `${v.kind} arrow's head should sit 2.266 spans out; a different distance means the ` +
        `offset or the arrow proportions changed`,
    ).toBeCloseTo(EXPECTED_HEAD_DISTANCE, 6);
  }
});

test("the name of an arrow behind the satellite is drawn beside the satellite", async ({
  page,
}) => {
  // Looking down at the Earth: the nadir arrow points away, behind the satellite.
  await connect(page, `&center=satellite:${SAT_ENTITY_PATH}&frame=lvlh&cameraFrom=dir:0,0,1`);
  await drawnVectors(page, SAT_ENTITY_PATH, { expectKinds: ["sun", "nadir"] });

  // How far the line of sight to a point passes from the satellite, at the origin.
  const measured = () =>
    page.evaluate((id) => {
      const w = window as unknown as {
        __debug_get_camera_view?: () => { position: number[]; forward: number[] } | null;
        __debug_get_direction_vectors?: (id: string) => DrawnVector[] | null;
      };
      const camera = w.__debug_get_camera_view?.();
      const nadir = w.__debug_get_direction_vectors?.(id)?.find((v) => v.kind === "nadir");
      if (camera == null || nadir?.label == null) return null;
      const from = camera.position;
      const sight = nadir.label.map((c, i) => c - from[i]);
      const n = Math.hypot(...sight);
      const along = sight.reduce((sum, c, i) => sum - (c / n) * from[i], 0);
      return {
        lookingAlongNadir: nadir.direction.reduce((sum, c, i) => sum + c * camera.forward[i], 0),
        miss: Math.sqrt(Math.max(0, Math.hypot(...from) ** 2 - along ** 2)),
      };
    }, SAT_ENTITY_PATH);

  await expect.poll(async () => (await measured())?.lookingAlongNadir).toBeGreaterThan(0.99);
  // The cube marker's corners, sqrt(3)/2 of its span of 0.016 from its centre.
  const outline = (Math.sqrt(3) / 2) * 0.016;
  await expect.poll(async () => (await measured())?.miss).toBeGreaterThan(outline);

  // A sample leaves it there. Read just before each frame, which puts it back. The
  // Sun turns in the local-orbital view, so its arrow tells the samples apart.
  await page.evaluate((id) => {
    const w = window as unknown as {
      __names?: Map<string, DrawnVector["label"]>;
      __debug_get_direction_vectors?: (id: string) => DrawnVector[] | null;
    };
    const names = new Map<string, DrawnVector["label"]>();
    w.__names = names;
    const request = window.requestAnimationFrame.bind(window);
    window.requestAnimationFrame = (callback) =>
      request((now) => {
        const drawn = w.__debug_get_direction_vectors?.(id);
        const sun = drawn?.find((v) => v.kind === "sun");
        const nadir = drawn?.find((v) => v.kind === "nadir");
        const sample = String(sun?.direction);
        if (nadir != null && !names.has(sample)) names.set(sample, nadir.label);
        callback(now);
      });
  }, SAT_ENTITY_PATH);
  const names = () =>
    page.evaluate(() => [
      ...(window as unknown as { __names: Map<string, DrawnVector["label"]> }).__names.values(),
    ]);
  await expect.poll(async () => (await names()).length, { timeout: 15_000 }).toBeGreaterThan(2);
  for (const name of await names()) {
    // Across the line of sight, which is along the radial axis here.
    expect(Math.hypot(name?.[0] ?? 0, name?.[1] ?? 0)).toBeGreaterThan(outline);
  }
});

test("a central-body view draws no arrows", async ({ page }) => {
  // The body is on screen there, so a nadir arrow repeats the picture; and with
  // many satellites a pair of arrows on each would fill the screen.
  await connect(page);

  // Draw them first. Asserting the absence straight away would also pass if the
  // arrows had never been reachable at all — the hook is only installed once they
  // mount, and it is never installed in a central-body view.
  await openPanel(page, "frame");
  await page
    .locator('[data-testid="frame-selector-select"]')
    .selectOption(`satellite:${SAT_ENTITY_PATH}`);
  const drawn = await drawnVectors(page, SAT_ENTITY_PATH, { expectKinds: ["sun", "nadir"] });
  expect(drawn?.length ?? 0, "arrows should be drawn while a satellite is centred").toBeGreaterThan(
    0,
  );

  await page.locator('[data-testid="frame-selector-select"]').selectOption("central_body");
  const vectors = await drawnVectors(page, SAT_ENTITY_PATH, { expectKinds: [] });
  // `null` is the expected state, not merely an acceptable one: with nothing to
  // draw the scene does not mount `DirectionArrows` at all, so the hook is gone.
  // Collapsing null and [] here would also accept a component still mounted and
  // registering an empty list, which is a different scene.
  expect(vectors, "the arrows' hook should be gone in a central-body view").toBeNull();
});
