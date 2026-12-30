/**
 * E2E test for the joints a simulation reports: the paddle of the model turns as far
 * as the simulation has it, and the readout says which mechanism failed.
 */
import { expect, type Page, test } from "@playwright/test";
import type { HistoryState } from "../src/protocol/generated/HistoryState.js";
import { DEPLOYABLE_MODEL, paddleAngles } from "./paddle.js";

const MODEL_URL = "http://models.example.test/spacecraft.glb";
const SAT = "/world/sat/default";

/**
 * Two mechanisms, set off at 100 s: `latch` turns `hinge` by 90 deg in 100 s, or would,
 * had it not stopped at 36; and `${boom}` is not released.
 */
function mechanisms(t: number, boom: string): Pick<HistoryState, "joints" | "mechanisms"> {
  const turned = Math.min(0.4, Math.max(0, (t - 100) / 100));
  return {
    joints: [
      { name: "hinge", rotation_rad: (turned * Math.PI) / 2 },
      { name: "boom_hinge", rotation_rad: 0 },
    ],
    mechanisms: [
      { name: "latch", faulted: turned === 0.4 },
      { name: boom, faulted: t >= 100 },
    ],
  };
}

function sample(t: number, boom: string): HistoryState {
  const [r, v, period] = [6778, 7.669, 5554];
  const theta = (t / period) * 2 * Math.PI;
  return {
    entity_path: SAT,
    t,
    position: [r * Math.cos(theta), r * Math.sin(theta), 0],
    velocity: [-v * Math.sin(theta), v * Math.cos(theta), 0],
    semi_major_axis: r,
    eccentricity: 0,
    inclination: 0,
    raan: 0,
    argument_of_periapsis: 0,
    true_anomaly: theta,
    altitude: 400,
    specific_energy: -29.4,
    angular_momentum: r * v,
    velocity_mag: v,
    attitude: {
      quaternion_wxyz: [1, 0, 0, 0],
      angular_velocity_body: [0, 0, 0],
      source: "propagated",
    },
    ...mechanisms(t, boom),
  };
}

/** A server that has run for 200 s, with a sample every 20 s. */
async function open(page: Page, query: string, boom = "boom"): Promise<void> {
  const states = Array.from({ length: 11 }, (_, i) => sample(i * 20, boom));
  await page.route(MODEL_URL, (route) =>
    route.fulfill({
      path: DEPLOYABLE_MODEL,
      contentType: "model/gltf+json",
      headers: { "Access-Control-Allow-Origin": "*" },
    }),
  );
  await page.routeWebSocket(/\/ws$/, (ws) => {
    ws.send(
      JSON.stringify({
        type: "info",
        mu: 398600.4418,
        dt: 10,
        output_interval: 20,
        stream_interval: 20,
        central_body: "earth",
        central_body_radius: 6378.137,
        epoch_jd: 2451545,
        satellites: [{ id: SAT, name: "default", altitude: 400, period: 5554 }],
      }),
    );
    ws.send(JSON.stringify({ type: "history", states: states.slice(0, -1) }));
    ws.send(JSON.stringify({ type: "state", ...states[states.length - 1] }));
    ws.onMessage((data) => {
      const msg = JSON.parse(data.toString());
      if (msg.type !== "query_range") return;
      ws.send(
        JSON.stringify({
          type: "query_range_response",
          t_min: msg.t_min,
          t_max: msg.t_max,
          states: states.filter((s) => s.t >= msg.t_min && s.t <= msg.t_max),
        }),
      );
    });
  });
  await page.goto(
    `/?center=satellite:${encodeURIComponent(SAT)}&satModel=${encodeURIComponent(MODEL_URL)}&satModelNativeSpan=1${query}`,
  );
}

const paddle = async (page: Page) => (await paddleAngles(page, SAT))[0] ?? Number.NaN;

/** The clip of the model runs from 0 to 90 deg, as the paddle does. */
const JOINT = "&satModelJoint=Deploy,hinge,0,90";

// The schedule alone would have the paddle fully open.
for (const query of [JOINT, `${JOINT}&satModelClip=Deploy,0,1`]) {
  test(`a paddle that got stuck is drawn where it stopped: ${query}`, async ({ page }) => {
    await open(page, query);
    await expect.poll(() => paddle(page), { timeout: 20000 }).toBeCloseTo(36, 3);

    const readout = page.getByTestId("joints");
    await expect(readout.getByTestId("joint-hinge")).toHaveText("hinge36.0°");
    await expect(readout.getByTestId("joint-boom_hinge")).toHaveText("boom_hinge0.0°");
    await expect(readout.getByTestId("mechanism-latch")).toHaveText("⚠ latchFailed");
    await expect(readout.getByTestId("mechanism-boom")).toHaveText("⚠ boomFailed");
  });
}

test("the angles of the clip are the ones the URL gives", async ({ page }) => {
  // The hinge is at 36 deg, a fifth of the way from 72 back to -108.
  await open(page, "&satModelJoint=Deploy,hinge,72,-108");
  await expect.poll(() => paddle(page), { timeout: 20000 }).toBeCloseTo(18, 3);
});

test("a joint the URL does not name moves nothing, and is still listed", async ({ page }) => {
  await open(page, "");
  await expect(page.getByTestId("joint-hinge")).toHaveText("hinge36.0°", { timeout: 20000 });
  await expect.poll(() => paddle(page), { timeout: 20000 }).toBeCloseTo(0, 3);
});

test("a long name leaves the failure in view", async ({ page }) => {
  const name = "magnetometer_boom_".repeat(6);
  await open(page, "", name);
  const readout = page.getByTestId("joints");
  const failed = readout.getByTestId(`mechanism-${name}`).getByText("Failed");
  await expect(failed).toBeVisible({ timeout: 20000 });
  const right = async (locator: typeof readout) => {
    const box = await locator.boundingBox();
    return box ? box.x + box.width : Number.NaN;
  };
  const column = await right(readout.locator(".."));
  expect(await right(readout)).toBeLessThanOrEqual(column);
  expect(await right(failed)).toBeLessThanOrEqual(await right(readout));
});

test("seeking shows the joints and the failures as they were", async ({ page }) => {
  await open(page, JOINT);
  await expect.poll(() => paddle(page), { timeout: 20000 }).toBeCloseTo(36, 3);
  const slider = page.getByTestId("time-slider");
  const row = page.getByTestId("joint-hinge");
  const failure = page.getByTestId("mechanism-latch");

  // The slider is in thousandths of the 200 s: before the release, and between two
  // samples on the way.
  await slider.fill("250");
  await expect(row).toHaveText("hinge0.0°");
  await expect(failure).toHaveCount(0);
  await expect.poll(() => paddle(page), { timeout: 20000 }).toBeCloseTo(0, 3);
  await slider.fill("650");
  await expect(row).toHaveText("hinge27.0°");
  await expect(failure).toHaveCount(0);
  await expect.poll(() => paddle(page), { timeout: 20000 }).toBeCloseTo(27, 3);

  // The attitude view draws the same spacecraft.
  await page.getByTestId("view-attitude").click();
  await expect(row).toHaveText("hinge27.0°");
});
